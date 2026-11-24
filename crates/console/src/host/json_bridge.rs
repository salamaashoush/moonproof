//! [`RuntimeValue`] ↔ [`rquickjs::Value`] round-trip helpers.
//!
//! Used by every host fn that needs to surface dynamically-typed
//! Rust data into JS (or vice-versa). RuntimeValue is the canonical
//! dynamic-value enum (no JSON intermediate); the conversion walks
//! the tree directly to/from QuickJS values.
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
//! uses serde_json. ferrijs-serde cannot carry this mapping: it has no
//! byte-string form (`Bytes` must land as a `Uint8Array`) and lowers
//! 64-bit integers to `f64`, where `Int` needs `bigint` past 2^53.

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, Array, Ctx, Function, Object, TypedArray};
use moonproof_runtime_ir::RuntimeValue;

const SAFE_INT_LIMIT: i128 = 1i128 << 53;

pub(crate) fn runtime_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    match value {
        RuntimeValue::Null => Ok(rquickjs::Value::new_null(ctx.clone())),
        RuntimeValue::Bool(b) => Ok(rquickjs::Value::new_bool(ctx.clone(), *b)),
        RuntimeValue::Int(i) => {
            // Within the f64-safe-integer range: emit a JS Number so
            // JS-side `x + 1` keeps working without coercion. Outside
            // that range: route through `BigInt(decimalString)` to
            // preserve every bit.
            if (-SAFE_INT_LIMIT..SAFE_INT_LIMIT).contains(i) {
                Ok(rquickjs::Value::new_int(ctx.clone(), *i as i32))
            } else {
                let big: Function = ctx.globals().get("BigInt")?;
                let result: rquickjs::BigInt = big.call((i.to_string(),))?;
                Ok(result.into_value())
            }
        }
        RuntimeValue::Bytes(b) => {
            let arr = TypedArray::<u8>::new(ctx.clone(), b.as_slice())?;
            Ok(arr.into_value())
        }
        RuntimeValue::String(s) => {
            let js = rquickjs::String::from_str(ctx.clone(), s)?;
            Ok(js.into_value())
        }
        RuntimeValue::Array(arr) => {
            let js_arr = Array::new(ctx.clone())?;
            for (i, item) in arr.iter().enumerate() {
                js_arr.set(i, runtime_to_js(ctx, item)?)?;
            }
            Ok(js_arr.into_value())
        }
        RuntimeValue::Object(map) => {
            let obj = Object::new(ctx.clone())?;
            for (k, v) in map {
                obj.set(k.as_str(), runtime_to_js(ctx, v)?)?;
            }
            Ok(obj.into_value())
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
    if let Some(big) = value.as_big_int() {
        let n = big
            .clone()
            .to_i64()
            .map_err(|e| anyhow!("BigInt decode (out of i64 range): {e}"))?;
        return Ok(RuntimeValue::Int(i128::from(n)));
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
