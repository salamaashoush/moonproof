//! `serde_json::Value` → typed Rust value helpers, used by the source
//! emitted by `moonproof-codegen` (`Lang::Rust`).
//!
//! The on-chain runtime's `runtime::ledger` module projects each
//! ledger field into JSON against its IR descriptor — byte buffers
//! become hex strings, enums become variant-name strings, structs
//! become objects. Typed Rust callers want `[u8; N]` / `String` / a
//! domain enum / a serde-derived struct. These helpers bridge the
//! two; codegen-rust generates per-descriptor calls into them.
//!
//! Each helper returns [`DecodeError`] on shape mismatch — the
//! caller (typically a generated decoder) wraps it with the field
//! name so the user sees a clean error chain.

use std::str::FromStr;

use serde_json::Value;

/// Failure to project a runtime JSON value into a typed Rust binding.
/// Carries a single human-readable message; the caller wraps with
/// the field / circuit name for context.
#[derive(Debug, thiserror::Error)]
#[error("compact-json decode: {0}")]
pub struct DecodeError(pub String);

impl DecodeError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

pub type DecodeResult<T> = std::result::Result<T, DecodeError>;

#[inline]
pub fn as_bool(v: &Value) -> DecodeResult<bool> {
    v.as_bool()
        .ok_or_else(|| DecodeError::new(format!("expected bool, got {}", type_label(v))))
}

#[inline]
pub fn as_u64(v: &Value) -> DecodeResult<u64> {
    if let Some(n) = v.as_u64() {
        return Ok(n);
    }
    if let Some(s) = v.as_str() {
        return s
            .parse::<u64>()
            .map_err(|e| DecodeError::new(format!("expected u64-bounded number, got `{s}`: {e}")));
    }
    Err(DecodeError::new(format!(
        "expected u64-bounded number, got {}",
        type_label(v),
    )))
}

#[inline]
pub fn as_u128(v: &Value) -> DecodeResult<u128> {
    if let Some(n) = v.as_u64() {
        return Ok(u128::from(n));
    }
    if let Some(s) = v.as_str() {
        return s.parse::<u128>().map_err(|e| {
            DecodeError::new(format!("expected u128-bounded number, got `{s}`: {e}"))
        });
    }
    Err(DecodeError::new(format!(
        "expected u128-bounded number, got {}",
        type_label(v),
    )))
}

/// Decode a `Uint<…>`-typed JSON value into the picked Rust integer
/// type. The runtime always emits these as JSON numbers (≤ u64) or
/// strings (> u64); both shapes round-trip here.
#[inline]
pub fn as_uint<T>(v: &Value) -> DecodeResult<T>
where
    T: TryFrom<u128>,
    <T as TryFrom<u128>>::Error: std::fmt::Display,
{
    let n = as_u128(v)?;
    T::try_from(n).map_err(|e| DecodeError::new(format!("uint {n} doesn't fit target type: {e}")))
}

#[inline]
pub fn as_string(v: &Value) -> DecodeResult<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        other => Err(DecodeError::new(format!(
            "expected string, got {}",
            type_label(other),
        ))),
    }
}

/// Decode a runtime hex-string into a fixed-size byte array. Length
/// mismatch is a hard error — callers padding / truncating must do
/// it explicitly upstream.
#[inline]
pub fn as_hex_array<const N: usize>(v: &Value) -> DecodeResult<[u8; N]> {
    let bytes = as_hex_vec(v)?;
    bytes.as_slice().try_into().map_err(|_| {
        DecodeError::new(format!(
            "hex string decoded to {} bytes, expected {N}",
            bytes.len(),
        ))
    })
}

#[inline]
pub fn as_hex_vec(v: &Value) -> DecodeResult<Vec<u8>> {
    let s = as_string(v)?;
    hex::decode(&s).map_err(|e| DecodeError::new(format!("hex decode `{s}`: {e}")))
}

/// Decode a fixed-length JSON array into `[T; N]` using a
/// per-element decoder. Codegen emits this for `Vector<N, T>`.
#[inline]
pub fn as_array_n<T, const N: usize, F>(v: &Value, mut decoder: F) -> DecodeResult<[T; N]>
where
    F: FnMut(&Value) -> DecodeResult<T>,
{
    let arr = match v {
        Value::Array(a) => a,
        other => {
            return Err(DecodeError::new(format!(
                "expected array of length {N}, got {}",
                type_label(other),
            )));
        }
    };
    if arr.len() != N {
        return Err(DecodeError::new(format!(
            "expected array of length {N}, got length {}",
            arr.len(),
        )));
    }
    let mut out: Vec<T> = Vec::with_capacity(N);
    for item in arr {
        out.push(decoder(item)?);
    }
    out.try_into()
        .map_err(|_| DecodeError::new("internal: vec-to-array length invariant broken".to_owned()))
}

/// Decode a JSON array into `Vec<T>`. Used by `List<T>` and `Set<T>`
/// readers (both surface as JSON arrays via `runtime::ledger`).
#[inline]
pub fn as_vec<T, F>(v: &Value, mut decoder: F) -> DecodeResult<Vec<T>>
where
    F: FnMut(&Value) -> DecodeResult<T>,
{
    let arr = match v {
        Value::Array(a) => a,
        other => {
            return Err(DecodeError::new(format!(
                "expected array, got {}",
                type_label(other),
            )));
        }
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(decoder(item)?);
    }
    Ok(out)
}

/// Borrow the inner object of a `Value::Object`. Used by struct
/// decoders that then pull each field via [`object_field`].
#[inline]
pub fn as_object(v: &Value) -> DecodeResult<&serde_json::Map<String, Value>> {
    match v {
        Value::Object(o) => Ok(o),
        other => Err(DecodeError::new(format!(
            "expected object, got {}",
            type_label(other),
        ))),
    }
}

