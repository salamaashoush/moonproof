//! Contract IR introspection, Compact type formatting, JSON Schema generation
//! (for schema-driven circuit call forms), and JSON <-> `RuntimeValue`
//! conversion.

use std::collections::BTreeMap;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{Argument, MoonIr, Storage, TypeDescriptor};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};

/// Complete introspected contract surface for UI rendering and form generation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractSurface {
    pub name: String,
    pub compiler_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub constructor_args: Vec<ParamSpec>,
    pub circuits: Vec<CircuitSpec>,
    pub witnesses: Vec<WitnessSpec>,
    pub ledger: Vec<LedgerFieldSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSpec {
    pub name: String,
    pub type_label: String,
    pub schema: JsonValue,
    pub default_value: JsonValue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitSpec {
    pub name: String,
    pub exported: bool,
    pub pure: bool,
    pub arguments: Vec<ParamSpec>,
    pub return_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WitnessSpec {
    pub name: String,
    pub arguments: Vec<ParamSpec>,
    pub return_type: String,
    pub return_schema: JsonValue,
    pub default_return: JsonValue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerFieldSpec {
    pub index: usize,
    pub name: String,
    pub kind: String,
    pub type_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
}

/// Introspect a compiled [`MoonIr`] into a UI-ready [`ContractSurface`].
#[must_use]
pub fn introspect_ir(name: &str, ir: &MoonIr) -> ContractSurface {
    let constructor_args = ir
        .constructor
        .arguments
        .iter()
        .map(param_from_arg)
        .collect();

    let circuits = ir
        .circuits
        .iter()
        .map(|c| CircuitSpec {
            name: c.name.clone(),
            exported: c.exported,
            pure: c.pure,
            arguments: c.arguments.iter().map(param_from_arg).collect(),
            return_type: type_label(&c.result_type),
        })
        .collect();

    let witnesses = ir
        .witnesses
        .iter()
        .map(|w| WitnessSpec {
            name: w.name.clone(),
            arguments: w.arguments.iter().map(param_from_arg).collect(),
            return_type: type_label(&w.result_type),
            return_schema: type_to_json_schema(&w.result_type),
            default_return: default_json_for_type(&w.result_type),
        })
        .collect();

    let ledger = ir
        .ledger
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let (key_type, value_type, full_label) = match &field.storage {
                Storage::Counter => (None, Some("Uint<64>".to_owned()), "Counter".to_owned()),
                Storage::Cell { of } => {
                    let t = type_label(of);
                    (None, Some(t.clone()), format!("Cell<{t}>"))
                }
                Storage::Map { key, value } => {
                    let k = type_label(key);
                    let v = type_label(value);
                    (Some(k.clone()), Some(v.clone()), format!("Map<{k}, {v}>"))
                }
                Storage::Set { of } => {
                    let t = type_label(of);
                    (None, Some(t.clone()), format!("Set<{t}>"))
                }
                Storage::List { of } => {
                    let t = type_label(of);
                    (None, Some(t.clone()), format!("List<{t}>"))
                }
                Storage::MerkleTree { of } => {
                    let t = type_label(of);
                    (None, Some(t.clone()), format!("MerkleTree<{t}>"))
                }
                Storage::HistoricMerkleTree { of } => {
                    let t = type_label(of);
                    (None, Some(t.clone()), format!("HistoricMerkleTree<{t}>"))
                }
            };
            LedgerFieldSpec {
                index,
                name: field.name.clone(),
                kind: field.storage.kind().to_owned(),
                type_label: full_label,
                key_type,
                value_type,
            }
        })
        .collect();

    ContractSurface {
        name: name.to_owned(),
        compiler_version: ir.compiler_version.clone(),
        language_version: ir.language_version.clone(),
        runtime_version: ir.runtime_version.clone(),
        constructor_args,
        circuits,
        witnesses,
        ledger,
    }
}

fn param_from_arg(arg: &Argument) -> ParamSpec {
    ParamSpec {
        name: arg.name.clone(),
        type_label: type_label(&arg.arg_type),
        schema: type_to_json_schema(&arg.arg_type),
        default_value: default_json_for_type(&arg.arg_type),
    }
}

/// Human-readable Compact type label.
#[must_use]
pub fn type_label(ty: &TypeDescriptor) -> String {
    match ty {
        TypeDescriptor::Boolean => "Boolean".to_owned(),
        TypeDescriptor::Field => "Field".to_owned(),
        TypeDescriptor::JubjubScalar => "JubjubScalar".to_owned(),
        TypeDescriptor::Secp256k1Base => "Secp256k1Base".to_owned(),
        TypeDescriptor::Secp256k1Scalar => "Secp256k1Scalar".to_owned(),
        TypeDescriptor::Secp256r1Base => "Secp256r1Base".to_owned(),
        TypeDescriptor::Secp256r1Scalar => "Secp256r1Scalar".to_owned(),
        TypeDescriptor::Curve25519Base => "Curve25519Base".to_owned(),
        TypeDescriptor::Curve25519Scalar => "Curve25519Scalar".to_owned(),
        TypeDescriptor::JubjubPoint => "CurvePoint".to_owned(),
        TypeDescriptor::Secp256k1Point => "Secp256k1Point".to_owned(),
        TypeDescriptor::Secp256r1Point => "Secp256r1Point".to_owned(),
        TypeDescriptor::Curve25519Point => "Curve25519Point".to_owned(),
        TypeDescriptor::Unknown => "Unknown".to_owned(),
        TypeDescriptor::Uint { maxval, .. } => format!("Uint<0..{}>", maxval.0),
        TypeDescriptor::Bytes { length } => format!("Bytes<{length}>"),
        TypeDescriptor::Opaque { ts_type } => format!("Opaque<\"{ts_type}\">"),
        TypeDescriptor::Vector { length, elt_type } => {
            format!("Vector<{length}, {}>", type_label(elt_type))
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "[]".to_owned()
            } else {
                let parts: Vec<String> = types.iter().map(type_label).collect();
                format!("[{}]", parts.join(", "))
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. }
        | TypeDescriptor::Contract { name, .. } => name.clone(),
        TypeDescriptor::Cell { of } => format!("Cell<{}>", type_label(of)),
        TypeDescriptor::Counter => "Counter".to_owned(),
        TypeDescriptor::Map { key, value } => {
            format!("Map<{}, {}>", type_label(key), type_label(value))
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", type_label(of)),
        TypeDescriptor::List { of } => format!("List<{}>", type_label(of)),
        _ => "Opaque".to_owned(),
    }
}

/// Generate a JSON Schema for a Compact [`TypeDescriptor`] so the UI's
/// `CircuitCallForm` renders typed controls (`TextField`, `SegmentedField`,
/// `SchemaValueField`, etc.).
#[must_use]
pub fn type_to_json_schema(ty: &TypeDescriptor) -> JsonValue {
    match ty {
        TypeDescriptor::Boolean => json!({ "type": "boolean" }),
        // JSON numbers lose digits past 2^53, so the bound goes as its digits
        // and the playground reads it into the schema's `maximum` as a bigint.
        TypeDescriptor::Uint { maxval, .. } => json!({
            "type": "integer",
            "minimum": 0,
            "description": format!("Uint<0..{}>", maxval.0),
            "x-compact-type": "uint",
            "x-compact-maximum": maxval.to_string(),
        }),
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => json!({
            "type": "string",
            "description": format!("{} integer (decimal or 0x hex)", type_label(ty)),
            "x-compact-type": "field",
        }),
        TypeDescriptor::Bytes { length } => {
            let written = 2 + 2 * length;
            json!({
                "type": "string",
                "description": format!("Hex-encoded Bytes<{length}> (0x...)"),
                "minLength": written,
                "maxLength": written,
                "pattern": "^0[xX][0-9a-fA-F]*$",
                "x-compact-type": "bytes",
                "x-bytes-length": length,
            })
        }
        TypeDescriptor::Opaque { ts_type } => {
            if ts_type == "string" {
                json!({ "type": "string", "description": "Opaque<\"string\">" })
            } else {
                json!({ "type": "string", "description": format!("Opaque<\"{ts_type}\">") })
            }
        }
        TypeDescriptor::Vector { length, elt_type } => json!({
            "type": "array",
            "minItems": length,
            "maxItems": length,
            "items": type_to_json_schema(elt_type),
        }),
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                json!({ "type": "null" })
            } else {
                let items: Vec<JsonValue> = types.iter().map(type_to_json_schema).collect();
                json!({
                    "type": "array",
                    "prefixItems": items,
                    "items": false,
                    "minItems": types.len(),
                    "maxItems": types.len(),
                })
            }
        }
        TypeDescriptor::Struct { name, elements } => {
            let mut props = serde_json::Map::new();
            let mut req = Vec::new();
            for el in elements {
                props.insert(el.name.clone(), type_to_json_schema(&el.field_type));
                req.push(JsonValue::String(el.name.clone()));
            }
            json!({
                "type": "object",
                "title": name,
                "properties": props,
                "required": req,
            })
        }
        TypeDescriptor::Enum { name, elements } => json!({
            "type": "string",
            "title": name,
            "enum": elements,
        }),
        TypeDescriptor::Alias { of, .. } => type_to_json_schema(of),
        TypeDescriptor::JubjubPoint
        | TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => json!({
            "type": "object",
            "title": type_label(ty),
            "properties": {
                "x": { "type": "string" },
                "y": { "type": "string" }
            },
            "required": ["x", "y"]
        }),
        _ => json!({ "type": "string", "description": type_label(ty) }),
    }
}

