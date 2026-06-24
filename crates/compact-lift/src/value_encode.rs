//! Encode a typed [`TypeDescriptor`] into the dynamically-typed
//! [`RuntimeValue`] the IR embeds inside `vm:ref` state-values.
//!
//! The IR's `ref` form carries its element type as a value tree whose
//! shape is exactly the descriptor's own serialization (`{"type-name":
//! "Bytes", "length": 32}` …). The descriptor is the canonical type, so
//! its serde serialization *is* the embedded value — this projects it
//! across that one boundary rather than re-deriving the shape by hand.

use moonproof_runtime_ir::{RuntimeValue, TypeDescriptor};

use crate::error::{LiftError, Result};

/// `TypeDescriptor` → its `RuntimeValue` embedding (the form used inside
/// `vm:ref` `type` fields).
///
/// The runtime emits vm-op type fields in a lean form: a `Uint`'s
/// `alignment-bytes` is dropped when null (the descriptor *table* keeps
/// it). We strip null `alignment-bytes` recursively to match.
pub fn descriptor_to_value(desc: &TypeDescriptor) -> Result<RuntimeValue> {
    let mut json = serde_json::to_value(desc)
        .map_err(|e| LiftError::shape("descriptor→value", e.to_string()))?;
    strip_null_alignment(&mut json);
    numberize_int_literals(&mut json);
    Ok(RuntimeValue::from(json))
}

/// The vm-op `type` form carries integer literals (`maxval` / `depth`) as
/// raw JSON numbers — the fork emits them via `number->json` (identity),
/// and they round-trip through `RuntimeValue::Int`. The descriptor
/// *table* keeps the typed `IntLit`, whose serializer renders values above
/// `i64::MAX` as decimal strings; here we convert those back to numbers so
/// the embedded type matches the fork. Values beyond `i128` (only
/// `Uint<128>`'s `2^128 − 1`) are left as strings — `RuntimeValue::Int`
/// cannot hold them, and they do not appear as ledger keys/payloads.
fn numberize_int_literals(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            for key in ["maxval", "depth"] {
                if let Some(serde_json::Value::String(s)) = map.get(key) {
                    // Every Uint rung that fits `i128` also fits `u64`
                    // (the rungs are `2^8/16/32/64 − 1`); `2^128 − 1` does
                    // not and stays a string.
                    if let Ok(u) = s.parse::<u64>() {
                        map.insert(key.to_owned(), serde_json::Value::Number(u.into()));
                    } else if let Ok(i) = s.parse::<i64>() {
                        map.insert(key.to_owned(), serde_json::Value::Number(i.into()));
                    }
                }
            }
            for val in map.values_mut() {
                numberize_int_literals(val);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(numberize_int_literals),
        _ => {}
    }
}

fn strip_null_alignment(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            if map.get("alignment-bytes") == Some(&serde_json::Value::Null) {
                map.remove("alignment-bytes");
            }
            for val in map.values_mut() {
                strip_null_alignment(val);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(strip_null_alignment),
        _ => {}
    }
}