/// Look up `name` on `obj`. Generated struct decoders chain this for
/// every field; missing-field errors point at the field name so the
/// caller sees which descriptor slot was off.
#[inline]
pub fn object_field<'a>(
    obj: &'a serde_json::Map<String, Value>,
    name: &str,
) -> DecodeResult<&'a Value> {
    obj.get(name)
        .ok_or_else(|| DecodeError::new(format!("missing object field `{name}`")))
}

/// Decode a JSON enum variant — the runtime emits enums as the
/// variant name string. `T::from_str` lookup mirrors serde's default
/// untagged-string format for unit variants.
#[inline]
pub fn as_enum<T>(v: &Value) -> DecodeResult<T>
where
    T: FromStr,
    <T as FromStr>::Err: std::fmt::Display,
{
    let s = as_string(v)?;
    T::from_str(&s).map_err(|e| DecodeError::new(format!("enum variant `{s}` not recognised: {e}")))
}

/// Decode a JSON enum variant where the variant set is known
/// upfront. Generated code uses this when the emitted enum doesn't
/// have a free-form `FromStr` impl.
#[inline]
pub fn enum_variant<T, F>(v: &Value, lookup: F) -> DecodeResult<T>
where
    F: FnOnce(&str) -> Option<T>,
{
    let s = as_string(v)?;
    lookup(&s).ok_or_else(|| DecodeError::new(format!("enum variant `{s}` not recognised")))
}

/// Decode the runtime's `Map<K, V>` projection (a JSON object keyed
/// by the stringified key) into a `BTreeMap<K, V>`. The key decoder
/// receives the stringified key; for `Bytes<N>` keys that's hex, for
/// `Uint<…>` keys it's the decimal number.
pub fn decode_map<K, V, FK, FV>(
    v: &Value,
    mut key_from_str: FK,
    mut value_decoder: FV,
) -> DecodeResult<std::collections::BTreeMap<K, V>>
where
    K: Ord,
    FK: FnMut(&str) -> DecodeResult<K>,
    FV: FnMut(&Value) -> DecodeResult<V>,
{
    let obj = as_object(v)?;
    let mut out = std::collections::BTreeMap::new();
    for (k, v) in obj.iter() {
        let key = key_from_str(k)?;
        let value = value_decoder(v)?;
        out.insert(key, value);
    }
    Ok(out)
}

/// Decode a single tuple element by index. Tuples are JSON arrays;
/// generated code calls this once per element with the right
/// per-element decoder.
#[inline]
pub fn tuple_elem<'a>(v: &'a Value, index: usize, arity: usize) -> DecodeResult<&'a Value> {
    let arr = match v {
        Value::Array(a) => a,
        other => {
            return Err(DecodeError::new(format!(
                "expected tuple (array of {arity}), got {}",
                type_label(other),
            )));
        }
    };
    if arr.len() != arity {
        return Err(DecodeError::new(format!(
            "expected tuple of arity {arity}, got length {}",
            arr.len(),
        )));
    }
    Ok(&arr[index])
}

fn type_label(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bool_round_trip() {
        assert!(as_bool(&json!(true)).unwrap());
        assert!(!as_bool(&json!(false)).unwrap());
        assert!(as_bool(&json!("nope")).is_err());
    }

    #[test]
    fn uint_accepts_number_or_string() {
        assert_eq!(as_uint::<u64>(&json!(42u64)).unwrap(), 42);
        assert_eq!(
            as_uint::<u128>(&json!(u128::MAX.to_string())).unwrap(),
            u128::MAX
        );
        assert!(as_uint::<u8>(&json!(300u64)).is_err());
    }

    #[test]
    fn hex_array_decodes_with_length_check() {
        let v = json!("aabbccdd");
        let arr: [u8; 4] = as_hex_array(&v).unwrap();
        assert_eq!(arr, [0xaa, 0xbb, 0xcc, 0xdd]);
        let v_short = json!("aabb");
        let err = as_hex_array::<4>(&v_short).unwrap_err();
        assert!(format!("{err}").contains("expected 4"));
    }

    #[test]
    fn vec_decode_errors_propagate() {
        let v = json!([1, 2, "oops"]);
        let err = as_vec::<u64, _>(&v, as_u64).unwrap_err();
        assert!(format!("{err}").contains("u64"));
    }

    #[test]
    fn array_n_length_mismatch_errors() {
        let v = json!([1, 2]);
        let err = as_array_n::<u64, 3, _>(&v, as_u64).unwrap_err();
        assert!(format!("{err}").contains("length 2"));
    }

    #[test]
    fn enum_lookup_round_trip() {
        let v = json!("OCCUPIED");
        let got: u8 = enum_variant(&v, |s| match s {
            "VACANT" => Some(0),
            "OCCUPIED" => Some(1),
            _ => None,
        })
        .unwrap();
        assert_eq!(got, 1);
        let bad = enum_variant::<u8, _>(&json!("MISSING"), |_| None).unwrap_err();
        assert!(format!("{bad}").contains("MISSING"));
    }

    #[test]
    fn map_decode_with_hex_keys() {
        let v = json!({
            "aabb": "01",
            "ccdd": "02",
        });
        let map: std::collections::BTreeMap<[u8; 2], [u8; 1]> = decode_map(
            &v,
            |k| as_hex_array::<2>(&Value::String(k.to_owned())),
            |v| as_hex_array::<1>(v),
        )
        .unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.get(&[0xaa, 0xbb]).copied(), Some([0x01]));
    }
}
