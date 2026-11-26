//! Dust event replay + spend helpers operating directly on a
//! [`DustState`] handle.
//!
//! Mirrors `moonproof_wallet::dust::sync` plus the parts of
//! `moonproof_wallet::dust::state::DustState` that were
//! storage-bound:
//!
//! - [`decode_dust_event`] — decode one hex-encoded `Event<InMemoryDB>`
//!   into tagged-serialized event bytes (round-trip helper).
//! - [`replay_hex_dust_events`] — decode + replay a batch of hex
//!   blobs into the [`DustState`] and return the per-tx
//!   [`DustStateChangesBytes`].
//! - [`apply_events_with_changes`] — same as
//!   [`replay_hex_dust_events`] but explicit method-style naming
//!   parallel to the wallet's `DustState::apply_events_with_changes`.
//! - [`spend_coins`] — drive [`DustState::spend_coins`] from FFI;
//!   produces tagged-serialized
//!   `DustSpend<ProofPreimageMarker, InMemoryDB>` bytes, one per
//!   input, suitable for [`build_dust_balancing_intent`].
//!
//! [`build_dust_balancing_intent`]: crate::wallet::dust_ledger::build_dust_balancing_intent

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::events::Event;
use moonproof_ledger::serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_wallet::dust::sync as rust;

use crate::error::WalletError;
use crate::wallet::dust::DustState;
use crate::wallet::dust_recipes::CoinWithFee;
use crate::wallet::facade_sync::DustStateChangesBytes;
use crate::wallet::midnight_keys::DustSecretKey;

type Db = InMemoryDB;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(512);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

// =============================================================================
// decode_dust_event — round-trip helper.
// =============================================================================

/// Decode a hex-encoded, tagged-serialized `Event<InMemoryDB>` and
/// return the canonical tagged bytes (no `0x` prefix). Round-trip
/// helper that lets hosts validate a single event payload without
/// committing to a state mutation.
#[uniffi::export]
pub fn decode_dust_event(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_event: String,
) -> Result<Vec<u8>, WalletError> {
    let event: Event<Db> = rust::decode_dust_event(&hex_event).map_err(WalletError::from)?;
    ser(&event, "decode_dust_event")
}

// =============================================================================
// replay_hex_dust_events / apply_events_with_changes.
// =============================================================================

fn changes_to_bytes(
    changes: Vec<moonproof_ledger::ledger::dust::DustStateChanges>,
) -> Result<Vec<DustStateChangesBytes>, WalletError> {
    changes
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
            Ok(DustStateChangesBytes {
                received_utxos,
                spent_utxos,
                source_bytes,
            })
        })
        .collect()
}

/// Decode a list of hex-encoded `Event<InMemoryDB>` blobs and replay
/// them into `state`. Mutates the dust state in place; returns the
/// per-tx [`DustStateChangesBytes`].
///
/// This is the method-form of the wallet crate's
/// `DustState::apply_events_with_changes` — exposed under both names
/// for source-shape parity with the Rust API.
#[uniffi::export]
pub fn dust_state_apply_events_with_changes(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_key: Arc<DustSecretKey>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_events: Vec<String>,
    current_time_secs: u64,
) -> Result<Vec<DustStateChangesBytes>, WalletError> {
    let dsk = secret_key.inner.clone();
    let snap = state.snapshot();
    let (next, changes) = rust::replay_hex_events(
        snap,
        &dsk,
        &hex_events,
        Timestamp::from_secs(current_time_secs),
    )
    .map_err(WalletError::from)?;
    state.replace_inner(next);
    changes_to_bytes(changes)
}

/// Convenience alias for [`dust_state_apply_events_with_changes`] —
/// matches the wallet crate's `replay_hex_events` free-function
/// naming.
#[uniffi::export]
pub fn replay_hex_dust_events(
    state: Arc<DustState>,
    secret_key: Arc<DustSecretKey>,
    hex_events: Vec<String>,
    current_time_secs: u64,
) -> Result<Vec<DustStateChangesBytes>, WalletError> {
    dust_state_apply_events_with_changes(state, secret_key, hex_events, current_time_secs)
}

// =============================================================================
// spend_coins.
// =============================================================================

/// Spend the given dust coins through the underlying `DustLocalState`.
/// Mutates `state` in place; returns one tagged-serialized
/// `DustSpend<ProofPreimageMarker, InMemoryDB>` per input. The
/// resulting bytes are exactly what
/// [`crate::wallet::dust_ledger::build_dust_balancing_intent`]
/// consumes.
///
/// The wallet's `pending_dust` is updated to suppress these coins
/// from the available set until the chain confirms / rejects the
/// spend. To roll back a rejected spend, call
/// [`crate::wallet::dust::DustState::apply_failed`] with the
/// finalized transaction bytes.
#[uniffi::export]
pub fn dust_state_spend_coins(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_key: Arc<DustSecretKey>,
    coins: Vec<CoinWithFee>,
    current_time_secs: u64,
) -> Result<Vec<Vec<u8>>, WalletError> {
    let dsk = secret_key.inner.clone();
    let rust_coins = coins
        .into_iter()
        .map(CoinWithFee::into_rust)
        .collect::<Result<Vec<_>, _>>()?;
    let snap = state.snapshot();
    let (spends, next) = snap
        .spend_coins(&dsk, &rust_coins, Timestamp::from_secs(current_time_secs))
        .map_err(WalletError::from)?;
    state.replace_inner(next);
    spends
        .iter()
        .map(|s| ser(s, "dust_state_spend_coins.spend"))
        .collect()
}
