//! Indexer subscription streams — GraphQL-WS subscriptions wrapped as
//! `UniFFI` Objects with async `next()` methods (mirrors the
//! [`crate::node::SubmissionStream`] pattern).
//!
//! Each subscription returns an Object whose `next()` resolves to
//! `Some(Tick) | None`, where `None` means the server sent `complete`
//! (the stream ended). Errors lift to [`crate::error::IndexerError`].
//!
//! All Tick types are mirrored as `uniffi::Record` here — the wallet
//! crate's subscription DTOs are simple plain-old-data structs, so the
//! FFI surface is a 1:1 mirror.

use std::sync::Arc;

use futures::stream::StreamExt;
use moonproof_indexer_client::subscription::{
    subscribe_blocks, subscribe_contract_actions, subscribe_dust_generations,
    subscribe_dust_ledger_events, subscribe_dust_nullifier_transactions,
    subscribe_shielded_nullifier_transactions, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, subscribe_zswap_ledger_events,
    BlockStream as RustBlockStream, ContractActionStream as RustContractActionStream,
    DustGenerationsStream as RustDustGenerationsStream,
    DustLedgerEventStream as RustDustLedgerEventStream,
    DustNullifierStream as RustDustNullifierStream,
    ShieldedNullifierStream as RustShieldedNullifierStream,
    ShieldedTxStream as RustShieldedTxStream, SubscriptionError,
    UnshieldedTxStream as RustUnshieldedTxStream,
    ZswapLedgerEventStream as RustZswapLedgerEventStream,
};
use moonproof_indexer_client::{
    BlockTickRaw as RustBlockTickRaw, BlockTickTransactionRef as RustBlockTickTransactionRef,
    ContractActionTickRaw as RustContractActionTickRaw,
    DustGenerationDtimeUpdateRaw as RustDustGenerationDtimeUpdateRaw,
    DustGenerationsItemRaw as RustDustGenerationsItemRaw,
    DustGenerationsProgressRaw as RustDustGenerationsProgressRaw,
    DustGenerationsTickRaw as RustDustGenerationsTickRaw,
    DustNullifierMatchRaw as RustDustNullifierMatchRaw,
    ShieldedNullifierMatchRaw as RustShieldedNullifierMatchRaw, ShieldedTxRaw as RustShieldedTxRaw,
    UnshieldedTxRaw as RustUnshieldedTxRaw, UnshieldedUtxoRaw as RustUnshieldedUtxoRaw,
    ZswapLedgerEventRaw as RustZswapLedgerEventRaw,
};
use tokio::sync::Mutex as AsyncMutex;

use crate::error::IndexerError;
use crate::indexer::{
    BlockRef, ContractActionKind, ContractBalance, DustLedgerEventRaw, MerkleTreeCollapsedUpdate,
    TransactionKind,
};

fn sub_err_to_indexer(e: &SubscriptionError) -> IndexerError {
    IndexerError::InvalidResponse {
        details: format!("subscription: {e}"),
    }
}

// =============================================================================
// Subscription tick records. `DustLedgerEventRaw` is defined in
// [`crate::indexer`] and re-used here.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedUtxoRaw {
    pub owner: String,
    pub token_type: String,
    pub value: String,
    pub intent_hash: String,
    pub output_index: i64,
    pub ctime: Option<i64>,
    pub initial_nonce: String,
    pub registered_for_dust_generation: bool,
}

impl From<RustUnshieldedUtxoRaw> for UnshieldedUtxoRaw {
    fn from(v: RustUnshieldedUtxoRaw) -> Self {
        Self {
            owner: v.owner,
            token_type: v.token_type,
            value: v.value,
            intent_hash: v.intent_hash,
            output_index: v.output_index,
            ctime: v.ctime,
            initial_nonce: v.initial_nonce,
            registered_for_dust_generation: v.registered_for_dust_generation,
        }
    }
}

