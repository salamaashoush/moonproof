//! Hex codec free fns for `ContractState` + `ContractAddress`.
//!
//! Mirrors `packages/runtime/src/napi/state.rs`. Hosts use these to
//! cross the indexer's `contractAction.state` field — wire shape is
//! hex-encoded tagged-serialize bytes — without reaching for midnight
//! crates directly.

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;

use crate::error::RuntimeFfiError;

/// Decode a hex-encoded `ContractState<InMemoryDB>` into its canonical
/// tagged-serialize bytes (re-serialised through the round-trip so
/// invalid bytes surface as a clean error).
#[uniffi::export]
pub fn decode_contract_state_hex(state_hex: String) -> Result<Vec<u8>, RuntimeFfiError> {
    let bytes = hex::decode(&state_hex)
        .map_err(|e| RuntimeFfiError::runtime(format!("decode_contract_state_hex: {e}")))?;
    let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_slice())
        .map_err(|e| RuntimeFfiError::runtime(format!("decode_contract_state_hex: parse: {e}")))?;
    let mut out = Vec::with_capacity(bytes.len());
    tagged_serialize(&state, &mut out).map_err(|e| {
        RuntimeFfiError::runtime(format!("decode_contract_state_hex: re-serialize: {e}"))
    })?;
    Ok(out)
}

/// Encode tagged-serialized `ContractState<InMemoryDB>` bytes as the
/// hex form the indexer's `contractAction.state` field uses.
#[uniffi::export]
pub fn encode_contract_state_hex(state_bytes: Vec<u8>) -> Result<String, RuntimeFfiError> {
    let _state: ContractState<InMemoryDB> = tagged_deserialize(&mut state_bytes.as_slice())
        .map_err(|e| RuntimeFfiError::runtime(format!("encode_contract_state_hex: parse: {e}")))?;
    Ok(hex::encode(&state_bytes))
}

/// Encode a `ContractAddress` (as tagged-serialize bytes) to its
/// canonical hex form.
#[uniffi::export]
pub fn address_to_hex(address_bytes: Vec<u8>) -> Result<String, RuntimeFfiError> {
    let _addr: ContractAddress = tagged_deserialize(&mut address_bytes.as_slice())
        .map_err(|e| RuntimeFfiError::runtime(format!("address_to_hex: parse: {e}")))?;
    Ok(hex::encode(&address_bytes))
}

/// Encode a `ContractAddress` directly from its 32 raw bytes.
#[uniffi::export]
pub fn contract_address_to_hex(address_bytes: Vec<u8>) -> Result<String, RuntimeFfiError> {
    if address_bytes.len() != 32 {
        return Err(RuntimeFfiError::runtime(format!(
            "contract_address_to_hex: expected 32 bytes, got {}",
            address_bytes.len()
        )));
    }
    Ok(hex::encode(&address_bytes))
}

/// Parse a 64-hex-char address into the raw 32 bytes.
#[uniffi::export]
pub fn decode_contract_address(hex_str: String) -> Result<Vec<u8>, RuntimeFfiError> {
    let bytes = hex::decode(&hex_str)
        .map_err(|e| RuntimeFfiError::runtime(format!("decode_contract_address: {e}")))?;
    if bytes.len() != 32 {
        return Err(RuntimeFfiError::runtime(format!(
            "decode_contract_address: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    Ok(bytes)
}
