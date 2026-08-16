//! wasm bindings for [`moonproof_runtime::state`] free fns.

use js_sys::Uint8Array;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = "decodeContractStateHex")]
pub fn decode_contract_state_hex(state_hex: &str) -> Result<Uint8Array, JsValue> {
    let bytes = hex::decode(state_hex)
        .map_err(|e| JsValue::from_str(&format!("decode_contract_state_hex: {e}")))?;
    let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_slice())
        .map_err(|e| JsValue::from_str(&format!("decode_contract_state_hex parse: {e}")))?;
    let mut out = Vec::with_capacity(bytes.len());
    tagged_serialize(&state, &mut out)
        .map_err(|e| JsValue::from_str(&format!("decode_contract_state_hex re-serialize: {e}")))?;
    Ok(Uint8Array::from(out.as_slice()))
}

#[wasm_bindgen(js_name = "encodeContractStateHex")]
pub fn encode_contract_state_hex(state_bytes: &[u8]) -> Result<String, JsValue> {
    let _state: ContractState<InMemoryDB> = tagged_deserialize(&mut state_bytes.as_ref())
        .map_err(|e| JsValue::from_str(&format!("encode_contract_state_hex parse: {e}")))?;
    Ok(hex::encode(state_bytes))
}

#[wasm_bindgen(js_name = "addressToHex")]
pub fn address_to_hex(address_bytes: &[u8]) -> Result<String, JsValue> {
    let _addr: ContractAddress = tagged_deserialize(&mut address_bytes.as_ref())
        .map_err(|e| JsValue::from_str(&format!("address_to_hex parse: {e}")))?;
    Ok(hex::encode(address_bytes))
}

#[wasm_bindgen(js_name = "contractAddressToHex")]
pub fn contract_address_to_hex(address_bytes: &[u8]) -> Result<String, JsValue> {
    if address_bytes.len() != 32 {
        return Err(JsValue::from_str(&format!(
            "contract_address_to_hex: expected 32 bytes, got {}",
            address_bytes.len()
        )));
    }
    Ok(hex::encode(address_bytes))
}

#[wasm_bindgen(js_name = "decodeContractAddress")]
pub fn decode_contract_address(hex_str: &str) -> Result<Uint8Array, JsValue> {
    let bytes = hex::decode(hex_str)
        .map_err(|e| JsValue::from_str(&format!("decode_contract_address: {e}")))?;
    if bytes.len() != 32 {
        return Err(JsValue::from_str(&format!(
            "decode_contract_address: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    Ok(Uint8Array::from(bytes.as_slice()))
}
