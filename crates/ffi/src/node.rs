//! Polkadot-backed Midnight node client + lifecycle event stream.

use std::sync::Arc;

use futures::stream::{BoxStream, StreamExt};
use moonproof_node_client::{
    Config as RustNodeConfig, Genesis as RustGenesis, NodeClient as RustNodeClientTrait,
    NodeClientError as RustNodeClientError, PolkadotNodeClient as RustPolkadotNodeClient,
    SubmissionEvent as RustSubmissionEvent, SubmissionStage as RustSubmissionStage,
};
use tokio::sync::Mutex as AsyncMutex;
use url::Url;

use crate::error::NodeClientError;

/// Lifecycle stage label — ordered (`Submitted < InBlock < Finalized`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SubmissionStage {
    Submitted,
    InBlock,
    Finalized,
}

impl From<RustSubmissionStage> for SubmissionStage {
    fn from(s: RustSubmissionStage) -> Self {
        match s {
            RustSubmissionStage::Submitted => Self::Submitted,
            RustSubmissionStage::InBlock => Self::InBlock,
            RustSubmissionStage::Finalized => Self::Finalized,
        }
    }
}

impl From<SubmissionStage> for RustSubmissionStage {
    fn from(s: SubmissionStage) -> Self {
        match s {
            SubmissionStage::Submitted => Self::Submitted,
            SubmissionStage::InBlock => Self::InBlock,
            SubmissionStage::Finalized => Self::Finalized,
        }
    }
}

/// Stable `_tag` string for a `SubmissionStage` ("Submitted" /
/// "`InBlock`" / "Finalized").
#[uniffi::export]
#[must_use]
pub fn submission_stage_as_tag(stage: SubmissionStage) -> String {
    RustSubmissionStage::from(stage).as_tag().to_owned()
}

/// Event stream item emitted while a submitted tx progresses through the
/// node.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SubmissionEvent {
    Submitted {
        tx: Vec<u8>,
        tx_hash: String,
    },
    InBlock {
        tx: Vec<u8>,
        block_hash: String,
        block_height: u64,
        tx_hash: String,
    },
    Finalized {
        tx: Vec<u8>,
        block_hash: String,
        block_height: u64,
        tx_hash: String,
    },
}

impl From<RustSubmissionEvent> for SubmissionEvent {
    fn from(e: RustSubmissionEvent) -> Self {
        match e {
            RustSubmissionEvent::Submitted { tx, tx_hash } => Self::Submitted { tx, tx_hash },
            RustSubmissionEvent::InBlock {
                tx,
                block_hash,
                block_height,
                tx_hash,
            } => Self::InBlock {
                tx,
                block_hash,
                block_height,
                tx_hash,
            },
            RustSubmissionEvent::Finalized {
                tx,
                block_hash,
                block_height,
                tx_hash,
            } => Self::Finalized {
                tx,
                block_hash,
                block_height,
                tx_hash,
            },
        }
    }
}

/// Helper: extract the canonical lifecycle stage from any
/// `SubmissionEvent`.
#[uniffi::export]
#[must_use]
pub fn submission_event_stage(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    event: SubmissionEvent,
) -> SubmissionStage {
    match event {
        SubmissionEvent::Submitted { .. } => SubmissionStage::Submitted,
        SubmissionEvent::InBlock { .. } => SubmissionStage::InBlock,
        SubmissionEvent::Finalized { .. } => SubmissionStage::Finalized,
    }
}

/// Helper: tx hash carried by every variant of `SubmissionEvent`.
#[uniffi::export]
#[must_use]
pub fn submission_event_tx_hash(event: SubmissionEvent) -> String {
    match event {
        SubmissionEvent::Submitted { tx_hash, .. }
        | SubmissionEvent::InBlock { tx_hash, .. }
        | SubmissionEvent::Finalized { tx_hash, .. } => tx_hash,
    }
}

/// Initial-chain-state bootstrap data returned by `NodeClient::get_genesis`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Genesis {
    pub transactions: Vec<Vec<u8>>,
}

impl From<RustGenesis> for Genesis {
    fn from(g: RustGenesis) -> Self {
        Self {
            transactions: g.transactions,
        }
    }
}

/// Iterator-style adapter over the async event stream returned by
/// `NodeClient::send_midnight_transaction`. Each `next()` returns the
/// next event (or `None` when the stream ends).
#[derive(uniffi::Object)]
pub struct SubmissionStream {
    inner: AsyncMutex<BoxStream<'static, Result<RustSubmissionEvent, RustNodeClientError>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl SubmissionStream {
    /// Block on the next event from the underlying stream. Returns
    /// `None` when the stream is exhausted.
    pub async fn next(&self) -> Result<Option<SubmissionEvent>, NodeClientError> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(event)) => Ok(Some(event.into())),
            Some(Err(e)) => Err(e.into()),
            None => Ok(None),
        }
    }
}

/// Polkadot-backed Midnight node client. Construction connects to the
/// configured WebSocket URL on the shared FFI Tokio runtime.
#[derive(uniffi::Object)]
pub struct NodeClient {
    inner: Arc<RustPolkadotNodeClient>,
}

impl NodeClient {
    /// Borrow the wrapped [`PolkadotNodeClient`](RustPolkadotNodeClient)
    /// — used by sibling FFI modules that build a
    /// [`NodeClientMidnightProvider`](
    /// crate::runtime_builtin_providers::NodeClientMidnightProvider) on
    /// top of an already-constructed FFI [`NodeClient`].
    pub(crate) fn inner(&self) -> Arc<RustPolkadotNodeClient> {
        self.inner.clone()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl NodeClient {
    /// Build a client for the given WebSocket URL. The initial connect
    /// handshake runs on `UniFFI`'s Tokio executor — hosts await the
    /// constructor like any other async method.
    // A named constructor: UniFFI's Python generator rejects an async
    // primary constructor.
    #[uniffi::constructor]
    pub async fn connect(node_url: String) -> Result<Arc<Self>, NodeClientError> {
        let url = Url::parse(&node_url).map_err(|e| NodeClientError::Connection {
            details: format!("invalid node URL '{node_url}': {e}"),
        })?;
        let config = RustNodeConfig::new(url);
        let client = RustPolkadotNodeClient::connect(config)
            .await
            .map_err(NodeClientError::from)?;
        Ok(Arc::new(Self {
            inner: Arc::new(client),
        }))
    }

    pub async fn send_midnight_transaction(
        &self,
        tx: Vec<u8>,
    ) -> Result<Arc<SubmissionStream>, NodeClientError> {
        let stream = self
            .inner
            .send_midnight_transaction(tx)
            .await
            .map_err(NodeClientError::from)?;
        Ok(Arc::new(SubmissionStream {
            inner: AsyncMutex::new(stream),
        }))
    }

    pub async fn send_and_wait_for(
        &self,
        tx: Vec<u8>,
        desired_stage: SubmissionStage,
    ) -> Result<SubmissionEvent, NodeClientError> {
        let event = self
            .inner
            .send_and_wait_for(tx, desired_stage.into())
            .await
            .map_err(NodeClientError::from)?;
        Ok(event.into())
    }

    pub async fn get_genesis(&self) -> Result<Genesis, NodeClientError> {
        let g = self
            .inner
            .get_genesis()
            .await
            .map_err(NodeClientError::from)?;
        Ok(g.into())
    }
}