/// Synthesize a valid default JSON value for a Compact [`TypeDescriptor`].
#[must_use]
pub fn default_json_for_type(ty: &TypeDescriptor) -> JsonValue {
    match ty {
        TypeDescriptor::Boolean => json!(false),
        TypeDescriptor::Uint { .. } => json!(0),
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => json!("0"),
        TypeDescriptor::Bytes { length } => {
            let zeros = "00".repeat(usize::try_from(*length).unwrap_or(0));
            json!(format!("0x{zeros}"))
        }
        TypeDescriptor::Opaque { ts_type } => {
            if ts_type == "string" {
                json!("")
            } else {
                json!("0x")
            }
        }
        TypeDescriptor::Vector { length, elt_type } => {
            let n = usize::try_from(*length).unwrap_or(0).min(16);
            let item = default_json_for_type(elt_type);
            JsonValue::Array(vec![item; n])
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                JsonValue::Null
            } else {
                JsonValue::Array(types.iter().map(default_json_for_type).collect())
            }
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = serde_json::Map::new();
            for el in elements {
                obj.insert(el.name.clone(), default_json_for_type(&el.field_type));
            }
            JsonValue::Object(obj)
        }
        TypeDescriptor::Enum { elements, .. } => {
            json!(elements.first().cloned().unwrap_or_default())
        }
        TypeDescriptor::Alias { of, .. } => default_json_for_type(of),
        TypeDescriptor::JubjubPoint
        | TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => json!({ "x": "0", "y": "1" }),
        _ => JsonValue::Null,
    }
}

