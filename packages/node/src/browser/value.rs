//! Values between the browser's JavaScript and the core: a
//! [`Presented`] value as the JS value it describes, and a script's
//! argument as the [`IrValue`] a circuit takes.

use js_sys::{Array, BigInt, Object, Reflect, Uint8Array};
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_runtime_ir::present::Presented;
use wasm_bindgen::{JsCast, JsValue};

/// An `Error` with `message`.
pub(crate) fn error(message: impl std::fmt::Display) -> JsValue {
    js_sys::Error::new(&message.to_string()).into()
}

/// `value` as JavaScript.
pub(crate) fn to_js(value: &Presented) -> JsValue {
    match value {
        Presented::Undefined => JsValue::UNDEFINED,
        Presented::Null => JsValue::NULL,
        Presented::Bool(b) => JsValue::from_bool(*b),
        Presented::Number(n) => JsValue::from_f64(*n),
        Presented::BigInt {
            negative,
            magnitude,
        } => {
            let big = BigInt::from(*magnitude);
            if *negative {
                (-&big).into()
            } else {
                big.into()
            }
        }
        Presented::Bytes(bytes) => Uint8Array::from(bytes.as_slice()).into(),
        Presented::String(s) => JsValue::from_str(s),
        Presented::Array(items) => items.iter().map(to_js).collect::<Array>().into(),
        Presented::Object(fields) => {
            let object = Object::new();
            for (key, field) in fields {
                // Setting a property on a fresh plain object cannot fail.
                let _ = Reflect::set(&object, &JsValue::from_str(key), &to_js(field));
            }
            object.into()
        }
    }
}

/// A script's value for a circuit. Compact has no fractions, so a number
/// must be a whole one within `Number.MAX_SAFE_INTEGER`; pass a bigint
/// past it.
pub(crate) fn from_js(value: &JsValue) -> Result<IrValue, JsValue> {
    if value.is_null() || value.is_undefined() {
        return Ok(IrValue::Null);
    }
    if let Some(b) = value.as_bool() {
        return Ok(IrValue::Bool(b));
    }
    if let Some(n) = value.as_f64() {
        return whole(n).map(IrValue::Int);
    }
    if value.is_bigint() {
        return i128::try_from(value.clone())
            .map(IrValue::Int)
            .map_err(|_| error("a bigint argument is past 128 bits"));
    }
    if let Some(s) = value.as_string() {
        return Ok(IrValue::String(s));
    }
    if let Some(bytes) = value.dyn_ref::<Uint8Array>() {
        return Ok(IrValue::Bytes(bytes.to_vec()));
    }
    if Array::is_array(value) {
        return Array::from(value)
            .iter()
            .map(|item| from_js(&item))
            .collect::<Result<Vec<_>, _>>()
            .map(IrValue::Array);
    }
    if value.is_function() || value.is_symbol() {
        return Err(error("a function or a symbol is not a circuit value"));
    }
    let object: &Object = value.unchecked_ref();
    let mut fields = std::collections::BTreeMap::new();
    for key in Object::keys(object).iter() {
        let field = Reflect::get(object, &key)?;
        if field.is_undefined() {
            continue;
        }
        let key = key
            .as_string()
            .ok_or_else(|| error("an object key is a string"))?;
        fields.insert(key, from_js(&field)?);
    }
    Ok(IrValue::Object(fields))
}

/// `n` as a whole number, when it is one JavaScript holds exactly.
fn whole(n: f64) -> Result<i128, JsValue> {
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    if n.fract() != 0.0 || !(-MAX_SAFE..=MAX_SAFE).contains(&n) {
        return Err(error(format!(
            "{n} is not a whole number JavaScript holds exactly; pass a bigint"
        )));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole and within ±(2^53 - 1), checked above, so exact"
    )]
    Ok(n as i128)
}
