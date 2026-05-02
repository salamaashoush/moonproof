//! Indexer surface of the Moonproof Flutter SDK.
//!
//! Thin facade over `moonproof-indexer-client`. Exposes a connected
//! `IndexerClient` handle plus three reactive subscriptions that the
//! wallet's sync pipeline consumes (unshielded / shielded / dust
//! ledger events). Stream ticks are emitted as JSON strings so the
//! SDK doesn't have to mirror every raw indexer DTO into Dart up
//! front; consumers parse what they need.

use flutter_rust_bridge::frb;
use futures::StreamExt;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, HttpIndexerClient,
};

use crate::frb_generated::StreamSink;

/// Opaque handle to a connected indexer endpoint. Wraps
/// [`HttpIndexerClient`] plus the GraphQL HTTP base URL — the URL is
/// retained because the WebSocket subscription helpers are
/// URL-driven (see `moonproof_indexer_client::subscription`).
#[frb(opaque)]
pub struct IndexerClient {
    pub(crate) http_url: String,
}

impl IndexerClient {
    /// Connect to the indexer's GraphQL endpoint. The URL is the
    /// HTTP(S) endpoint (e.g. `https://indexer.testnet.midnight.network/api/v4/graphql`);
    /// the subscription path derives the matching WebSocket URL from it.
    ///
    /// Validates the URL by constructing an [`HttpIndexerClient`] up
    /// front — invalid URLs fail at `connect` rather than the first
    /// request.
    #[frb]
    pub fn connect(http_url: String) -> anyhow::Result<Self> {
        HttpIndexerClient::new(&http_url)
            .map_err(|e| anyhow::anyhow!("connecting to indexer {http_url}: {e}"))?;
        Ok(Self { http_url })
    }

    /// HTTP(S) base URL the client was opened against.
    #[frb(sync)]
    #[must_use]
    pub fn endpoint(&self) -> String {
        self.http_url.clone()
    }
}

/// Subscribe to unshielded-transaction ticks for `address`. Each tick
/// is JSON-serialized and pushed onto the returned stream until the
/// caller drops the subscription.
///
/// `start_id` resumes from a specific transaction index; `None`
/// starts from the chain's tail.
///
/// JSON shape mirrors `moonproof_indexer_client::types::UnshieldedTxRaw`.
#[frb]
pub async fn subscribe_unshielded_txs_json(
    http_url: String,
    address: String,
    start_id: Option<i64>,
    sink: StreamSink<String>,
) -> anyhow::Result<()> {
    let mut stream = subscribe_unshielded_transactions(&http_url, &address, start_id)
        .await
        .map_err(|e| anyhow::anyhow!("subscribe unshielded: {e}"))?;
    forward_stream_as_json(&mut stream, sink).await
}

/// Subscribe to shielded-transaction ticks under `session_id` (the
/// indexer's wallet-session identifier; a fresh session is opened by
/// the chain-replay path before subscribing).
///
/// JSON shape mirrors `ShieldedTxRaw`.
#[frb]
pub async fn subscribe_shielded_txs_json(
    http_url: String,
    session_id: String,
    start_index: Option<i64>,
    sink: StreamSink<String>,
) -> anyhow::Result<()> {
    let mut stream = subscribe_shielded_transactions(&http_url, &session_id, start_index)
        .await
        .map_err(|e| anyhow::anyhow!("subscribe shielded: {e}"))?;
    forward_stream_as_json(&mut stream, sink).await
}

/// Subscribe to dust-ledger-event ticks. JSON shape mirrors
/// `DustLedgerEventRaw`.
#[frb]
pub async fn subscribe_dust_ledger_events_json(
    http_url: String,
    start_id: Option<i64>,
    sink: StreamSink<String>,
) -> anyhow::Result<()> {
    let mut stream = subscribe_dust_ledger_events(&http_url, start_id)
        .await
        .map_err(|e| anyhow::anyhow!("subscribe dust ledger: {e}"))?;
    forward_stream_as_json(&mut stream, sink).await
}

async fn forward_stream_as_json<S, T>(
    stream: &mut S,
    sink: StreamSink<String>,
) -> anyhow::Result<()>
where
    S: futures::Stream<Item = Result<T, moonproof_indexer_client::subscription::SubscriptionError>>
        + Unpin,
    T: serde::Serialize,
{
    while let Some(item) = stream.next().await {
        let tick = item.map_err(|e| anyhow::anyhow!("subscription error: {e}"))?;
        let json = serde_json::to_string(&tick)
            .map_err(|e| anyhow::anyhow!("serializing tick: {e}"))?;
        if sink.add(json).is_err() {
            break;
        }
    }
    Ok(())
}