/// Convert user JSON input into a [`RuntimeValue`] guided by an optional Compact
/// [`TypeDescriptor`].
pub fn json_to_runtime_value(
    val: &JsonValue,
    ty: Option<&TypeDescriptor>,
) -> Result<RuntimeValue, String> {
    if let Some(TypeDescriptor::Alias { of, .. }) = ty {
        return json_to_runtime_value(val, Some(of));
    }

    match ty {
        Some(TypeDescriptor::Bytes { length }) => {
            let bytes = decode_bytes_json(val)?;
            let expected = usize::try_from(*length).unwrap_or(0);
            if bytes.len() != expected {
                // Allow shorter hex/utf8 inputs by right-padding with zeros for
                // ergonomic playground calls, unless longer than expected.
                if bytes.len() < expected {
                    let mut padded = vec![0u8; expected];
                    padded[..bytes.len()].copy_from_slice(&bytes);
                    return Ok(RuntimeValue::Bytes(padded));
                }
                return Err(format!(
                    "expected Bytes<{expected}>, got {} bytes",
                    bytes.len()
                ));
            }
            Ok(RuntimeValue::Bytes(bytes))
        }
        Some(TypeDescriptor::Boolean) => match val {
            JsonValue::Bool(b) => Ok(RuntimeValue::Bool(*b)),
            JsonValue::String(s) if s == "true" => Ok(RuntimeValue::Bool(true)),
            JsonValue::String(s) if s == "false" => Ok(RuntimeValue::Bool(false)),
            _ => Err(format!("expected Boolean, got {val}")),
        },
        Some(
            TypeDescriptor::Uint { .. }
            | TypeDescriptor::Field
            | TypeDescriptor::JubjubScalar
            | TypeDescriptor::Secp256k1Base
            | TypeDescriptor::Secp256k1Scalar
            | TypeDescriptor::Secp256r1Base
            | TypeDescriptor::Secp256r1Scalar
            | TypeDescriptor::Curve25519Base
            | TypeDescriptor::Curve25519Scalar,
        ) => {
            let n = parse_i128_json(val)?;
            Ok(RuntimeValue::Int(n))
        }
        // MoonVM holds an enum value as its variant's name; an ordinal names
        // the variant at that place.
        Some(TypeDescriptor::Enum { elements, .. }) => {
            let ordinal = |idx: Option<usize>| {
                idx.and_then(|i| elements.get(i))
                    .map(|name| RuntimeValue::String(name.clone()))
                    .ok_or_else(|| {
                        format!("no enum variant at {val} (expected one of {elements:?})")
                    })
            };
            match val {
                JsonValue::Number(n) => ordinal(n.as_u64().and_then(|i| usize::try_from(i).ok())),
                JsonValue::String(s) if elements.contains(s) => Ok(RuntimeValue::String(s.clone())),
                JsonValue::String(s) => match s.trim().parse::<usize>() {
                    Ok(i) => ordinal(Some(i)),
                    Err(_) => Err(format!(
                        "unknown enum variant `{s}` (expected one of {elements:?})"
                    )),
                },
                _ => Err(format!("expected enum variant, got {val}")),
            }
        }
        Some(TypeDescriptor::Struct { elements, .. }) => {
            let obj = val
                .as_object()
                .ok_or_else(|| format!("expected object for struct, got {val}"))?;
            let mut map = BTreeMap::new();
            for el in elements {
                let child = obj.get(&el.name).unwrap_or(&JsonValue::Null);
                map.insert(
                    el.name.clone(),
                    json_to_runtime_value(child, Some(&el.field_type))?,
                );
            }
            Ok(RuntimeValue::Object(map))
        }
        Some(TypeDescriptor::Vector { elt_type, .. }) => {
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected array for Vector, got {val}"))?;
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_runtime_value(item, Some(elt_type))?);
            }
            Ok(RuntimeValue::Array(out))
        }
        Some(TypeDescriptor::Tuple { types }) => {
            if types.is_empty() {
                return Ok(RuntimeValue::Array(Vec::new()));
            }
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected tuple array, got {val}"))?;
            let mut out = Vec::with_capacity(types.len());
            for (idx, t) in types.iter().enumerate() {
                let item = arr.get(idx).unwrap_or(&JsonValue::Null);
                out.push(json_to_runtime_value(item, Some(t))?);
            }
            Ok(RuntimeValue::Array(out))
        }
        _ => json_to_runtime_value_untyped(val),
    }
}

