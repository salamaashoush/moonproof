//! Typed indexer client + strongly-typed async subscription streams
//! (eliminating JSON string round-trips across the Flutter bridge).

use std::pin::Pin;

use flutter_rust_bridge::frb;
use futures::{Stream, StreamExt};
use moonproof_indexer_client::{
    subscribe_blocks, subscribe_contract_actions, subscribe_dust_ledger_events,
    subscribe_shielded_transactions, subscribe_unshielded_transactions,
    Block as RustBlock, BlockOffset as RustBlockOffset, BlockRef as RustBlockRef,
    BlockTickRaw as RustBlockTickRaw, ContractAction as RustContractAction,
    ContractActionKind as RustContractActionKind, ContractActionTickRaw as RustContractActionTickRaw,
    ContractBalance as RustContractBalance, DustLedgerEventRaw as RustDustLedgerEventRaw,
    HttpIndexerClient, PublicDataProvider, ShieldedTxRaw as RustShieldedTxRaw,
    SubscriptionError, UnshieldedTxRaw as RustUnshieldedTxRaw,
};
use tokio::sync::Mutex;

type BoxedTickStream<T> = Pin<Box<dyn Stream<Item = Result<T, SubscriptionError>> + Send>>;

fn action_kind_label(kind: RustContractActionKind) -> String {
    match kind {
        RustContractActionKind::Deploy => "deploy",
        RustContractActionKind::Call => "call",
        RustContractActionKind::Update => "update",
    }
    .to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRef {
    pub hash: String,
    pub height: i64,
}

impl From<RustBlockRef> for BlockRef {
    fn from(b: RustBlockRef) -> Self {
        Self {
            hash: b.hash,
            height: b.height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    pub timestamp: i64,
    pub author: Option<String>,
    pub ledger_parameters: String,
    pub parent: Option<BlockRef>,
}

impl From<RustBlock> for Block {
    fn from(b: RustBlock) -> Self {
        Self {
            hash: b.hash,
            height: b.height,
            protocol_version: b.protocol_version,
            timestamp: b.timestamp,
            author: b.author,
            ledger_parameters: b.ledger_parameters,
            parent: b.parent.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractBalance {
    pub token_type: String,
    pub amount: String,
}

impl From<RustContractBalance> for ContractBalance {
    fn from(b: RustContractBalance) -> Self {
        Self {
            token_type: b.token_type,
            amount: b.amount,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractAction {
    pub kind: String,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub transaction_hash: String,
    pub unshielded_balances: Vec<ContractBalance>,
    pub entry_point: Option<String>,
}

impl From<RustContractAction> for ContractAction {
    fn from(a: RustContractAction) -> Self {
        Self {
            kind: action_kind_label(a.kind),
            address: a.address,
            state: a.state,
            zswap_state: a.zswap_state,
            transaction_hash: a.transaction_hash,
            unshielded_balances: a.unshielded_balances.into_iter().map(Into::into).collect(),
            entry_point: a.entry_point,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockTick {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    pub timestamp: i64,
    pub author: Option<String>,
    pub ledger_parameters: String,
}

impl From<RustBlockTickRaw> for BlockTick {
    fn from(t: RustBlockTickRaw) -> Self {
        Self {
            hash: t.hash,
            height: t.height,
            protocol_version: t.protocol_version,
            timestamp: t.timestamp_ms,
            author: t.author,
            ledger_parameters: t.ledger_parameters,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractActionTick {
    pub kind: String,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub unshielded_balances: Vec<ContractBalance>,
    pub entry_point: Option<String>,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub block: BlockRef,
}

impl From<RustContractActionTickRaw> for ContractActionTick {
    fn from(t: RustContractActionTickRaw) -> Self {
        Self {
            kind: action_kind_label(t.kind),
            address: t.address,
            state: t.state,
            zswap_state: t.zswap_state,
            unshielded_balances: t.unshielded_balances.into_iter().map(Into::into).collect(),
            entry_point: t.entry_point,
            transaction_id: t.transaction_id,
            transaction_hash: t.transaction_hash,
            block: t.block.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DustLedgerEventTick {
    pub kind: String,
    pub id: i64,
    pub raw: String,
    pub max_id: i64,
}

impl From<RustDustLedgerEventRaw> for DustLedgerEventTick {
    fn from(e: RustDustLedgerEventRaw) -> Self {
        Self {
            kind: e.kind,
            id: e.id,
            raw: e.raw,
            max_id: e.max_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnshieldedTxTick {
    pub kind: String,
    pub status: Option<String>,
    pub transaction_id: Option<i64>,
    pub transaction_hash: Option<String>,
    pub block: Option<BlockRef>,
    pub block_time_secs: Option<i64>,
    pub highest_transaction_id: Option<i64>,
}

impl From<RustUnshieldedTxRaw> for UnshieldedTxTick {
    fn from(t: RustUnshieldedTxRaw) -> Self {
        Self {
            kind: t.kind,
            status: t.status,
            transaction_id: t.transaction_id,
            transaction_hash: t.transaction_hash,
            block: t.block.map(Into::into),
            block_time_secs: t.block_time_secs,
            highest_transaction_id: t.highest_transaction_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShieldedTxTick {
    pub kind: String,
    pub status: Option<String>,
    pub transaction_id: Option<i64>,
    pub transaction_hash: Option<String>,
    pub block: Option<BlockRef>,
    pub block_time_secs: Option<i64>,
    pub zswap_end_index: Option<i64>,
    pub highest_zswap_end_index: Option<i64>,
    pub highest_checked_zswap_end_index: Option<i64>,
    pub highest_relevant_zswap_end_index: Option<i64>,
}

impl From<RustShieldedTxRaw> for ShieldedTxTick {
    fn from(t: RustShieldedTxRaw) -> Self {
        Self {
            kind: t.kind,
            status: t.status,
            transaction_id: t.transaction_id,
            transaction_hash: t.transaction_hash,
            block: t.block.map(Into::into),
            block_time_secs: t.block_time_secs,
            zswap_end_index: t.zswap_end_index,
            highest_zswap_end_index: t.highest_zswap_end_index,
            highest_checked_zswap_end_index: t.highest_checked_zswap_end_index,
            highest_relevant_zswap_end_index: t.highest_relevant_zswap_end_index,
        }
    }
}

/// Async stream of typed [`BlockTick`]s.
#[frb(opaque)]
pub struct BlockStream {
    inner: Mutex<BoxedTickStream<RustBlockTickRaw>>,
}

impl BlockStream {
    #[frb]
    pub async fn next(&self) -> anyhow::Result<Option<BlockTick>> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(tick)) => Ok(Some(tick.into())),
            Some(Err(e)) => Err(anyhow::anyhow!("block subscription error: {e}")),
            None => Ok(None),
        }
    }
}

/// Async stream of typed [`ContractActionTick`]s.
#[frb(opaque)]
pub struct ContractActionStream {
    inner: Mutex<BoxedTickStream<RustContractActionTickRaw>>,
}

impl ContractActionStream {
    #[frb]
    pub async fn next(&self) -> anyhow::Result<Option<ContractActionTick>> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(tick)) => Ok(Some(tick.into())),
            Some(Err(e)) => Err(anyhow::anyhow!("contract action subscription error: {e}")),
            None => Ok(None),
        }
    }
}

/// Async stream of typed [`UnshieldedTxTick`]s.
#[frb(opaque)]
pub struct UnshieldedTxStream {
    inner: Mutex<BoxedTickStream<RustUnshieldedTxRaw>>,
}

impl UnshieldedTxStream {
    #[frb]
    pub async fn next(&self) -> anyhow::Result<Option<UnshieldedTxTick>> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(tick)) => Ok(Some(tick.into())),
            Some(Err(e)) => Err(anyhow::anyhow!("unshielded subscription error: {e}")),
            None => Ok(None),
        }
    }
}

/// Async stream of typed [`ShieldedTxTick`]s.
#[frb(opaque)]
pub struct ShieldedTxStream {
    inner: Mutex<BoxedTickStream<RustShieldedTxRaw>>,
}

impl ShieldedTxStream {
    #[frb]
    pub async fn next(&self) -> anyhow::Result<Option<ShieldedTxTick>> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(tick)) => Ok(Some(tick.into())),
            Some(Err(e)) => Err(anyhow::anyhow!("shielded subscription error: {e}")),
            None => Ok(None),
        }
    }
}

/// Async stream of typed [`DustLedgerEventTick`]s.
#[frb(opaque)]
pub struct DustLedgerEventStream {
    inner: Mutex<BoxedTickStream<RustDustLedgerEventRaw>>,
}

impl DustLedgerEventStream {
    #[frb]
    pub async fn next(&self) -> anyhow::Result<Option<DustLedgerEventTick>> {
        let mut guard = self.inner.lock().await;
        match guard.next().await {
            Some(Ok(tick)) => Ok(Some(tick.into())),
            Some(Err(e)) => Err(anyhow::anyhow!("dust ledger subscription error: {e}")),
            None => Ok(None),
        }
    }
}

/// Connected Midnight indexer client (HTTP queries + typed WebSocket streams).
#[frb(opaque)]
pub struct IndexerClient {
    http_url: String,
    client: HttpIndexerClient,
}

impl IndexerClient {
    #[frb]
    pub fn connect(http_url: String) -> anyhow::Result<Self> {
        let client = HttpIndexerClient::new(&http_url)
            .map_err(|e| anyhow::anyhow!("connecting to indexer {http_url}: {e}"))?;
        Ok(Self { http_url, client })
    }

    #[frb(sync)]
    pub fn endpoint(&self) -> String {
        self.http_url.clone()
    }

    /// Fetch the latest block, or a block at `height`.
    #[frb]
    pub async fn block(&self, height: Option<i64>) -> anyhow::Result<Option<Block>> {
        let offset = height.map(RustBlockOffset::Height);
        let b = self.client.block(offset).await?;
        Ok(b.map(Into::into))
    }

    /// Fetch the latest contract action for `address`.
    #[frb]
    pub async fn contract_action(&self, address: String) -> anyhow::Result<Option<ContractAction>> {
        let action = self.client.contract_action(&address, None).await?;
        Ok(action.map(Into::into))
    }

    /// Open a typed block subscription stream.
    #[frb]
    pub async fn subscribe_blocks(&self, height: Option<i64>) -> anyhow::Result<BlockStream> {
        let offset = height.map(RustBlockOffset::Height);
        let stream = subscribe_blocks(&self.http_url, offset)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe blocks: {e}"))?;
        Ok(BlockStream {
            inner: Mutex::new(Box::pin(stream)),
        })
    }

    /// Open a typed contract action subscription stream for `address`.
    #[frb]
    pub async fn subscribe_contract_actions(
        &self,
        address: String,
    ) -> anyhow::Result<ContractActionStream> {
        let stream = subscribe_contract_actions(&self.http_url, &address, None)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe contract actions: {e}"))?;
        Ok(ContractActionStream {
            inner: Mutex::new(Box::pin(stream)),
        })
    }

    /// Open a typed unshielded-transaction subscription stream for `address`.
    #[frb]
    pub async fn subscribe_unshielded_txs(
        &self,
        address: String,
        start_id: Option<i64>,
    ) -> anyhow::Result<UnshieldedTxStream> {
        let stream = subscribe_unshielded_transactions(&self.http_url, &address, start_id)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe unshielded: {e}"))?;
        Ok(UnshieldedTxStream {
            inner: Mutex::new(Box::pin(stream)),
        })
    }

    /// Open a typed shielded-transaction subscription stream under `session_id`.
    #[frb]
    pub async fn subscribe_shielded_txs(
        &self,
        session_id: String,
        start_index: Option<i64>,
    ) -> anyhow::Result<ShieldedTxStream> {
        let stream = subscribe_shielded_transactions(&self.http_url, &session_id, start_index)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe shielded: {e}"))?;
        Ok(ShieldedTxStream {
            inner: Mutex::new(Box::pin(stream)),
        })
    }

    /// Open a typed dust-ledger-event subscription stream.
    #[frb]
    pub async fn subscribe_dust_ledger_events(
        &self,
        start_id: Option<i64>,
    ) -> anyhow::Result<DustLedgerEventStream> {
        let stream = subscribe_dust_ledger_events(&self.http_url, start_id)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe dust ledger: {e}"))?;
        Ok(DustLedgerEventStream {
            inner: Mutex::new(Box::pin(stream)),
        })
    }
}
