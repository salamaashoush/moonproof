//! Indexer subscription streams — 9 typed websocket-based GraphQL
//! streams, polling-style.
//!
//! Mirrors `crates/sdk-ffi/src/indexer_subscriptions.rs`. Each
//! stream is wrapped as a NAPI Object with an async `next()` that
//! resolves to `Some(JSON_string)` for the next tick or `null` when
//! the server sends `complete`.
//!
//! Ticks ride as JSON strings so hosts `JSON.parse` for full typed
//! access. The underlying typed records are documented in
//! `moonproof_indexer_client::types`.

use moonproof_indexer_client::{
    subscribe_blocks, subscribe_contract_actions, subscribe_dust_generations,
    subscribe_dust_ledger_events, subscribe_dust_nullifier_transactions,
    subscribe_shielded_nullifier_transactions, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, subscribe_zswap_ledger_events,
    BlockOffset as RustBlockOffset, BlockStream as RustBlockStream,
    ContractActionStream as RustContractActionStream,
    DustGenerationsStream as RustDustGenerationsStream,
    DustLedgerEventStream as RustDustLedgerEventStream,
    DustNullifierStream as RustDustNullifierStream,
    ShieldedNullifierStream as RustShieldedNullifierStream,
    ShieldedTxStream as RustShieldedTxStream, UnshieldedTxStream as RustUnshieldedTxStream,
    ZswapLedgerEventStream as RustZswapLedgerEventStream,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use tokio::sync::Mutex as AsyncMutex;

fn err(prefix: &'static str, e: impl std::fmt::Display) -> Error {
    Error::from_reason(format!("{prefix}: {e}"))
}

fn json<T: serde::Serialize>(value: &T, ctx: &'static str) -> Result<String> {
    serde_json::to_string(value).map_err(|e| err(ctx, e))
}

// ============================================================================
// Stream Objects with async next()
// ============================================================================

macro_rules! stream_object {
    ($name:ident, $rust_stream:ty, $ctx:literal) => {
        #[napi]
        pub struct $name {
            inner: AsyncMutex<$rust_stream>,
        }

        #[napi]
        impl $name {
            /// Block on the next tick. Resolves to `null` when the
            /// server sends `complete` and the stream ends. The tick
            /// is JSON-encoded; `JSON.parse` on the host for typed
            /// access.
            #[napi]
            pub async fn next(&self) -> Result<Option<String>> {
                use futures::StreamExt;
                let mut guard = self.inner.lock().await;
                match guard.next().await {
                    Some(Ok(item)) => Ok(Some(json(&item, $ctx)?)),
                    Some(Err(e)) => Err(err($ctx, e)),
                    None => Ok(None),
                }
            }
        }
    };
}

stream_object!(
    DustLedgerEventStream,
    RustDustLedgerEventStream,
    "DustLedgerEventStream.next"
);
stream_object!(
    UnshieldedTxStream,
    RustUnshieldedTxStream,
    "UnshieldedTxStream.next"
);
stream_object!(
    ShieldedTxStream,
    RustShieldedTxStream,
    "ShieldedTxStream.next"
);
stream_object!(BlockStream, RustBlockStream, "BlockStream.next");
stream_object!(
    ContractActionStream,
    RustContractActionStream,
    "ContractActionStream.next"
);
stream_object!(
    ZswapLedgerEventStream,
    RustZswapLedgerEventStream,
    "ZswapLedgerEventStream.next"
);
stream_object!(
    DustGenerationsStream,
    RustDustGenerationsStream,
    "DustGenerationsStream.next"
);
stream_object!(
    DustNullifierStream,
    RustDustNullifierStream,
    "DustNullifierStream.next"
);
stream_object!(
    ShieldedNullifierStream,
    RustShieldedNullifierStream,
    "ShieldedNullifierStream.next"
);

// ============================================================================
// Subscription factory functions
// ============================================================================

/// Open the `dustLedgerEvents` subscription. `start_id` resumes from
/// the given event id (exclusive) when set.
#[napi]
pub async fn open_dust_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<DustLedgerEventStream> {
    let stream = subscribe_dust_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| err("open_dust_ledger_event_subscription", e))?;
    Ok(DustLedgerEventStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `unshieldedTransactions(address)` subscription.
#[napi]
pub async fn open_unshielded_tx_subscription(
    indexer_http_url: String,
    address: String,
    start_id: Option<i64>,
) -> Result<UnshieldedTxStream> {
    let stream = subscribe_unshielded_transactions(&indexer_http_url, &address, start_id)
        .await
        .map_err(|e| err("open_unshielded_tx_subscription", e))?;
    Ok(UnshieldedTxStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `shieldedTransactions(sessionId)` subscription.
#[napi]
pub async fn open_shielded_tx_subscription(
    indexer_http_url: String,
    session_id: String,
    start_index: Option<i64>,
) -> Result<ShieldedTxStream> {
    let stream = subscribe_shielded_transactions(&indexer_http_url, &session_id, start_index)
        .await
        .map_err(|e| err("open_shielded_tx_subscription", e))?;
    Ok(ShieldedTxStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `blocks` subscription. `start_hash` and `start_height`
/// are mutually exclusive — pass at most one.
#[napi]
pub async fn open_block_subscription(
    indexer_http_url: String,
    start_hash: Option<String>,
    start_height: Option<i64>,
) -> Result<BlockStream> {
    let offset = match (start_hash, start_height) {
        (Some(_), Some(_)) => {
            return Err(Error::from_reason(
                "open_block_subscription: pass at most one of start_hash / start_height",
            ))
        }
        (Some(h), None) => Some(RustBlockOffset::Hash(h)),
        (None, Some(n)) => Some(RustBlockOffset::Height(n)),
        (None, None) => None,
    };
    let stream = subscribe_blocks(&indexer_http_url, offset)
        .await
        .map_err(|e| err("open_block_subscription", e))?;
    Ok(BlockStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `contractActions(address)` subscription. `start_block_hash`
/// and `start_block_height` are mutually exclusive.
#[napi]
pub async fn open_contract_action_subscription(
    indexer_http_url: String,
    address: String,
    start_block_hash: Option<String>,
    start_block_height: Option<i64>,
) -> Result<ContractActionStream> {
    let offset = match (start_block_hash, start_block_height) {
        (None, None) => None,
        (Some(h), None) => Some(RustBlockOffset::Hash(h)),
        (None, Some(n)) => Some(RustBlockOffset::Height(n)),
        (Some(_), Some(_)) => {
            return Err(Error::from_reason(
                "open_contract_action_subscription: pass at most one of start_block_hash / \
                 start_block_height",
            ))
        }
    };
    let stream = subscribe_contract_actions(&indexer_http_url, &address, offset)
        .await
        .map_err(|e| err("open_contract_action_subscription", e))?;
    Ok(ContractActionStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `zswapLedgerEvents` subscription.
#[napi]
pub async fn open_zswap_ledger_event_subscription(
    indexer_http_url: String,
    start_id: Option<i64>,
) -> Result<ZswapLedgerEventStream> {
    let stream = subscribe_zswap_ledger_events(&indexer_http_url, start_id)
        .await
        .map_err(|e| err("open_zswap_ledger_event_subscription", e))?;
    Ok(ZswapLedgerEventStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `dustGenerations(dustAddress, blockHash, dtimeCutoffHeight)`
/// subscription. Serves a snapshot at `block_hash_hex` and completes;
/// re-subscribe at a newer block hash to advance.
#[napi]
pub async fn open_dust_generations_subscription(
    indexer_http_url: String,
    dust_address_hex: String,
    block_hash_hex: String,
    dtime_cutoff_height: i64,
) -> Result<DustGenerationsStream> {
    let stream = subscribe_dust_generations(
        &indexer_http_url,
        &dust_address_hex,
        &block_hash_hex,
        dtime_cutoff_height,
    )
    .await
    .map_err(|e| err("open_dust_generations_subscription", e))?;
    Ok(DustGenerationsStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `dustNullifierTransactions(prefixes)` subscription.
#[napi]
pub async fn open_dust_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<DustNullifierStream> {
    let stream = subscribe_dust_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| err("open_dust_nullifier_subscription", e))?;
    Ok(DustNullifierStream {
        inner: AsyncMutex::new(stream),
    })
}

/// Open the `shieldedNullifierTransactions(prefixes)` subscription.
#[napi]
pub async fn open_shielded_nullifier_subscription(
    indexer_http_url: String,
    nullifier_prefixes_hex: Vec<String>,
    from_block: Option<i64>,
    to_block: Option<i64>,
) -> Result<ShieldedNullifierStream> {
    let stream = subscribe_shielded_nullifier_transactions(
        &indexer_http_url,
        &nullifier_prefixes_hex,
        from_block,
        to_block,
    )
    .await
    .map_err(|e| err("open_shielded_nullifier_subscription", e))?;
    Ok(ShieldedNullifierStream {
        inner: AsyncMutex::new(stream),
    })
}
