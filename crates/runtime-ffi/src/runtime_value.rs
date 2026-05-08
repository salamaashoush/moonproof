//! UniFFI bridge for [`moonproof_runtime_ir::RuntimeValue`].
//!
//! Mirrors the napi-side `RuntimeValue` (`packages/runtime/src/napi/
//! runtime_value.rs`) but as a UniFFI typed sum — host bindings get a
//! Python `Union` / Kotlin sealed class / Swift enum / etc. rather than
//! the napi side's "ride as native JS values" trick (which has no
//! UniFFI equivalent because every Rust type maps to a host class).
//!
//! Mapping per variant:
//!
//! | RuntimeValue (Rust)  | FfiRuntimeValue (UniFFI)              |
//! |----------------------|---------------------------------------|
//! | `Null`               | `.Null`                               |
//! | `Bool(b)`            | `.Bool { value }`                     |
//! | `Int(i)`             | `.Int { value }` (decimal `String`)   |
//! | `Bytes(b)`           | `.Bytes { value }` (`Vec<u8>`)        |
//! | `String(s)`          | `.Str { value }`                      |
//! | `Array(a)`           | `.Array { items }` (recursive)        |
//! | `Object(o)`          | `.Object { entries }` (recursive map) |
//!
//! `i128` rides as a decimal `String` because UniFFI bindings (Swift /
//! Kotlin / Python) lack a native 128-bit integer; this preserves
//! every bit. `ffi_to_runtime_value` rejects malformed strings loudly.

use std::collections::BTreeMap;

use moonproof_runtime_ir::RuntimeValue;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FfiRuntimeValue {
    Null,
    Bool { value: bool },
    /// `i128` carried as decimal string — no native 128-bit type
    /// across UniFFI bindings.
    Int { value: String },
    Bytes { value: Vec<u8> },
    Str { value: String },
    Array { items: Vec<FfiRuntimeValue> },
    Object { entries: Vec<FfiRuntimeValueEntry> },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FfiRuntimeValueEntry {
    pub key: String,
    pub value: FfiRuntimeValue,
}

impl From<RuntimeValue> for FfiRuntimeValue {
    fn from(v: RuntimeValue) -> Self {
        match v {
            RuntimeValue::Null => FfiRuntimeValue::Null,
            RuntimeValue::Bool(b) => FfiRuntimeValue::Bool { value: b },
            RuntimeValue::Int(i) => FfiRuntimeValue::Int {
                value: i.to_string(),
            },
            RuntimeValue::Bytes(b) => FfiRuntimeValue::Bytes { value: b },
            RuntimeValue::String(s) => FfiRuntimeValue::Str { value: s },
            RuntimeValue::Array(a) => FfiRuntimeValue::Array {
                items: a.into_iter().map(Into::into).collect(),
            },
            RuntimeValue::Object(o) => FfiRuntimeValue::Object {
                entries: o
                    .into_iter()
                    .map(|(k, v)| FfiRuntimeValueEntry {
                        key: k,
                        value: v.into(),
                    })
                    .collect(),
            },
        }
    }
}

/// Decode a foreign-supplied [`FfiRuntimeValue`] back into a Rust
/// [`RuntimeValue`]. Rejects out-of-range integer strings.
pub fn ffi_to_runtime_value(v: FfiRuntimeValue) -> Result<RuntimeValue, FfiRuntimeValueError> {
    Ok(match v {
        FfiRuntimeValue::Null => RuntimeValue::Null,
        FfiRuntimeValue::Bool { value } => RuntimeValue::Bool(value),
        FfiRuntimeValue::Int { value } => {
            let n = value
                .parse::<i128>()
                .map_err(|e| FfiRuntimeValueError::IntParse {
                    raw: value,
                    error: e.to_string(),
                })?;
            RuntimeValue::Int(n)
        }
        FfiRuntimeValue::Bytes { value } => RuntimeValue::Bytes(value),
        FfiRuntimeValue::Str { value } => RuntimeValue::String(value),
        FfiRuntimeValue::Array { items } => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(ffi_to_runtime_value(item)?);
            }
            RuntimeValue::Array(out)
        }
        FfiRuntimeValue::Object { entries } => {
            let mut out = BTreeMap::new();
            for entry in entries {
                out.insert(entry.key, ffi_to_runtime_value(entry.value)?);
            }
            RuntimeValue::Object(out)
        }
    })
}

#[derive(Debug, thiserror::Error)]
pub enum FfiRuntimeValueError {
    #[error("FfiRuntimeValue::Int payload `{raw}` is not a valid i128: {error}")]
    IntParse { raw: String, error: String },
}
