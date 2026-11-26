//! wasm counterpart of `crate::napi::compact_types`. The named shapes
//! descriptor walking returns (`JubjubPoint`, `MerkleTreeDigest`, …)
//! cross as plain JS objects inside `RuntimeValue`, serialized by
//! `serde-wasm-bindgen` (large numbers → `BigInt`, byte arrays →
//! `Uint8Array`), so they need no Rust record here.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = "compactTypesPing")]
pub fn compact_types_ping() -> JsValue {
    JsValue::from_str("ok")
}
