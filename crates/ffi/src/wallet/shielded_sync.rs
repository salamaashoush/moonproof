//! Shielded-wallet sync helpers — `decode_zswap_event` and
//! `replay_hex_zswap_events`. Pure deserialization + state replay;
//! no proving required.
//!
//! Mirrors `moonproof_wallet::shielded::sync`. Hosts driving the
//! wallet sync directly (instead of through the facade) use these
//! to fold indexer-emitted hex events into a `ShieldedState`.

use std::sync::Arc;

use moonproof_wallet::shielded::sync::{
    decode_zswap_event as rust_decode_zswap_event,
    replay_hex_zswap_events as rust_replay_hex_zswap_events,
};

use crate::error::WalletError;
use crate::wallet::midnight_keys::ZswapSecretKeys;
use crate::wallet::shielded::ShieldedState;

/// Decode a hex-encoded, tagged-serialized `Event<InMemoryDB>` into
/// the FFI byte form the rest of the shielded surface expects. The
/// `0x` prefix is tolerated.
///
/// Returns the tagged-serialized event bytes — hosts treat them as
/// opaque blobs.
#[uniffi::export]
pub fn decode_zswap_event(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_event: String,
) -> Result<Vec<u8>, WalletError> {
    let event = rust_decode_zswap_event(&hex_event).map_err(WalletError::from)?;
    let mut buf = Vec::with_capacity(256);
    moonproof_ledger::serialize::tagged_serialize(&event, &mut buf).map_err(|e| {
        WalletError::Serialization {
            details: format!("decode_zswap_event: re-serialize: {e}"),
        }
    })?;
    Ok(buf)
}

/// Replay a list of hex-encoded zswap events into the given
/// `ShieldedState`. Returns a new state Object — the caller's
/// state is unchanged.
///
/// Errors on the first event whose hex payload doesn't decode as a
/// `tagged_serialize`d `Event<InMemoryDB>`.
#[uniffi::export]
pub fn replay_hex_zswap_events(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ShieldedState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_keys: Arc<ZswapSecretKeys>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_events: Vec<String>,
) -> Result<Arc<ShieldedState>, WalletError> {
    let snap = state.snapshot();
    let next = rust_replay_hex_zswap_events(snap, &secret_keys.inner, hex_events.iter().cloned())
        .map_err(WalletError::from)?;
    Ok(Arc::new(ShieldedState::from_inner(next)))
}
