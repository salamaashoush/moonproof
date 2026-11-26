//! wasm bindings for [`moonproof_runtime::zswap_local`] —
//! `CompactZswapLocalState` + `CompactZswapOutput`.
//!
//! Coin-info / qualified-coin-info / recipient cross as
//! tagged-serialize bytes (matching the napi shape).

use js_sys::Uint8Array;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::types::CoinPublicKey as RtCoinPublicKey;
use moonproof_runtime::zswap_local as rt_zswap;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Serialize, Deserialize)]
pub struct CompactZswapOutputData {
    #[serde(with = "serde_bytes")]
    pub coin_info_bytes: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub recipient_bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct CompactZswapLocalStateData {
    #[serde(with = "serde_bytes")]
    pub coin_public_key_bytes: Vec<u8>,
    pub current_index: u64,
    pub inputs_bytes: Vec<serde_bytes::ByteBuf>,
    pub outputs: Vec<CompactZswapOutputData>,
}

#[wasm_bindgen(js_name = "emptyCompactZswapLocalState")]
pub fn empty_compact_zswap_local_state(coin_public_key_bytes: &[u8]) -> Result<JsValue, JsValue> {
    if coin_public_key_bytes.len() != 32 {
        return Err(JsValue::from_str(&format!(
            "coin_public_key_bytes: expected 32 bytes, got {}",
            coin_public_key_bytes.len()
        )));
    }
    let mut cpk = [0u8; 32];
    cpk.copy_from_slice(coin_public_key_bytes);
    let rs = rt_zswap::CompactZswapLocalState::empty(RtCoinPublicKey(cpk));
    let data = from_rust(&rs)?;
    let s = serde_wasm_bindgen::Serializer::new()
        .serialize_maps_as_objects(true)
        .serialize_large_number_types_as_bigints(true);
    data.serialize(&s)
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

fn from_rust(s: &rt_zswap::CompactZswapLocalState) -> Result<CompactZswapLocalStateData, JsValue> {
    let mut inputs_bytes = Vec::with_capacity(s.inputs.len());
    for input in &s.inputs {
        let mut out = Vec::new();
        tagged_serialize(input, &mut out)
            .map_err(|e| JsValue::from_str(&format!("QualifiedCoinInfo serialize: {e}")))?;
        inputs_bytes.push(serde_bytes::ByteBuf::from(out));
    }
    let mut outputs = Vec::with_capacity(s.outputs.len());
    for o in &s.outputs {
        let mut coin_out = Vec::new();
        tagged_serialize(&o.coin_info, &mut coin_out)
            .map_err(|e| JsValue::from_str(&format!("CoinInfo serialize: {e}")))?;
        let mut rec_out = Vec::new();
        tagged_serialize(&o.recipient, &mut rec_out)
            .map_err(|e| JsValue::from_str(&format!("Recipient serialize: {e}")))?;
        outputs.push(CompactZswapOutputData {
            coin_info_bytes: coin_out,
            recipient_bytes: rec_out,
        });
    }
    Ok(CompactZswapLocalStateData {
        coin_public_key_bytes: s.coin_public_key.0.to_vec(),
        current_index: s.current_index,
        inputs_bytes,
        outputs,
    })
}

// Avoid unused-warning when only the empty-constructor exits
#[allow(dead_code)]
fn _ser_uint8(v: &[u8]) -> Uint8Array {
    Uint8Array::from(v)
}

#[allow(dead_code)]
fn _de_bytes(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    tagged_deserialize::<Vec<u8>>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| JsValue::from_str(&format!("bytes: {e}")))
}
