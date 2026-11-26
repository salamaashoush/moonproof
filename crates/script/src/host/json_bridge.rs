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
//! Into JS, every value goes through [`Presented`], the one policy each
//! binding shares for how a value shows; this turns it into QuickJS
//! values.
//!
//! Out of JS stays a walk of the value. `RuntimeValue`'s `Deserialize`
//! asks for whatever the value is, and asked that way ferrijs-serde
//! answers a `bigint` with its decimal string and a `Uint8Array` with an
//! object keyed by index; only a typed target reads them as an integer
//! or as bytes, which is what the walk asks for.

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, Array, CatchResultExt as _, Ctx, TypedArray};
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::present::{self, Presented};
use moonproof_runtime_ir::RuntimeValue;

pub(crate) fn runtime_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    presented_to_js(ctx, &present::plain(value))
}

/// `value` as JS, shaped by the type it was declared with; see
/// [`present::typed`].
pub(crate) fn typed_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
    descriptor: &TypeDescriptor,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let shown = present::typed(value, descriptor).map_err(|e| type_error(ctx, &e))?;
    presented_to_js(ctx, &shown)
}

/// A ledger field's value as JS, shaped by its declared storage; see
/// [`present::stored`].
pub(crate) fn ledger_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
    storage: &Storage,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let shown = present::stored(value, storage).map_err(|e| type_error(ctx, &e))?;
    presented_to_js(ctx, &shown)
}

fn type_error(ctx: &Ctx<'_>, error: &present::ShapeError) -> rquickjs::Error {
    type_error_text(ctx, &error.to_string())
}

fn type_error_text(ctx: &Ctx<'_>, message: &str) -> rquickjs::Error {
    ferrijs::value::throw_error(ctx, "TypeError", None, message)
}

/// A presented value as the JS value it describes.
pub(crate) fn presented_to_js<'js>(ctx: &Ctx<'js>, shown: &Presented) -> rquickjs::Result<rquickjs::Value<'js>> {
    Ok(match shown {
        Presented::Undefined => rquickjs::Value::new_undefined(ctx.clone()),
        Presented::Null => rquickjs::Value::new_null(ctx.clone()),
        Presented::Bool(b) => rquickjs::Value::new_bool(ctx.clone(), *b),
        Presented::Number(n) => rquickjs::Value::new_number(ctx.clone(), *n),
        Presented::BigInt { negative, magnitude } => {
            let small = i64::try_from(*magnitude).ok().map(|m| if *negative { -m } else { m });
            match small {
                Some(n) => rquickjs::BigInt::from_i64(ctx.clone(), n)?.into_value(),
                None if *negative => match 0i128.checked_sub_unsigned(*magnitude) {
                    Some(n) => ferrijs::value::serde_to_js(ctx, &n)?,
                    None => return Err(type_error_text(ctx, &format!("-{magnitude} is past a 128-bit integer"))),
                },
                None => ferrijs::value::serde_to_js(ctx, magnitude)?,
            }
        },
        Presented::Bytes(bytes) => TypedArray::<u8>::new(ctx.clone(), bytes.as_slice())?.into_value(),
        Presented::String(s) => rquickjs::String::from_str(ctx.clone(), s)?.into_value(),
        Presented::Array(items) => {
            let out = Array::new(ctx.clone())?;
            for (i, item) in items.iter().enumerate() {
                out.set(i, presented_to_js(ctx, item)?)?;
            }
            out.into_value()
        },
        Presented::Object(fields) => {
            let out = rquickjs::Object::new(ctx.clone())?;
            for (key, item) in fields {
                out.set(key.as_str(), presented_to_js(ctx, item)?)?;
            }
            out.into_value()
        },
    })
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

#[cfg(test)]
mod tests {
    use moonproof_runtime_ir::ir::{IntLit, StructField};

    use super::*;
    use crate::engine::Engine;
    use crate::ScriptOptions;

    fn uint(max: u128) -> TypeDescriptor {
        TypeDescriptor::Uint {
            maxval: IntLit::from_u128(max),
            alignment_bytes: None,
        }
    }

    /// `typeof` and `String()` of `value` converted as `descriptor`.
    fn shape(value: RuntimeValue, descriptor: TypeDescriptor) -> String {
        let engine = Engine::new(ScriptOptions::default()).unwrap();
        engine.with_ctx(move |ctx| {
            let js = typed_to_js(ctx, &value, &descriptor).unwrap();
            let describe: rquickjs::Function = ctx
                .eval("(v) => Array.isArray(v) ? v.map(x => typeof x + ':' + String(x)).join(',') : typeof v + ':' + String(v)")
                .unwrap();
            describe.call((js,)).unwrap()
        })
    }

    #[test]
    fn a_uint_is_a_number_or_a_bigint_by_its_bound_not_its_value() {
        assert_eq!(shape(RuntimeValue::Int(7), uint(255)), "number:7");
        assert_eq!(shape(RuntimeValue::Int(7), uint(u128::from(u64::MAX))), "bigint:7");
        assert_eq!(shape(RuntimeValue::Int(7), uint((1 << 53) - 1)), "number:7");
        assert_eq!(shape(RuntimeValue::Int(7), uint(1 << 53)), "bigint:7");
    }

    #[test]
    fn a_counter_is_a_bigint() {
        assert_eq!(shape(RuntimeValue::Int(0), TypeDescriptor::Counter), "bigint:0");
    }

    #[test]
    fn a_uint_past_u64_arrives_as_its_decimal_and_leaves_as_a_bigint() {
        let big = u128::from(u64::MAX) + 1;
        assert_eq!(
            shape(RuntimeValue::String(big.to_string()), uint(u128::MAX)),
            format!("bigint:{big}")
        );
    }

    #[test]
    fn a_circuit_returning_nothing_answers_undefined() {
        assert_eq!(
            shape(RuntimeValue::Null, TypeDescriptor::Tuple { types: Vec::new() }),
            "undefined:undefined"
        );
    }

    #[test]
    fn struct_and_tuple_members_are_shaped_by_their_own_types() {
        let tuple = TypeDescriptor::Tuple {
            types: vec![uint(255), TypeDescriptor::Counter],
        };
        assert_eq!(
            shape(RuntimeValue::Array(vec![RuntimeValue::Int(1), RuntimeValue::Int(2)]), tuple),
            "number:1,bigint:2"
        );
        let point = TypeDescriptor::Struct {
            name: "Point".to_owned(),
            elements: vec![StructField {
                name: "x".to_owned(),
                field_type: TypeDescriptor::Counter,
            }],
        };
        let value = RuntimeValue::Object([("x".to_owned(), RuntimeValue::Int(3))].into_iter().collect());
        let engine = Engine::new(ScriptOptions::default()).unwrap();
        let kind: String = engine.with_ctx(move |ctx| {
            let js = typed_to_js(ctx, &value, &point).unwrap();
            let read: rquickjs::Function = ctx.eval("(v) => typeof v.x").unwrap();
            read.call((js,)).unwrap()
        });
        assert_eq!(kind, "bigint");
    }

    #[test]
    fn a_value_not_of_its_declared_shape_is_refused() {
        let engine = Engine::new(ScriptOptions::default()).unwrap();
        let refused = engine.with_ctx(|ctx| {
            typed_to_js(ctx, &RuntimeValue::Bool(true), &TypeDescriptor::Tuple { types: vec![uint(1)] }).is_err()
        });
        assert!(refused);
    }
}
