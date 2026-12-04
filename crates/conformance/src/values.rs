//! Default values for constructor and circuit arguments and witness
//! results: the same zero value on moonproof's side and, in the worker's
//! typed wire encoding, on the official runtime's.

use std::collections::HashMap;

use moonproof_runtime::IrResult;
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{Argument, TypeDescriptor};
use serde_json::{Value, json};

/// The zero value of `ty` as moonproof represents it.
///
/// # Errors
///
/// When moonproof cannot encode a default for `ty`.
pub fn default_value(ty: &TypeDescriptor) -> Result<RuntimeValue, String> {
    let av = moonproof_runtime::ir::descriptor::encode_default(ty).map_err(|e| e.to_string())?;
    moonproof_runtime::decode_aligned_value_full(ty, &av).map_err(|e| e.to_string())
}

/// The zero value of `ty` in the worker's wire encoding (`$bi` bigints,
/// `$u8` byte arrays).
///
/// # Errors
///
/// For a type the worker has no encoding for.
pub fn default_wire(ty: &TypeDescriptor) -> Result<Value, String> {
    let zero = || json!({ "$bi": "0" });
    Ok(match ty {
        TypeDescriptor::Boolean => Value::Bool(false),
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar
        | TypeDescriptor::Uint { .. } => zero(),
        TypeDescriptor::Bytes { length } => json!({ "$u8": "00".repeat(*length as usize) }),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => Value::String(String::new()),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => json!({ "$u8": "" }),
        TypeDescriptor::Vector { elt_type, length } => Value::Array(
            (0..*length)
                .map(|_| default_wire(elt_type))
                .collect::<Result<_, _>>()?,
        ),
        TypeDescriptor::Tuple { types } => {
            Value::Array(types.iter().map(default_wire).collect::<Result<_, _>>()?)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut fields = serde_json::Map::new();
            for f in elements {
                fields.insert(f.name.clone(), default_wire(&f.field_type)?);
            }
            Value::Object(fields)
        }
        TypeDescriptor::Enum { .. } => json!(0),
        TypeDescriptor::Alias { of, .. } => default_wire(of)?,
        TypeDescriptor::JubjubPoint | TypeDescriptor::Curve25519Point => {
            json!({ "x": zero(), "y": { "$bi": "1" } })
        }
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point => {
            json!({ "x": zero(), "y": zero(), "identity": true })
        }
        other => return Err(format!("no wire default for {other:?}")),
    })
}

/// Default arguments for a circuit or constructor, moonproof side: null
/// for none, the value for one, an array for several.
///
/// # Errors
///
/// When an argument type has no default.
pub fn default_args(args: &[Argument]) -> Result<RuntimeValue, String> {
    match args {
        [] => Ok(RuntimeValue::Null),
        [one] => default_value(&one.arg_type),
        many => Ok(RuntimeValue::Array(
            many.iter()
                .map(|a| default_value(&a.arg_type))
                .collect::<Result<_, _>>()?,
        )),
    }
}

/// Default arguments in the worker's wire encoding.
///
/// # Errors
///
/// When an argument type has no wire default.
pub fn default_wire_args(args: &[Argument]) -> Result<Vec<Value>, String> {
    args.iter().map(|a| default_wire(&a.arg_type)).collect()
}

/// Witnesses that answer every call with their result type's zero value
/// and leave private state unchanged.
#[derive(Debug)]
pub struct DefaultWitnesses(pub HashMap<String, TypeDescriptor>);

impl moonproof_runtime::Witnesses for DefaultWitnesses {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        let ty = self.0.get(name).ok_or_else(|| {
            moonproof_runtime::IrDriverError::Witness(format!("unknown witness {name}"))
        })?;
        let observed = default_value(ty).map_err(|e| {
            moonproof_runtime::IrDriverError::Witness(format!("default for witness {name}: {e}"))
        })?;
        Ok(WitnessResult {
            observed,
            next_private_state: private_state.clone(),
        })
    }
}
