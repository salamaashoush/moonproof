//! [`ContractRuntimeState`] — the per-contract client-side view.
//!
//! Port of the state-tracking half of `FoundContract` /
//! `DeployedContract` in `@midnight-ntwrk/midnight-js-contracts`.
//! Holds a plain read-only snapshot the caller owns by value. Private
//! state is the caller's responsibility — see the crate-level `lib.rs`
//! docs for the witness-bytes-at-call-time contract.
//!
//! # What lives here
//!
//! - [`ContractRuntimeState`] — a bundle of:
//!   - the [`ContractAddress`] the state lives at,
//!   - the latest [`ContractState<InMemoryDB>`] we've observed (which
//!     wraps the [`ChargedState`] — see the `charged_state()` accessor
//!     if that's the field you care about),
//!   - the transaction id + block height of the indexer tick that
//!     produced the current snapshot, so higher-level code can tell
//!     whether a freshly-observed event is new.
//! - [`fold_contract_actions`] — one-shot fan-in that replays a batch
//!   of [`ContractActionTickRaw`] ticks into a
//!   [`ContractRuntimeState`]. Mirrors the wallet facade's batch-drain
//!   pattern (`facade::sync::fold_unshielded_ticks`).
//!
//! # What does NOT live here
//!
//! - The long-lived "sync forever in the background" loop — that's
//!   the [`crate::sync`] module's job, built on top of
//!   [`moonproof_indexer_client::subscribe_contract_actions`].
//! - The one-shot indexer lookup that bootstraps the runtime state
//!   from a deployed contract's address — that's
//!   [`crate::query::find_deployed_contract`].
//!
//! [`ChargedState`]: midnight_onchain_runtime::state::ChargedState

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::{ChargedState, ContractState};
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use moonproof_indexer_client::ContractActionTickRaw;

use crate::error::{ContractRuntimeError, Result};

/// The client-side view of a single deployed contract.
///
/// Built initially from a deploy side-effect (see
/// [`crate::deploy::build_deploy_recipe`]) or from the indexer
/// (see [`crate::query::find_deployed_contract`]), then advanced by
/// replaying [`ContractActionTickRaw`] events via
/// [`fold_contract_actions`].
#[derive(Debug, Clone)]
pub struct ContractRuntimeState {
    address: ContractAddress,
    current_state: ContractState<InMemoryDB>,
    last_observed_tx_id: Option<i64>,
    last_observed_block_height: Option<i64>,
}

impl ContractRuntimeState {
    /// Construct a new runtime state with the given address and
    /// initial contract state.
    ///
    /// Used right after a local deploy when we know the
    /// deterministically-derived contract address and the
    /// [`ContractState`] we asked the ledger to install, before any
    /// indexer round-trip.
    #[must_use]
    pub fn new(address: ContractAddress, current_state: ContractState<InMemoryDB>) -> Self {
        Self {
            address,
            current_state,
            last_observed_tx_id: None,
            last_observed_block_height: None,
        }
    }

    /// Construct a new runtime state by parsing a
    /// [`ContractActionTickRaw`] — typically the first tick returned
    /// by `find_deployed_contract`'s `contractAction` query.
    ///
    /// The tick's `address` field must decode to the same
    /// [`ContractAddress`] as the tick's declared `state` blob
    /// indicates — we compare the caller-expected address against the
    /// one carried in the tick to guard against mis-routed replies.
    ///
    /// # Errors
    ///
    /// - [`ContractRuntimeError::HexDecode`] if the tick's `address`
    ///   or `state` hex fails to decode.
    /// - [`ContractRuntimeError::Deserialize`] if the state bytes
    ///   aren't a well-formed tagged [`ContractState`] blob.
    /// - [`ContractRuntimeError::AddressMismatch`] if `expected`
    ///   doesn't match the tick's address.
    pub fn from_observed(expected: ContractAddress, tick: &ContractActionTickRaw) -> Result<Self> {
        let tick_address = decode_contract_address(&tick.address)?;
        if tick_address != expected {
            return Err(ContractRuntimeError::AddressMismatch {
                expected: contract_address_to_hex(&expected),
                got: tick.address.clone(),
            });
        }
        let current_state = decode_contract_state(&tick.state)?;
        Ok(Self {
            address: expected,
            current_state,
            last_observed_tx_id: Some(tick.transaction_id),
            last_observed_block_height: Some(tick.block.height),
        })
    }

    /// The [`ContractAddress`] this state lives at.
    #[inline]
    #[must_use]
    pub fn address(&self) -> &ContractAddress {
        &self.address
    }

    /// Hex-string encoding of the contract address, matching the
    /// indexer's on-the-wire convention (64 lower-case hex chars, no
    /// prefix).
    #[must_use]
    pub fn address_hex(&self) -> String {
        contract_address_to_hex(&self.address)
    }