/// Convert untyped JSON (e.g. private state or ad-hoc console values) into [`RuntimeValue`].
pub fn json_to_runtime_value_untyped(val: &JsonValue) -> Result<RuntimeValue, String> {
    match val {
        JsonValue::Null => Ok(RuntimeValue::Null),
        JsonValue::Bool(b) => Ok(RuntimeValue::Bool(*b)),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(RuntimeValue::Int(i128::from(i)))
            } else if let Some(u) = n.as_u64() {
                Ok(RuntimeValue::Int(i128::from(u)))
            } else {
                Err(format!("non-integer number {n} not supported in Compact"))
            }
        }
        JsonValue::String(s) => {
            if let Some(hex_part) = s.strip_prefix("0x")
                && !hex_part.is_empty()
                && hex_part.len().is_multiple_of(2)
                && hex_part.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(bytes) = hex::decode(hex_part)
            {
                return Ok(RuntimeValue::Bytes(bytes));
            }
            Ok(RuntimeValue::String(s.clone()))
        }
        JsonValue::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_runtime_value_untyped(item)?);
            }
            Ok(RuntimeValue::Array(out))
        }
        JsonValue::Object(obj) => {
            let mut map = BTreeMap::new();
            for (k, v) in obj {
                map.insert(k.clone(), json_to_runtime_value_untyped(v)?);
            }
            Ok(RuntimeValue::Object(map))
        }
    }
}

/// Convert a [`RuntimeValue`] into clean, human- and UI-friendly JSON (bigints
/// encoded as decimal strings when outside JS safe integer range, bytes as `0x...`).
#[must_use]
pub fn runtime_value_to_json(val: &RuntimeValue) -> JsonValue {
    match val {
        RuntimeValue::Null => JsonValue::Null,
        RuntimeValue::Bool(b) => JsonValue::Bool(*b),
        RuntimeValue::Int(i) => {
            const MAX_SAFE: i128 = 9_007_199_254_740_991;
            if (-MAX_SAFE..=MAX_SAFE).contains(i) {
                JsonValue::Number(serde_json::Number::from(i64::try_from(*i).unwrap_or(0)))
            } else {
                JsonValue::String(i.to_string())
            }
        }
        RuntimeValue::Bytes(b) => JsonValue::String(format!("0x{}", hex::encode(b))),
        RuntimeValue::String(s) => JsonValue::String(s.clone()),
        RuntimeValue::Array(items) => {
            JsonValue::Array(items.iter().map(runtime_value_to_json).collect())
        }
        RuntimeValue::Object(map) => {
            let mut obj = serde_json::Map::new();
            for (k, v) in map {
                obj.insert(k.clone(), runtime_value_to_json(v));
            }
            JsonValue::Object(obj)
        }
    }
}

