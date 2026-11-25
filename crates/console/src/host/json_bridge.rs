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
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;
use serde::{Serialize, Serializer};

pub(crate) fn runtime_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    ferrijs::value::serde_to_js(ctx, &ScriptValue(value))
}

/// The largest integer a JS number holds exactly.
const MAX_SAFE_INTEGER: u128 = (1 << 53) - 1;

/// `value` as JS, shaped by the type it was declared with rather than by
/// its magnitude: a `Uint` whose bound fits a JS number is always a
/// number, a wider one and a `Counter` are always a `bigint`, so code
/// reading a value sees one JS type for it whatever it holds. A circuit
/// returning `[]` answers `undefined`.
pub(crate) fn typed_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
    descriptor: &TypeDescriptor,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    match (descriptor, value) {
        (TypeDescriptor::Uint { maxval, .. }, _) => {
            let fits = maxval.as_u128().is_some_and(|max| max <= MAX_SAFE_INTEGER);
            integer_to_js(ctx, value, !fits)
        }
        (TypeDescriptor::Counter, _) => integer_to_js(ctx, value, true),
        (TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of }, _) => typed_to_js(ctx, value, of),
        (TypeDescriptor::Tuple { types }, RuntimeValue::Null) if types.is_empty() => {
            Ok(rquickjs::Value::new_undefined(ctx.clone()))
        }
        (TypeDescriptor::Tuple { types }, RuntimeValue::Array(items)) if types.len() == items.len() => {
            let out = Array::new(ctx.clone())?;
            for (i, (item, ty)) in items.iter().zip(types).enumerate() {
                out.set(i, typed_to_js(ctx, item, ty)?)?;
            }
            Ok(out.into_value())
        }
        (
            TypeDescriptor::Vector { elt_type, .. }
            | TypeDescriptor::List { of: elt_type }
            | TypeDescriptor::Set { of: elt_type },
            RuntimeValue::Array(items),
        ) => {
            typed_array(ctx, items, elt_type)
        }
        (TypeDescriptor::Struct { elements, .. }, RuntimeValue::Object(fields)) => {
            let out = rquickjs::Object::new(ctx.clone())?;
            for element in elements {
                let field = fields.get(&element.name).unwrap_or(&RuntimeValue::Null);
                out.set(element.name.as_str(), typed_to_js(ctx, field, &element.field_type)?)?;
            }
            Ok(out.into_value())
        }
        (TypeDescriptor::Map { value: of, .. }, RuntimeValue::Object(entries)) => typed_record(ctx, entries, of),
        (
            TypeDescriptor::Tuple { .. }
            | TypeDescriptor::Vector { .. }
            | TypeDescriptor::List { .. }
            | TypeDescriptor::Set { .. }
            | TypeDescriptor::Struct { .. }
            | TypeDescriptor::Map { .. },
            _,
        ) => Err(shape_mismatch(ctx, value, descriptor)),
        _ => runtime_to_js(ctx, value),
    }
}

/// A ledger field's value as JS, shaped by its declared storage: a
/// `Map` is an object keyed by each key's string form, a `Set` or a
/// `List` an array, a Merkle tree its root and height.
pub(crate) fn ledger_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &RuntimeValue,
    storage: &Storage,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    match (storage, value) {
        (Storage::Counter, _) => integer_to_js(ctx, value, true),
        (Storage::Cell { of }, _) => typed_to_js(ctx, value, of),
        (Storage::Map { value: of, .. }, RuntimeValue::Object(entries)) => typed_record(ctx, entries, of),
        (Storage::Set { of } | Storage::List { of }, RuntimeValue::Array(items)) => typed_array(ctx, items, of),
        (Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }, _) => runtime_to_js(ctx, value),
        (Storage::Map { .. } | Storage::Set { .. } | Storage::List { .. }, _) => Err(ferrijs::value::throw_error(
            ctx,
            "TypeError",
            None,
            &format!("a ledger collection decoded to {value}, which is not its declared shape"),
        )),
    }
}

fn typed_array<'js>(ctx: &Ctx<'js>, items: &[RuntimeValue], of: &TypeDescriptor) -> rquickjs::Result<rquickjs::Value<'js>> {
    let out = Array::new(ctx.clone())?;
    for (i, item) in items.iter().enumerate() {
        out.set(i, typed_to_js(ctx, item, of)?)?;
    }
    Ok(out.into_value())
}

/// A map's entries as an object; an entry with no value (a set's
/// encoding) stays `null`.
fn typed_record<'js>(
    ctx: &Ctx<'js>,
    entries: &std::collections::BTreeMap<String, RuntimeValue>,
    of: &TypeDescriptor,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let out = rquickjs::Object::new(ctx.clone())?;
    for (key, entry) in entries {
        let js = match entry {
            RuntimeValue::Null => rquickjs::Value::new_null(ctx.clone()),
            other => typed_to_js(ctx, other, of)?,
        };
        out.set(key.as_str(), js)?;
    }
    Ok(out.into_value())
}

/// An unsigned integer, which the decoder answers as `Int` up to `u64`
/// and as its decimal string past it.
fn integer_to_js<'js>(ctx: &Ctx<'js>, value: &RuntimeValue, bigint: bool) -> rquickjs::Result<rquickjs::Value<'js>> {
    let n: u128 = match value {
        RuntimeValue::Int(i) => u128::try_from(*i).ok(),
        RuntimeValue::String(s) => s.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        ferrijs::value::throw_error(ctx, "TypeError", None, &format!("{value} is not an unsigned integer"))
    })?;
    if !bigint && n <= MAX_SAFE_INTEGER {
        let (high, low) = (u32::try_from(n >> 32).unwrap_or(0), u32::try_from(n & 0xffff_ffff).unwrap_or(0));
        let number = f64::from(high) * 4_294_967_296.0 + f64::from(low);
        return Ok(rquickjs::Value::new_number(ctx.clone(), number));
    }
    match u64::try_from(n) {
        Ok(small) => Ok(rquickjs::BigInt::from_u64(ctx.clone(), small)?.into_value()),
        Err(_) => ferrijs::value::serde_to_js(ctx, &n),
    }
}

fn shape_mismatch(ctx: &Ctx<'_>, value: &RuntimeValue, descriptor: &TypeDescriptor) -> rquickjs::Error {
    ferrijs::value::throw_error(
        ctx,
        "TypeError",
        None,
        &format!("{value} does not have the shape of its declared type {descriptor:?}"),
    )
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

#[cfg(test)]
mod tests {
    use moonproof_runtime_ir::ir::{IntLit, StructField};

    use super::*;
    use crate::engine::Engine;
    use crate::ConsoleArgs;

    fn uint(max: u128) -> TypeDescriptor {
        TypeDescriptor::Uint {
            maxval: IntLit::from_u128(max),
            alignment_bytes: None,
        }
    }

    /// `typeof` and `String()` of `value` converted as `descriptor`.
    fn shape(value: RuntimeValue, descriptor: TypeDescriptor) -> String {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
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
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let kind: String = engine.with_ctx(move |ctx| {
            let js = typed_to_js(ctx, &value, &point).unwrap();
            let read: rquickjs::Function = ctx.eval("(v) => typeof v.x").unwrap();
            read.call((js,)).unwrap()
        });
        assert_eq!(kind, "bigint");
    }

    #[test]
    fn a_value_not_of_its_declared_shape_is_refused() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let refused = engine.with_ctx(|ctx| {
            typed_to_js(ctx, &RuntimeValue::Bool(true), &TypeDescriptor::Tuple { types: vec![uint(1)] }).is_err()
        });
        assert!(refused);
    }
}