    /// The latest observed [`ContractState`]. Holds the on-chain
    /// operations map, the maintenance authority, the per-token
    /// balance, and — via [`ContractState::data`] — the
    /// [`ChargedState`] that carries the actual contract state tree.
    #[inline]
    #[must_use]
    pub fn current_state(&self) -> &ContractState<InMemoryDB> {
        &self.current_state
    }

    /// The [`ChargedState`] lifted out of [`Self::current_state`].
    /// Convenience for code that only cares about the state tree and
    /// its cost tracking, not the operations / authority bookkeeping.
    ///
    /// [`ChargedState`]: midnight_onchain_runtime::state::ChargedState
    #[inline]
    #[must_use]
    pub fn charged_state(&self) -> &ChargedState<InMemoryDB> {
        &self.current_state.data
    }

    /// The transaction id of the most recent tick we folded in, or
    /// `None` if this state hasn't been advanced by any indexer
    /// observation yet.
    #[inline]
    #[must_use]
    pub fn last_observed_tx_id(&self) -> Option<i64> {
        self.last_observed_tx_id
    }

    /// The block height of the most recent tick we folded in, or
    /// `None` if this state hasn't been advanced by any indexer
    /// observation yet.
    #[inline]
    #[must_use]
    pub fn last_observed_block_height(&self) -> Option<i64> {
        self.last_observed_block_height
    }
}

/// Hex-encode a [`ContractAddress`] in the same lower-case-64-char
/// convention the indexer uses on the wire.
#[must_use]
pub fn contract_address_to_hex(address: &ContractAddress) -> String {
    hex::encode(address.0 .0)
}

/// Parse a 64-hex-char address into a [`ContractAddress`].
///
/// # Errors
///
/// - [`ContractRuntimeError::HexDecode`] if the input isn't valid hex.
/// - [`ContractRuntimeError::Deserialize`] if the decoded byte length
///   isn't exactly 32.
pub fn decode_contract_address(hex_str: &str) -> Result<ContractAddress> {
    let bytes = hex::decode(hex_str)?;
    if bytes.len() != 32 {
        return Err(ContractRuntimeError::Deserialize {
            context: "decode_contract_address: expected 32 bytes",
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("got {} bytes", bytes.len()),
            ),
        });
    }
    let mut hash_bytes = [0u8; 32];
    hash_bytes.copy_from_slice(&bytes);
    Ok(ContractAddress(midnight_base_crypto::hash::HashOutput(
        hash_bytes,
    )))
}

/// Parse a hex-encoded tagged [`ContractState`] blob (as the indexer
/// returns on `contractAction.state`) into a
/// [`ContractState<InMemoryDB>`].
///
/// # Errors
///
/// - [`ContractRuntimeError::HexDecode`] for invalid hex.
/// - [`ContractRuntimeError::Deserialize`] if the tag doesn't match or
///   the payload doesn't parse.
pub fn decode_contract_state(hex_str: &str) -> Result<ContractState<InMemoryDB>> {
    let bytes = hex::decode(hex_str)?;
    tagged_deserialize::<ContractState<InMemoryDB>>(&mut bytes.as_slice()).map_err(|e| {
        ContractRuntimeError::Deserialize {
            context: "tagged_deserialize(ContractState)",
            source: e,
        }
    })
}

/// Tagged-serialize a [`ContractState<InMemoryDB>`] to hex — inverse
/// of [`decode_contract_state`]. Used by tests and by any caller
/// that wants to feed a locally-built state through the same pipeline
/// the indexer would emit.
///
/// # Errors
///
/// - [`ContractRuntimeError::Serialize`] if the underlying writer
///   fails (practically never happens with a `Vec<u8>` sink).
pub fn encode_contract_state(state: &ContractState<InMemoryDB>) -> Result<String> {
    let mut buf = Vec::new();
    tagged_serialize(state, &mut buf).map_err(|e| ContractRuntimeError::Serialize {
        context: "tagged_serialize(ContractState)",
        source: e,
    })?;
    Ok(hex::encode(buf))
}