impl From<UnshieldedUtxoRaw> for RustUnshieldedUtxoRaw {
    fn from(v: UnshieldedUtxoRaw) -> Self {
        Self {
            owner: v.owner,
            token_type: v.token_type,
            value: v.value,
            intent_hash: v.intent_hash,
            output_index: v.output_index,
            ctime: v.ctime,
            initial_nonce: v.initial_nonce,
            registered_for_dust_generation: v.registered_for_dust_generation,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedTxRaw {
    pub kind: String,
    pub status: Option<String>,
    pub transaction_id: Option<i64>,
    pub transaction_hash: Option<String>,
    pub block: Option<BlockRef>,
    pub block_time_secs: Option<i64>,
    pub created_utxos: Vec<UnshieldedUtxoRaw>,
    pub spent_utxos: Vec<UnshieldedUtxoRaw>,
    pub highest_transaction_id: Option<i64>,
}

impl From<RustUnshieldedTxRaw> for UnshieldedTxRaw {
    fn from(v: RustUnshieldedTxRaw) -> Self {
        Self {
            kind: v.kind,
            status: v.status,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block: v.block.map(Into::into),
            block_time_secs: v.block_time_secs,
            created_utxos: v.created_utxos.into_iter().map(Into::into).collect(),
            spent_utxos: v.spent_utxos.into_iter().map(Into::into).collect(),
            highest_transaction_id: v.highest_transaction_id,
        }
    }
}

impl From<UnshieldedTxRaw> for RustUnshieldedTxRaw {
    fn from(v: UnshieldedTxRaw) -> Self {
        Self {
            kind: v.kind,
            status: v.status,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block: v.block.map(Into::into),
            block_time_secs: v.block_time_secs,
            created_utxos: v.created_utxos.into_iter().map(Into::into).collect(),
            spent_utxos: v.spent_utxos.into_iter().map(Into::into).collect(),
            highest_transaction_id: v.highest_transaction_id,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ZswapLedgerEventRaw {
    pub id: i64,
    pub raw: String,
    pub max_id: i64,
}

impl From<RustZswapLedgerEventRaw> for ZswapLedgerEventRaw {
    fn from(v: RustZswapLedgerEventRaw) -> Self {
        Self {
            id: v.id,
            raw: v.raw,
            max_id: v.max_id,
        }
    }
}

impl From<ZswapLedgerEventRaw> for RustZswapLedgerEventRaw {
    fn from(v: ZswapLedgerEventRaw) -> Self {
        Self {
            id: v.id,
            raw: v.raw,
            max_id: v.max_id,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ShieldedTxRaw {
    pub kind: String,
    pub status: Option<String>,
    pub transaction_id: Option<i64>,
    pub transaction_hash: Option<String>,
    pub block: Option<BlockRef>,
    pub block_time_secs: Option<i64>,
    pub protocol_version: Option<u32>,
    pub zswap_end_index: Option<i64>,
    pub zswap_ledger_events: Vec<ZswapLedgerEventRaw>,
    pub zswap_collapsed_update: Option<MerkleTreeCollapsedUpdate>,
    pub highest_zswap_end_index: Option<i64>,
    pub highest_checked_zswap_end_index: Option<i64>,
    pub highest_relevant_zswap_end_index: Option<i64>,
}

impl From<RustShieldedTxRaw> for ShieldedTxRaw {
    fn from(v: RustShieldedTxRaw) -> Self {
        Self {
            kind: v.kind,
            status: v.status,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block: v.block.map(Into::into),
            block_time_secs: v.block_time_secs,
            protocol_version: v.protocol_version,
            zswap_end_index: v.zswap_end_index,
            zswap_ledger_events: v.zswap_ledger_events.into_iter().map(Into::into).collect(),
            zswap_collapsed_update: v.zswap_collapsed_update.map(Into::into),
            highest_zswap_end_index: v.highest_zswap_end_index,
            highest_checked_zswap_end_index: v.highest_checked_zswap_end_index,
            highest_relevant_zswap_end_index: v.highest_relevant_zswap_end_index,
        }
    }
}

impl From<ShieldedTxRaw> for RustShieldedTxRaw {
    fn from(v: ShieldedTxRaw) -> Self {
        Self {
            kind: v.kind,
            status: v.status,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block: v.block.map(Into::into),
            block_time_secs: v.block_time_secs,
            protocol_version: v.protocol_version,
            zswap_end_index: v.zswap_end_index,
            zswap_ledger_events: v.zswap_ledger_events.into_iter().map(Into::into).collect(),
            zswap_collapsed_update: v.zswap_collapsed_update.map(Into::into),
            highest_zswap_end_index: v.highest_zswap_end_index,
            highest_checked_zswap_end_index: v.highest_checked_zswap_end_index,
            highest_relevant_zswap_end_index: v.highest_relevant_zswap_end_index,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct BlockTickTransactionRef {
    pub kind: TransactionKind,
    pub id: i64,
    pub hash: String,
}

impl From<RustBlockTickTransactionRef> for BlockTickTransactionRef {
    fn from(v: RustBlockTickTransactionRef) -> Self {
        Self {
            kind: v.kind.into(),
            id: v.id,
            hash: v.hash,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct BlockTickRaw {
    pub hash: String,
    pub height: i64,
    pub protocol_version: i64,
    pub timestamp_ms: i64,
    pub author: Option<String>,
    pub zswap_merkle_tree_root: String,
    pub ledger_parameters: String,
    pub parent_hash: Option<String>,
    pub parent_height: Option<i64>,
    pub transactions: Vec<BlockTickTransactionRef>,
}

impl From<RustBlockTickRaw> for BlockTickRaw {
    fn from(v: RustBlockTickRaw) -> Self {
        Self {
            hash: v.hash,
            height: v.height,
            protocol_version: v.protocol_version,
            timestamp_ms: v.timestamp_ms,
            author: v.author,
            zswap_merkle_tree_root: v.zswap_merkle_tree_root,
            ledger_parameters: v.ledger_parameters,
            parent_hash: v.parent_hash,
            parent_height: v.parent_height,
            transactions: v.transactions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ContractActionTickRaw {
    pub kind: ContractActionKind,
    pub address: String,
    pub state: String,
    pub zswap_state: String,
    pub unshielded_balances: Vec<ContractBalance>,
    pub entry_point: Option<String>,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub block: BlockRef,
}

impl From<RustContractActionTickRaw> for ContractActionTickRaw {
    fn from(v: RustContractActionTickRaw) -> Self {
        Self {
            kind: v.kind.into(),
            address: v.address,
            state: v.state,
            zswap_state: v.zswap_state,
            unshielded_balances: v.unshielded_balances.into_iter().map(Into::into).collect(),
            entry_point: v.entry_point,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block: v.block.into(),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustGenerationsItemRaw {
    pub commitment_mt_index: i64,
    pub generation_mt_index: i64,
    pub owner: String,
    pub value: String,
    pub initial_value: String,
    pub backing_night: String,
    pub ctime: i64,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub collapsed_merkle_tree: Option<MerkleTreeCollapsedUpdate>,
}

impl From<RustDustGenerationsItemRaw> for DustGenerationsItemRaw {
    fn from(v: RustDustGenerationsItemRaw) -> Self {
        Self {
            commitment_mt_index: v.commitment_mt_index,
            generation_mt_index: v.generation_mt_index,
            owner: v.owner,
            value: v.value,
            initial_value: v.initial_value,
            backing_night: v.backing_night,
            ctime: v.ctime,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            collapsed_merkle_tree: v.collapsed_merkle_tree.map(Into::into),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustGenerationDtimeUpdateRaw {
    pub generation_mt_index: i64,
    pub owner: String,
    pub night_utxo_hash: String,
    pub new_dtime: i64,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub tree_insertion_path: String,
}

impl From<RustDustGenerationDtimeUpdateRaw> for DustGenerationDtimeUpdateRaw {
    fn from(v: RustDustGenerationDtimeUpdateRaw) -> Self {
        Self {
            generation_mt_index: v.generation_mt_index,
            owner: v.owner,
            night_utxo_hash: v.night_utxo_hash,
            new_dtime: v.new_dtime,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            tree_insertion_path: v.tree_insertion_path,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustGenerationsProgressRaw {
    pub highest_index: i64,
    pub collapsed_merkle_tree: Option<MerkleTreeCollapsedUpdate>,
}

impl From<RustDustGenerationsProgressRaw> for DustGenerationsProgressRaw {
    fn from(v: RustDustGenerationsProgressRaw) -> Self {
        Self {
            highest_index: v.highest_index,
            collapsed_merkle_tree: v.collapsed_merkle_tree.map(Into::into),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustGenerationsTickRaw {
    pub kind: String,
    pub item: Option<DustGenerationsItemRaw>,
    pub dtime_update: Option<DustGenerationDtimeUpdateRaw>,
    pub progress: Option<DustGenerationsProgressRaw>,
}

impl From<RustDustGenerationsTickRaw> for DustGenerationsTickRaw {
    fn from(v: RustDustGenerationsTickRaw) -> Self {
        Self {
            kind: v.kind,
            item: v.item.map(Into::into),
            dtime_update: v.dtime_update.map(Into::into),
            progress: v.progress.map(Into::into),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustNullifierMatchRaw {
    pub nullifier_le_bytes: String,
    pub commitment_le_bytes: String,
    pub transaction_id: i64,
    pub transaction_hash: String,
    pub block_hash: String,
    pub block_height: i64,
}

impl From<RustDustNullifierMatchRaw> for DustNullifierMatchRaw {
    fn from(v: RustDustNullifierMatchRaw) -> Self {
        Self {
            nullifier_le_bytes: v.nullifier_le_bytes,
            commitment_le_bytes: v.commitment_le_bytes,
            transaction_id: v.transaction_id,
            transaction_hash: v.transaction_hash,
            block_hash: v.block_hash,
            block_height: v.block_height,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ShieldedNullifierMatchRaw {
    pub nullifier: String,
    pub transaction_id: i64,
    pub block_hash: String,
    pub block_height: i64,
}

impl From<RustShieldedNullifierMatchRaw> for ShieldedNullifierMatchRaw {
    fn from(v: RustShieldedNullifierMatchRaw) -> Self {
        Self {
            nullifier: v.nullifier,
            transaction_id: v.transaction_id,
            block_hash: v.block_hash,
            block_height: v.block_height,
        }
    }
}

// =============================================================================
// Stream Object wrappers — async next() returning the next tick.
// =============================================================================

macro_rules! stream_object {
    (
        $(#[$attr:meta])*
        $name:ident, $rust_stream:ty, $tick:ty
    ) => {
        $(#[$attr])*
        #[derive(uniffi::Object)]
        pub struct $name {
            inner: AsyncMutex<$rust_stream>,
        }

        #[uniffi::export(async_runtime = "tokio")]
        impl $name {
            /// Block on the next tick. Returns `None` when the server
            /// sends `complete` and the stream ends.
            pub async fn next(&self) -> Result<Option<$tick>, IndexerError> {
                let mut guard = self.inner.lock().await;
                match guard.next().await {
                    Some(Ok(item)) => Ok(Some(item.into())),
                    Some(Err(e)) => Err(sub_err_to_indexer(&e)),
                    None => Ok(None),
                }
            }
        }
    };
}

stream_object!(
    /// Stream of dust ledger events.
    DustLedgerEventStream,
    RustDustLedgerEventStream,
    DustLedgerEventRaw
);

stream_object!(
    /// Stream of unshielded-transaction subscription ticks for a specific
    /// `UnshieldedAddress`.
    UnshieldedTxStream,
    RustUnshieldedTxStream,
    UnshieldedTxRaw
);

stream_object!(
    /// Stream of shielded-transaction subscription ticks (relevant for
    /// the wallet plus progress sentinels).
    ShieldedTxStream,
    RustShieldedTxStream,
    ShieldedTxRaw
);

stream_object!(
    /// Stream of block ticks — one per new block.
    BlockStream,
    RustBlockStream,
    BlockTickRaw
);

stream_object!(
    /// Stream of contract-action ticks for a specific contract address.
    ContractActionStream,
    RustContractActionStream,
    ContractActionTickRaw
);

stream_object!(
    /// Stream of zswap ledger events.
    ZswapLedgerEventStream,
    RustZswapLedgerEventStream,
    ZswapLedgerEventRaw
);

stream_object!(
    /// Stream of dust-generation ticks for a dust address.
    DustGenerationsStream,
    RustDustGenerationsStream,
    DustGenerationsTickRaw
);

stream_object!(
    /// Stream of dust-nullifier match ticks for a set of nullifier
    /// prefixes.
    DustNullifierStream,
    RustDustNullifierStream,
    DustNullifierMatchRaw
);

stream_object!(
    /// Stream of shielded-nullifier match ticks for a set of nullifier
    /// prefixes.
    ShieldedNullifierStream,
    RustShieldedNullifierStream,
    ShieldedNullifierMatchRaw
);

// =============================================================================
// Subscription factory functions.
// =============================================================================

/// Open the indexer's `dustLedgerEvents` subscription. Resumes from
/// `start_id` (exclusive) when set; otherwise starts from the beginning
/// of the stream.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_dust_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<Arc<DustLedgerEventStream>, IndexerError> {
    let stream = subscribe_dust_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(DustLedgerEventStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `unshieldedTransactions` subscription for the given Bech32m
/// address.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_unshielded_tx_subscription(
    indexer_http_url: String,
    address: String,
    start_id: Option<i64>,
) -> Result<Arc<UnshieldedTxStream>, IndexerError> {
    let stream = subscribe_unshielded_transactions(&indexer_http_url, &address, start_id)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(UnshieldedTxStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `shieldedTransactions` subscription for the wallet's
/// session id (returned by [`crate::indexer::IndexerClient::connect`]).
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_shielded_tx_subscription(
    indexer_http_url: String,
    session_id: String,
    start_index: Option<i64>,
) -> Result<Arc<ShieldedTxStream>, IndexerError> {
    let stream = subscribe_shielded_transactions(&indexer_http_url, &session_id, start_index)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(ShieldedTxStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `blocks` subscription. Resumes from a specific block hash
/// or height when supplied via `start_hash` / `start_height` (mutually
/// exclusive — pass at most one).
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_block_subscription(
    indexer_http_url: String,
    start_hash: Option<String>,
    start_height: Option<i64>,
) -> Result<Arc<BlockStream>, IndexerError> {
    let offset = match (start_hash, start_height) {
        (Some(_), Some(_)) => {
            return Err(IndexerError::InvalidResponse {
                details: "open_block_subscription: pass at most one of start_hash / start_height"
                    .to_owned(),
            })
        }
        (Some(h), None) => Some(moonproof_indexer_client::BlockOffset::Hash(h)),
        (None, Some(n)) => Some(moonproof_indexer_client::BlockOffset::Height(n)),
        (None, None) => None,
    };
    let stream = subscribe_blocks(&indexer_http_url, offset)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(BlockStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `contractActions(address)` subscription. Resumes from a
/// specific block hash or height when supplied (mutually exclusive —
/// the underlying GraphQL contract-action subscription only accepts a
/// block-level offset).
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_contract_action_subscription(
    indexer_http_url: String,
    address: String,
    start_block_hash: Option<String>,
    start_block_height: Option<i64>,
) -> Result<Arc<ContractActionStream>, IndexerError> {
    use moonproof_indexer_client::BlockOffset;
    let offset = match (start_block_hash, start_block_height) {
        (None, None) => None,
        (Some(h), None) => Some(BlockOffset::Hash(h)),
        (None, Some(n)) => Some(BlockOffset::Height(n)),
        (Some(_), Some(_)) => {
            return Err(IndexerError::InvalidResponse {
                details: "open_contract_action_subscription: pass at most one of \
                          start_block_hash / start_block_height"
                    .to_owned(),
            });
        }
    };
    let stream = subscribe_contract_actions(&indexer_http_url, &address, offset)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(ContractActionStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `zswapLedgerEvents(id)` subscription.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_zswap_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<Arc<ZswapLedgerEventStream>, IndexerError> {
    let stream = subscribe_zswap_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(ZswapLedgerEventStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `dustGenerations(dustAddress, blockHash, dtimeCutoffHeight)`
/// subscription.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_dust_generations_subscription(
    indexer_http_url: String,
    dust_address: String,
    block_hash: String,
    dtime_cutoff_height: i64,
) -> Result<Arc<DustGenerationsStream>, IndexerError> {
    let stream = subscribe_dust_generations(
        &indexer_http_url,
        &dust_address,
        &block_hash,
        dtime_cutoff_height,
    )
    .await
    .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(DustGenerationsStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `dustNullifierTransactions(nullifierPrefixes)` subscription.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_dust_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<Arc<DustNullifierStream>, IndexerError> {
    let stream = subscribe_dust_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(DustNullifierStream {
        inner: AsyncMutex::new(stream),
    }))
}

/// Open the `shieldedNullifierTransactions(nullifierPrefixes)`
/// subscription.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_shielded_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<Arc<ShieldedNullifierStream>, IndexerError> {
    let stream = subscribe_shielded_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| sub_err_to_indexer(&e))?;
    Ok(Arc::new(ShieldedNullifierStream {
        inner: AsyncMutex::new(stream),
    }))
}