fn decode_bytes_json(val: &JsonValue) -> Result<Vec<u8>, String> {
    match val {
        JsonValue::String(s) => {
            let trimmed = s.trim();
            if let Some(h) = trimmed
                .strip_prefix("0x")
                .or_else(|| trimmed.strip_prefix("0X"))
            {
                if h.is_empty() {
                    return Ok(Vec::new());
                }
                hex::decode(h).map_err(|e| format!("invalid hex `{trimmed}`: {e}"))
            } else if trimmed.len().is_multiple_of(2)
                && !trimmed.is_empty()
                && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
            {
                hex::decode(trimmed).map_err(|e| format!("invalid hex `{trimmed}`: {e}"))
            } else {
                Ok(trimmed.as_bytes().to_vec())
            }
        }
        JsonValue::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let n = item
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
                    .ok_or_else(|| format!("expected byte 0..255, got {item}"))?;
                out.push(n);
            }
            Ok(out)
        }
        _ => Err(format!("expected hex string or byte array, got {val}")),
    }
}

fn parse_i128_json(val: &JsonValue) -> Result<i128, String> {
    match val {
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i128::from(i))
            } else if let Some(u) = n.as_u64() {
                Ok(i128::from(u))
            } else {
                Err(format!("expected integer, got {n}"))
            }
        }
        JsonValue::String(s) => {
            let t = s.trim().replace('_', "");
            if t.is_empty() {
                return Ok(0);
            }
            if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i128::from_str_radix(h, 16).map_err(|e| format!("invalid hex integer `{s}`: {e}"))
            } else {
                t.parse::<i128>()
                    .map_err(|e| format!("invalid integer `{s}`: {e}"))
            }
        }
        JsonValue::Bool(b) => Ok(i128::from(*b)),
        _ => Err(format!("expected integer, got {val}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ir::ir::IntLit;

    fn colour() -> TypeDescriptor {
        TypeDescriptor::Enum {
            name: "Color".to_owned(),
            elements: vec!["Red".to_owned(), "Green".to_owned(), "Blue".to_owned()],
        }
    }

    #[test]
    fn an_enum_argument_is_its_variant_name() {
        let ty = colour();
        let green = RuntimeValue::String("Green".to_owned());
        assert_eq!(
            json_to_runtime_value(&json!("Green"), Some(&ty)),
            Ok(green.clone())
        );
        assert_eq!(
            json_to_runtime_value(&json!(1), Some(&ty)),
            Ok(green.clone())
        );
        assert_eq!(json_to_runtime_value(&json!("1"), Some(&ty)), Ok(green));
        assert!(json_to_runtime_value(&json!("Purple"), Some(&ty)).is_err());
        assert!(json_to_runtime_value(&json!(3), Some(&ty)).is_err());
    }

    #[test]
    fn a_tuple_schema_holds_exactly_its_items() {
        let ty = TypeDescriptor::Tuple {
            types: vec![TypeDescriptor::Boolean, colour()],
        };
        let schema = type_to_json_schema(&ty);
        assert_eq!(schema["minItems"], json!(2));
        assert_eq!(schema["maxItems"], json!(2));
        assert_eq!(schema["prefixItems"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn a_uint_schema_carries_its_maximum_as_digits() {
        let wide = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(u128::MAX),
            alignment_bytes: None,
        };
        let schema = type_to_json_schema(&wide);
        assert_eq!(
            schema["x-compact-maximum"],
            json!("340282366920938463463374607431768211455")
        );
    }

    #[test]
    fn a_bytes_schema_is_its_exact_hex_length() {
        let schema = type_to_json_schema(&TypeDescriptor::Bytes { length: 4 });
        assert_eq!(schema["minLength"], json!(10));
        assert_eq!(schema["maxLength"], json!(10));
        assert_eq!(schema["pattern"], json!("^0[xX][0-9a-fA-F]*$"));
    }
}
