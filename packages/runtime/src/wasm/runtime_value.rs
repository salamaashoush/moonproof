//! wasm-bindgen marshaling for [`moonproof_runtime_ir::RuntimeValue`].
//!
//! Uses `serde-wasm-bindgen` with the same options the napi side
//! mirrors: `Bytes` ↔ `Uint8Array`, `Int` ↔ `BigInt`, `Object` ↔ plain
//! object, `Null` ↔ `null`, `Array` ↔ array, `Bool` ↔ boolean,
//! `String` ↔ string.

use moonproof_runtime_ir::RuntimeValue;
use serde::Serialize;
use wasm_bindgen::prelude::*;

/// Convert a `RuntimeValue` to a `JsValue` matching the napi shape.
pub(crate) fn to_js(v: &RuntimeValue) -> Result<JsValue, JsValue> {
    let serializer = serde_wasm_bindgen::Serializer::new()
        .serialize_missing_as_null(true)
        .serialize_maps_as_objects(true)
        .serialize_large_number_types_as_bigints(true);
    v.serialize(&serializer)
        .map_err(|e| JsValue::from_str(&format!("RuntimeValue → JS: {e}")))
}

/// Convert a `JsValue` into a `RuntimeValue` via the canonical
/// untagged-serde dispatch. `Uint8Array` rides through as the bytes
/// it wraps.
pub(crate) fn from_js(value: JsValue) -> Result<RuntimeValue, JsValue> {
    serde_wasm_bindgen::from_value(value)
        .map_err(|e| JsValue::from_str(&format!("JS → RuntimeValue: {e}")))
}
