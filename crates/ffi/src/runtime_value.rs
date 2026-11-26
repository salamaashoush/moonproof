//! `UniFFI` bridge for [`moonproof_runtime_ir::RuntimeValue`].
//!
//! Mirrors the napi-side `RuntimeValue` (`packages/runtime/src/napi/
//! runtime_value.rs`) but as a `UniFFI` typed sum — host bindings get a
//! Python `Union` / Kotlin sealed class / Swift enum / etc. rather than
//! the napi side's "ride as native JS values" trick (which has no
//! `UniFFI` equivalent because every Rust type maps to a host class).
//!
//! Mapping per variant:
//!
//! | `RuntimeValue` (Rust)  | `RuntimeValue` (`UniFFI`)                 |
//! |----------------------|---------------------------------------|
//! | `Null`               | `.Null`                               |
//! | `Bool(b)`            | `.Bool { value }`                     |
//! | `Int(i)`             | `.Int { value }` (decimal `String`)   |
//! | `Bytes(b)`           | `.Bytes { value }` (`Vec<u8>`)        |
//! | `String(s)`          | `.Str { value }`                      |
//! | `Array(a)`           | `.Array { items }` (recursive)        |
//! | `Object(o)`          | `.Object { entries }` (recursive map) |
//!
//! `i128` rides as a decimal `String` because `UniFFI` bindings (Swift /
//! Kotlin / Python) lack a native 128-bit integer; this preserves
//! every bit. `into_ir_value` rejects malformed strings loudly.

use std::collections::BTreeMap;

use moonproof_runtime_ir::RuntimeValue as IrValue;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RuntimeValue {
    Null,
    Bool {
        value: bool,
    },
    /// `i128` carried as decimal string — no native 128-bit type
    /// across `UniFFI` bindings.
    Int {
        value: String,
    },
    Bytes {
        value: Vec<u8>,
    },
    Str {
        value: String,
    },
    Array {
        items: Vec<RuntimeValue>,
    },
    Object {
        entries: Vec<RuntimeValueEntry>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RuntimeValueEntry {
    pub key: String,
    pub value: RuntimeValue,
}

impl From<IrValue> for RuntimeValue {
    fn from(v: IrValue) -> Self {
        match v {
            IrValue::Null => RuntimeValue::Null,
            IrValue::Bool(b) => RuntimeValue::Bool { value: b },
            IrValue::Int(i) => RuntimeValue::Int {
                value: i.to_string(),
            },
            IrValue::Bytes(b) => RuntimeValue::Bytes { value: b },
            IrValue::String(s) => RuntimeValue::Str { value: s },
            IrValue::Array(a) => RuntimeValue::Array {
                items: a.into_iter().map(Into::into).collect(),
            },
            IrValue::Object(o) => RuntimeValue::Object {
                entries: o
                    .into_iter()
                    .map(|(k, v)| RuntimeValueEntry {
                        key: k,
                        value: v.into(),
                    })
                    .collect(),
            },
        }
    }
}

/// Decode a foreign-supplied [`RuntimeValue`] back into the canonical
/// IR enum. Rejects out-of-range integer strings.
pub fn into_ir_value(v: RuntimeValue) -> Result<IrValue, RuntimeValueError> {
    Ok(match v {
        RuntimeValue::Null => IrValue::Null,
        RuntimeValue::Bool { value } => IrValue::Bool(value),
        RuntimeValue::Int { value } => {
            let n = value
                .parse::<i128>()
                .map_err(|e| RuntimeValueError::IntParse {
                    raw: value,
                    error: e.to_string(),
                })?;
            IrValue::Int(n)
        }
        RuntimeValue::Bytes { value } => IrValue::Bytes(value),
        RuntimeValue::Str { value } => IrValue::String(value),
        RuntimeValue::Array { items } => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(into_ir_value(item)?);
            }
            IrValue::Array(out)
        }
        RuntimeValue::Object { entries } => {
            let mut out = BTreeMap::new();
            for entry in entries {
                out.insert(entry.key, into_ir_value(entry.value)?);
            }
            IrValue::Object(out)
        }
    })
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeValueError {
    #[error("RuntimeValue::Int payload `{raw}` is not a valid i128: {error}")]
    IntParse { raw: String, error: String },
}
