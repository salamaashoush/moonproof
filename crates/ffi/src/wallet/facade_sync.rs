//! Facade sync helpers — fan-in of sub-wallet subscription streams.
//!
//! Mirrors `moonproof_wallet::facade::sync`. Three pure functions
//! drain a batch of ticks per sub-wallet into the facade state:
//!
//! - [`fold_unshielded_ticks`] — folds `UnshieldedTxRaw` ticks +
//!   advances the facade-owned unshielded `SyncProgress`.
//! - [`fold_shielded_ticks`] — folds `ShieldedTxRaw` ticks (the
//!   shielded sub-wallet owns its own `SyncProgress`).
//! - [`fold_dust_events`] — folds hex-encoded `Event<InMemoryDB>`
//!   blobs (the indexer's per-tx event stream is already hex on the
//!   wire) and returns the per-tx [`DustStateChanges`] alongside the
//!   updated state.
//!
//! Each helper mutates `state` in place and returns either nothing
//! (the unshielded / shielded variants) or the per-tx changes (dust).
//!
//! ## Where this stops
//!
//! The "sync forever in the background" loop belongs to a future
//! runtime module. These are one-shot drains — the caller decides
//! when to invoke them.

use std::sync::Arc;

use moonproof_indexer_client::{
    ShieldedTxRaw as RustShieldedTxRaw, UnshieldedTxRaw as RustUnshieldedTxRaw,
};
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_wallet::facade::sync as rust;

use crate::error::WalletError;
use crate::indexer_subscriptions::{ShieldedTxRaw, UnshieldedTxRaw};
use crate::wallet::facade::FacadeState;
use crate::wallet::midnight_keys::{DustSecretKey, ZswapSecretKeys};

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32], WalletError> {
    <[u8; 32]>::try_from(v).map_err(|_| WalletError::Serialization {
        details: format!("{name}: expected 32 bytes, got {}", v.len()),
    })
}

// =============================================================================
// fold_unshielded_ticks.
// =============================================================================

/// Fold a batch of unshielded subscription ticks into `state`.
/// Mutates the facade in place: advances the facade-owned unshielded
/// `SyncProgress` based on tx ids + progress sentinels and replays
/// each transaction tick through the unshielded sub-wallet.
///
/// `owner_bytes` must be exactly 32 bytes — the wallet's owner
/// address bytes used to filter relevant outputs.
#[uniffi::export]
pub fn fold_unshielded_ticks(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    owner_bytes: Vec<u8>,
    ticks: Vec<UnshieldedTxRaw>,
) -> Result<(), WalletError> {
    let owner = bytes32("fold_unshielded_ticks.owner_bytes", &owner_bytes)?;
    let rust_ticks: Vec<RustUnshieldedTxRaw> = ticks.into_iter().map(Into::into).collect();
    state.transform_with(|inner| {
        let next =
            rust::fold_unshielded_ticks(inner, owner, rust_ticks).map_err(WalletError::from)?;
        Ok(((), next))
    })
}

// =============================================================================
// fold_shielded_ticks.
// =============================================================================

/// Fold a batch of shielded subscription ticks into `state`. Mutates
/// the facade in place. The shielded sub-wallet owns its own
/// `SyncProgress`, so this helper just delegates to the wallet
/// crate's `fold_shielded_ticks` and flips `is_connected = true`.
#[uniffi::export]
pub fn fold_shielded_ticks(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_keys: Arc<ZswapSecretKeys>,
    ticks: Vec<ShieldedTxRaw>,
) -> Result<(), WalletError> {
    let zswap = secret_keys.inner.clone();
    let rust_ticks: Vec<RustShieldedTxRaw> = ticks.into_iter().map(Into::into).collect();
    state.transform_with(|inner| {
        let next =
            rust::fold_shielded_ticks(inner, &zswap, rust_ticks).map_err(WalletError::from)?;
        Ok(((), next))
    })
}

// =============================================================================
// fold_dust_events.
// =============================================================================

/// One per-tx `DustStateChanges` entry from a [`fold_dust_events`]
/// batch. The wallet's `DustStateChanges` doesn't implement
/// `Serializable` itself, so we project its fields:
/// `received_utxos` and `spent_utxos` ride as lists of
/// tagged-serialized `QualifiedDustOutput` bytes; `source` rides as
/// a tagged-serialized `TransactionHash`.
#[derive(Clone, uniffi::Record)]
pub struct DustStateChangesBytes {
    pub received_utxos: Vec<Vec<u8>>,
    pub spent_utxos: Vec<Vec<u8>>,
    pub source_bytes: Vec<u8>,
}

/// Fold a batch of hex-encoded dust ledger event blobs into `state`.
/// Mutates the facade in place. Returns the per-tx
/// [`DustStateChangesBytes`] (one entry per dust-bearing transaction
/// in the batch) so downstream tx-history hooks can consume them.
///
/// `event_hex_blobs` come from the indexer's
/// `dustLedgerEvents.raw` field — the same hex form the
/// `decode_dust_event` helper consumes.
#[uniffi::export]
pub fn fold_dust_events(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_key: Arc<DustSecretKey>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    event_hex_blobs: Vec<String>,
    current_time_secs: u64,
) -> Result<Vec<DustStateChangesBytes>, WalletError> {
    let dsk = secret_key.inner.clone();
    state.transform_with(|inner| {
        let (next, changes) = rust::fold_dust_events(
            inner,
            &dsk,
            &event_hex_blobs,
            Timestamp::from_secs(current_time_secs),
        )
        .map_err(WalletError::from)?;
        let serialized = changes
            .into_iter()
            .map(|c| {
                let received_utxos = c
                    .received_utxos
                    .iter()
                    .map(|u| ser(u, "DustStateChanges.received_utxos"))
                    .collect::<Result<Vec<_>, _>>()?;
                let spent_utxos = c
                    .spent_utxos
                    .iter()
                    .map(|u| ser(u, "DustStateChanges.spent_utxos"))
                    .collect::<Result<Vec<_>, _>>()?;
                let source_bytes = ser(&c.source, "DustStateChanges.source")?;
                Ok::<DustStateChangesBytes, WalletError>(DustStateChangesBytes {
                    received_utxos,
                    spent_utxos,
                    source_bytes,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((serialized, next))
    })
}
