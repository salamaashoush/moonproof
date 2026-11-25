//! [`RuntimeValue`] ↔ [`rquickjs::Value`] round-trip helpers.
//!
//! Used by every host fn that needs to surface dynamically-typed
//! Rust data into JS (or vice-versa). RuntimeValue is the canonical
//! dynamic-value enum (no JSON intermediate).
//!
//! Mapping per variant:
//!
//! | RuntimeValue | JS                           |
//! |--------------|------------------------------|
//! | `Null`       | `null`                       |
//! | `Bool(b)`    | `boolean`                    |
//! | `Int(i)`     | `Number` if it fits, else `bigint` |
//! | `Bytes(b)`   | `Uint8Array`                 |
//! | `String(s)`  | `string`                     |
//! | `Array(a)`   | `Array<…>`                   |
//! | `Object(o)`  | plain object                 |
//!
//! The legacy module name (`json_bridge`) is preserved to avoid
//! churn on the host-fn import sites; the bridge itself no longer
//! uses serde_json.
//!
//! Into JS, ferrijs-serde builds every value. `RuntimeValue`'s own
//! `Serialize` is not handed to it as is: that writes `Bytes` as hex to
//! a human-readable serializer, which ferrijs-serde's reports itself to
//! be, so [`ScriptValue`] restates the mapping with `Bytes` always as
//! bytes.
//!
//! Out of JS stays a walk of the value. `RuntimeValue`'s `Deserialize`
//! asks for whatever the value is, and asked that way ferrijs-serde
//! answers a `bigint` with its decimal string and a `Uint8Array` with an
//! object keyed by index; only a typed target reads them as an integer
//! or as bytes, which is what the walk asks for.

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, Array, CatchResultExt as _, Ctx, TypedArray};
use moonproof_runtime_ir::RuntimeValue;
use serde::{Serialize, Serializer};

pub(crate) fn runtime_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    ferrijs::value::serde_to_js(ctx, &ScriptValue(value))
}

struct ScriptValue<'a>(&'a RuntimeValue);

impl Serialize for ScriptValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            RuntimeValue::Null => serializer.serialize_unit(),
            RuntimeValue::Bool(b) => serializer.serialize_bool(*b),
            RuntimeValue::Int(i) => serializer.serialize_i128(*i),
            RuntimeValue::Bytes(b) => serializer.serialize_bytes(b),
            RuntimeValue::String(s) => serializer.serialize_str(s),
            RuntimeValue::Array(items) => serializer.collect_seq(items.iter().map(ScriptValue)),
            RuntimeValue::Object(map) => {
                serializer.collect_map(map.iter().map(|(k, v)| (k, ScriptValue(v))))
            }
        }
    }
}

/// Inverse of [`runtime_to_js`]. Walks the JS value structurally —
/// `bigint` → `Int`, `Uint8Array` → `Bytes`, plain object → `Object`,
/// arrays → `Array`. Functions / Symbols are rejected (no
/// `RuntimeValue` projection exists for them).
pub(crate) fn js_to_runtime<'js>(
    ctx: &Ctx<'js>,
    value: rquickjs::Value<'js>,
) -> Result<RuntimeValue> {
    if value.is_undefined() || value.is_null() {
        return Ok(RuntimeValue::Null);
    }
    if let Some(b) = value.as_bool() {
        return Ok(RuntimeValue::Bool(b));
    }
    if value.is_big_int() {
        let n = ferrijs::value::serde_from_js::<i128>(ctx, value)
            .catch(ctx)
            .map_err(|e| anyhow!("BigInt decode: {e}"))?;
        return Ok(RuntimeValue::Int(n));
    }
    if let Some(n) = value.as_number() {
        if n.fract() == 0.0 && n.is_finite() && n.abs() < (1u64 << 53) as f64 {
            return Ok(RuntimeValue::Int(n as i128));
        }
        // Fractional / non-finite numbers don't map to RuntimeValue;
        // encode as String so the host can surface them. The IR
        // never emits floats so this only fires for unusual host
        // input.
        return Ok(RuntimeValue::String(format!("{n}")));
    }
    if let Some(s) = value.as_string() {
        let s = s.to_string().context("read JS string")?;
        return Ok(RuntimeValue::String(s));
    }
    // Try Uint8Array first (specialised typed array view).
    if TypedArray::<u8>::from_value(value.clone()).is_ok() {
        let bytes = ferrijs::value::buffer_source_bytes(ctx, &value)
            .map_err(|e| anyhow!("reading Uint8Array: {e}"))?;
        return Ok(RuntimeValue::Bytes(bytes));
    }
    if let Some(obj) = value.as_object() {
        // Distinguish array-shaped objects from plain objects via the
        // `length` numeric property (rquickjs doesn't expose
        // `napi_is_array` directly; this matches `JSON.stringify`'s
        // own array detection).
        if let Ok(arr) = Array::from_value(obj.clone().into_value()) {
            let mut out = Vec::with_capacity(arr.len());
            for i in 0..arr.len() {
                let v: rquickjs::Value = arr.get(i)?;
                out.push(js_to_runtime(ctx, v)?);
            }
            return Ok(RuntimeValue::Array(out));
        }
        let mut out = std::collections::BTreeMap::new();
        for prop in obj.props::<String, rquickjs::Value>() {
            let (k, v) = prop?;
            out.insert(k, js_to_runtime(ctx, v)?);
        }
        return Ok(RuntimeValue::Object(out));
    }
    Err(anyhow!(
        "JS value of type {:?} has no RuntimeValue projection",
        value.type_of()
    ))
}