/// Replay a batch of [`ContractActionTickRaw`] ticks into a
/// [`ContractRuntimeState`].
///
/// Ticks whose `address` doesn't match the state's address are
/// skipped — the caller is expected to subscribe with the address
/// filter in place, but we guard anyway so a mis-routed tick doesn't
/// corrupt state.
///
/// For matching ticks, the tick's `state` blob replaces the runtime
/// state's `current_state` regardless of whether it's a Deploy, Call,
/// or Update action — the indexer always sends the post-action full
/// state, not a delta. We also advance `last_observed_tx_id` and
/// `last_observed_block_height` monotonically.
///
/// # Errors
///
/// - [`ContractRuntimeError::HexDecode`] if a tick's `address` or
///   `state` hex fails to decode.
/// - [`ContractRuntimeError::Deserialize`] if a tick's `state` bytes
///   aren't a well-formed [`ContractState`] blob.
pub fn fold_contract_actions<I>(
    state: ContractRuntimeState,
    ticks: I,
) -> Result<ContractRuntimeState>
where
    I: IntoIterator<Item = ContractActionTickRaw>,
{
    let mut state = state;
    let expected_hex = state.address_hex();
    for tick in ticks {
        if tick.address != expected_hex {
            continue;
        }
        let new_contract_state = decode_contract_state(&tick.state)?;
        state.current_state = new_contract_state;
        state.last_observed_tx_id = Some(match state.last_observed_tx_id {
            Some(prev) => prev.max(tick.transaction_id),
            None => tick.transaction_id,
        });
        state.last_observed_block_height = Some(match state.last_observed_block_height {
            Some(prev) => prev.max(tick.block.height),
            None => tick.block.height,
        });
        // State-replacement is uniform across Deploy / Call / Update:
        // the indexer sends the full post-action ContractState every
        // time. We deliberately don't branch on `tick.kind` here; any
        // caller that cares about kind-specific follow-up reads it
        // from the tick directly.
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_base_crypto::hash::{HashOutput, PERSISTENT_HASH_BYTES};
    use midnight_onchain_runtime::state::{ContractOperation, ContractState};
    use moonproof_indexer_client::{BlockRef, ContractActionKind, ContractActionTickRaw};

    fn dummy_contract_state() -> ContractState<InMemoryDB> {
        use midnight_onchain_runtime::state::{ContractMaintenanceAuthority, EntryPointBuf};
        use midnight_storage::storage::HashMap;
        let op_key: EntryPointBuf = b"noop"[..].into();
        ContractState::<InMemoryDB>::new(
            midnight_onchain_runtime::state::StateValue::Null,
            HashMap::new().insert(op_key, ContractOperation::new(None)),
            ContractMaintenanceAuthority::default(),
        )
    }

    fn dummy_address(byte: u8) -> ContractAddress {
        ContractAddress(HashOutput([byte; PERSISTENT_HASH_BYTES]))
    }

    fn tick(
        kind: ContractActionKind,
        address: &str,
        state_hex: String,
        tx_id: i64,
        height: i64,
    ) -> ContractActionTickRaw {
        ContractActionTickRaw {
            kind,
            address: address.to_owned(),
            state: state_hex,
            zswap_state: String::new(),
            unshielded_balances: Vec::new(),
            entry_point: None,
            transaction_id: tx_id,
            transaction_hash: "0xdeadbeef".to_owned(),
            block: BlockRef {
                hash: "0xcafebabe".to_owned(),
                height,
            },
        }
    }

    #[test]
    fn new_stores_address_and_state() {
        let addr = dummy_address(0x01);
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        assert_eq!(state.address(), &addr);
        assert_eq!(state.address_hex().len(), 64);
        assert!(state.last_observed_tx_id().is_none());
        assert!(state.last_observed_block_height().is_none());
        assert_eq!(
            state.address_hex(),
            "0101010101010101010101010101010101010101010101010101010101010101",
        );
    }

    #[test]
    fn charged_state_is_current_state_data() {
        let state = ContractRuntimeState::new(dummy_address(0x02), dummy_contract_state());
        let charged = state.charged_state();
        // Compare by identity through the exposed accessor.
        let from_full = &state.current_state().data;
        assert!(std::ptr::eq(charged, from_full));
    }

    #[test]
    fn contract_address_roundtrips_through_hex() {
        let addr = dummy_address(0xab);
        let hex = contract_address_to_hex(&addr);
        let back = decode_contract_address(&hex).unwrap();
        assert_eq!(addr, back);
    }

    #[test]
    fn decode_contract_address_rejects_short_input() {
        let err = decode_contract_address("deadbeef").unwrap_err();
        matches!(err, ContractRuntimeError::Deserialize { .. });
    }

    #[test]
    fn decode_contract_address_rejects_invalid_hex() {
        let err = decode_contract_address("not-hex").unwrap_err();
        matches!(err, ContractRuntimeError::HexDecode(_));
    }

    #[test]
    fn contract_state_roundtrips_through_hex() {
        let cs = dummy_contract_state();
        let hex = encode_contract_state(&cs).unwrap();
        let back = decode_contract_state(&hex).unwrap();
        // We can't compare ContractState directly (no PartialEq on the
        // inner storage maps across separate InMemoryDB instances), so
        // verify via the re-encoded form.
        let reencoded = encode_contract_state(&back).unwrap();
        assert_eq!(hex, reencoded);
    }

    #[test]
    fn decode_contract_state_rejects_malformed_hex() {
        let err = decode_contract_state("zzzz").unwrap_err();
        matches!(err, ContractRuntimeError::HexDecode(_));
    }

    #[test]
    fn decode_contract_state_rejects_truncated_payload() {
        // One hex byte is never a valid tagged ContractState.
        let err = decode_contract_state("aa").unwrap_err();
        matches!(err, ContractRuntimeError::Deserialize { .. });
    }

    #[test]
    fn from_observed_populates_observation_markers() {
        let addr = dummy_address(0x03);
        let cs = dummy_contract_state();
        let state_hex = encode_contract_state(&cs).unwrap();
        let t = tick(
            ContractActionKind::Deploy,
            &contract_address_to_hex(&addr),
            state_hex,
            7,
            42,
        );
        let built = ContractRuntimeState::from_observed(addr, &t).unwrap();
        assert_eq!(built.address(), &addr);
        assert_eq!(built.last_observed_tx_id(), Some(7));
        assert_eq!(built.last_observed_block_height(), Some(42));
    }

    #[test]
    fn from_observed_rejects_address_mismatch() {
        let addr = dummy_address(0x04);
        let other = dummy_address(0x05);
        let cs = dummy_contract_state();
        let state_hex = encode_contract_state(&cs).unwrap();
        let t = tick(
            ContractActionKind::Deploy,
            &contract_address_to_hex(&other),
            state_hex,
            1,
            1,
        );
        let err = ContractRuntimeState::from_observed(addr, &t).unwrap_err();
        matches!(err, ContractRuntimeError::AddressMismatch { .. });
    }

    #[test]
    fn fold_empty_ticks_is_identity() {
        let addr = dummy_address(0x06);
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        let out = fold_contract_actions(state.clone(), std::iter::empty::<_>()).unwrap();
        assert_eq!(state.address(), out.address());
        assert_eq!(state.last_observed_tx_id(), out.last_observed_tx_id());
    }

    #[test]
    fn fold_advances_on_matching_tick() {
        let addr = dummy_address(0x07);
        let addr_hex = contract_address_to_hex(&addr);
        let cs = dummy_contract_state();
        let state_hex = encode_contract_state(&cs).unwrap();
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        let out = fold_contract_actions(
            state,
            [
                tick(
                    ContractActionKind::Deploy,
                    &addr_hex,
                    state_hex.clone(),
                    10,
                    100,
                ),
                tick(ContractActionKind::Call, &addr_hex, state_hex, 12, 102),
            ],
        )
        .unwrap();
        assert_eq!(out.last_observed_tx_id(), Some(12));
        assert_eq!(out.last_observed_block_height(), Some(102));
    }

    #[test]
    fn fold_ignores_non_matching_tick() {
        let addr = dummy_address(0x08);
        let other = dummy_address(0x09);
        let other_hex = contract_address_to_hex(&other);
        let state_hex = encode_contract_state(&dummy_contract_state()).unwrap();
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        let out = fold_contract_actions(
            state,
            [tick(
                ContractActionKind::Deploy,
                &other_hex,
                state_hex,
                5,
                50,
            )],
        )
        .unwrap();
        // Nothing was observed for our address, so markers stay None.
        assert!(out.last_observed_tx_id().is_none());
        assert!(out.last_observed_block_height().is_none());
    }

    #[test]
    fn fold_tracks_monotonic_observation_markers() {
        let addr = dummy_address(0x0A);
        let addr_hex = contract_address_to_hex(&addr);
        let state_hex = encode_contract_state(&dummy_contract_state()).unwrap();
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        // Feed the ticks out of order — the fold must take the max.
        let out = fold_contract_actions(
            state,
            [
                tick(
                    ContractActionKind::Call,
                    &addr_hex,
                    state_hex.clone(),
                    20,
                    200,
                ),
                tick(
                    ContractActionKind::Call,
                    &addr_hex,
                    state_hex.clone(),
                    5,
                    50,
                ),
                tick(ContractActionKind::Update, &addr_hex, state_hex, 15, 150),
            ],
        )
        .unwrap();
        assert_eq!(out.last_observed_tx_id(), Some(20));
        assert_eq!(out.last_observed_block_height(), Some(200));
    }

    #[test]
    fn fold_surfaces_malformed_state_hex() {
        let addr = dummy_address(0x0B);
        let addr_hex = contract_address_to_hex(&addr);
        let state = ContractRuntimeState::new(addr, dummy_contract_state());
        let err = fold_contract_actions(
            state,
            [tick(
                ContractActionKind::Call,
                &addr_hex,
                "zzzz".to_owned(),
                1,
                1,
            )],
        )
        .unwrap_err();
        matches!(err, ContractRuntimeError::HexDecode(_));
    }
}
