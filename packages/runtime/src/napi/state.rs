//! Contract state introspection — `ContractRuntimeState` +
//! `fold_contract_actions` + `decode_contract_state_hex` /
//! `encode_contract_state_hex` / `address_to_hex`.
//!
//! Mirrors `crates/sdk-ffi/src/runtime_state.rs`. The lifecycle:
//!
//! 1. Construct a `ContractRuntimeState` from an indexer
//!    `contractAction(...)` first-tick (or its `address` + parsed
//!    `state` bytes).
//! 2. Drive forward by feeding additional ticks via [`fold_contract_actions`]
//!    — the underlying `ZSwap` state advances as the chain emits new
//!    contract actions.

use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// Helpers
// ============================================================================

/// Decode a hex-encoded `ContractState<InMemoryDB>` into its
/// canonical tagged-serialize bytes.
#[napi]
pub fn decode_contract_state_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    state_hex: String,
) -> Result<Uint8Array> {
    let bytes = hex::decode(&state_hex)
        .map_err(|e| Error::from_reason(format!("decode_contract_state_hex: {e}")))?;
    let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_slice())
        .map_err(|e| Error::from_reason(format!("decode_contract_state_hex: parse: {e}")))?;
    let mut out = Vec::with_capacity(bytes.len());
    tagged_serialize(&state, &mut out)
        .map_err(|e| Error::from_reason(format!("decode_contract_state_hex: re-serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

/// Encode a tagged-serialized `ContractState<InMemoryDB>` byte
/// stream as the hex form the indexer's
/// `contractAction.state` field uses.
#[napi]
pub fn encode_contract_state_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    state_bytes: Uint8Array,
) -> Result<String> {
    // Validate — refuse to emit hex for bytes that don't parse.
    let _state: ContractState<InMemoryDB> = tagged_deserialize(&mut state_bytes.as_ref())
        .map_err(|e| Error::from_reason(format!("encode_contract_state_hex: parse: {e}")))?;
    Ok(hex::encode(state_bytes.as_ref()))
}

/// Encode a `ContractAddress` (as tagged-serialize bytes) to its
/// canonical hex form.
#[napi]
pub fn address_to_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    address_bytes: Uint8Array,
) -> Result<String> {
    let _addr: ContractAddress = tagged_deserialize(&mut address_bytes.as_ref())
        .map_err(|e| Error::from_reason(format!("address_to_hex: parse: {e}")))?;
    Ok(hex::encode(address_bytes.as_ref()))
}

/// Encode a `ContractAddress` directly from its 32 raw bytes (the
/// shape `moonproof_runtime::contract_address_to_hex` produces).
#[napi]
pub fn contract_address_to_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    address_bytes: Uint8Array,
) -> Result<String> {
    if address_bytes.len() != 32 {
        return Err(Error::from_reason(format!(
            "contract_address_to_hex: expected 32 bytes, got {}",
            address_bytes.len()
        )));
    }
    Ok(hex::encode(address_bytes.as_ref()))
}

/// Parse a 64-hex-char address into the raw 32 bytes — inverse of
/// [`contract_address_to_hex`].
#[napi]
pub fn decode_contract_address(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    hex_str: String,
) -> Result<Uint8Array> {
    let bytes = hex::decode(&hex_str)
        .map_err(|e| Error::from_reason(format!("decode_contract_address: {e}")))?;
    if bytes.len() != 32 {
        return Err(Error::from_reason(format!(
            "decode_contract_address: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    Ok(Uint8Array::from(bytes))
}
