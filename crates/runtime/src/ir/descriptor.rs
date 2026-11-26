//! Descriptor → `AlignedValue` helpers.
//!
//! The IR's `descriptors` table assigns numeric IDs to every type that
//! appears at a runtime boundary. Encoding a JSON literal into an
//! `AlignedValue` (Compact's wire-format atom) requires knowing the
//! target descriptor: a `Uint<16>` literal of `5` is one byte sequence;
//! a `Uint<64>` literal of `5` is a different one. This module is the
//! mapping from descriptor + JSON value to `AlignedValue`.

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_runtime_ir::ir::{FieldType, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue as Value;

use super::error::{IrDriverError, Result};

/// Convert a JSON literal to an `AlignedValue` typed by `descriptor`.
///
/// Compound shapes (`Struct`, `Tuple`, `Vector`, `Cell`) recursively
/// concat their elements' `AlignedValues`. `Enum` looks up the variant
/// name in the descriptor's element list and encodes the index as a
/// 1-byte aligned value (Compact's enums fit in a u8). `Counter` is
/// a u64 cell. Container types (Map, Set, List, `MerkleTree`,
/// `HistoricMerkleTree`) have no flat `AlignedValue` encoding — they
/// live as `StateValue::{Map,BoundedMerkleTree}` slots, not as
/// circuit-arg-shaped values.
pub fn encode_literal(descriptor: &TypeDescriptor, value: &Value) -> Result<AlignedValue> {
    match descriptor {
        TypeDescriptor::Uint { maxval, .. } => encode_uint(maxval, value),
        TypeDescriptor::Bytes { length } => encode_bytes(*length, value),
        TypeDescriptor::Boolean => encode_bool(value),
        TypeDescriptor::Field => encode_field(value),
        TypeDescriptor::JubjubScalar => {
            super::curve::encode_field_type(FieldType::JubjubScalar, value)
        }
        TypeDescriptor::Secp256k1Base => {
            super::curve::encode_field_type(FieldType::Secp256k1Base, value)
        }
        TypeDescriptor::Secp256k1Scalar => {
            super::curve::encode_field_type(FieldType::Secp256k1Scalar, value)
        }
        TypeDescriptor::Secp256r1Base => {
            super::curve::encode_field_type(FieldType::Secp256r1Base, value)
        }
        TypeDescriptor::Secp256r1Scalar => {
            super::curve::encode_field_type(FieldType::Secp256r1Scalar, value)
        }
        TypeDescriptor::Curve25519Base => {
            super::curve::encode_field_type(FieldType::Curve25519Base, value)
        }
        TypeDescriptor::Curve25519Scalar => {
            super::curve::encode_field_type(FieldType::Curve25519Scalar, value)
        }
        TypeDescriptor::JubjubPoint => super::curve::encode_jubjub_point(value),
        TypeDescriptor::Secp256k1Point => super::curve::encode_weierstrass_point(
            FieldType::Secp256k1Base,
            value,
            "Secp256k1Point",
        ),
        TypeDescriptor::Secp256r1Point => super::curve::encode_weierstrass_point(
            FieldType::Secp256r1Base,
            value,
            "Secp256r1Point",
        ),
        TypeDescriptor::Curve25519Point => super::curve::encode_curve25519_point(value),
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => encode_literal(of, value),
        TypeDescriptor::Counter => encode_uint(
            &moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
            value,
        ),
        TypeDescriptor::Struct { elements, name } => encode_struct(name, elements, value),
        TypeDescriptor::Tuple { types } => encode_tuple(types, value),
        TypeDescriptor::Vector { elt_type, length } => encode_vector(elt_type, *length, value),
        TypeDescriptor::Enum { elements, name } => encode_enum(name, elements, value),
        TypeDescriptor::Opaque { ts_type } => encode_opaque(ts_type, value),
        TypeDescriptor::Contract { .. } => {
            encode_literal(&TypeDescriptor::contract_address(), value)
        }
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Unknown => Err(IrDriverError::unimplemented(format!(
            "encode_literal not implemented for descriptor {descriptor:?}"
        ))),
    }
}

/// Encode an `Opaque<tsType>` literal. Two shapes are supported:
///
/// - `tsType="string"` — JSON is a UTF-8 string; encoded bytes are
///   `string.as_bytes()`. Matches `CompactTypeOpaqueString.toValue`
///   in `@midnight-ntwrk/compact-runtime`.
/// - `tsType="Uint8Array"` — JSON is a hex string (matching the
///   `Bytes<N>` convention); encoded bytes are `hex::decode(s)`.
///   Matches the standard library's `Opaque<"Uint8Array">` usage
///   (e.g. `zerocash.compact`'s `ciphertexts` ledger field, or any
///   contract storing raw byte buffers).
///
/// Both produce a single `ValueAtom` — alignment `Compress` — so the
/// on-chain VM treats them identically once encoded; the difference
/// is only in the JSON representation at the call boundary.
fn encode_opaque(ts_type: &str, value: &Value) -> Result<AlignedValue> {
    match ts_type {
        "string" => {
            let s = value.as_str().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "expected string for Opaque<string>, got {value}"
                ))
            })?;
            // `Vec<u8>` is the right input — `&[u8]: Clone` doesn't
            // hold so the standard `From<&T>` chain doesn't apply.
            Ok(AlignedValue::from(s.as_bytes().to_vec()))
        }
        "Uint8Array" => {
            let bytes = value.as_bytes().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "expected Bytes for Opaque<Uint8Array>, got {value}"
                ))
            })?;
            Ok(AlignedValue::from(bytes.to_vec()))
        }
        // `Opaque<'JubjubPoint'>` is laid out as two Field atoms — see
        // upstream `compact/runtime/src/compact-types.ts::CompactTypeJubjubPoint.alignment`.
        // RuntimeValue shape mirrors the TS struct: `Object { x: Bytes, y: Bytes }`.
        "JubjubPoint" => {
            let obj = value.as_object().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "expected object for Opaque<JubjubPoint>, got {value}"
                ))
            })?;
            let x = obj.get("x").ok_or_else(|| {
                IrDriverError::TypeMismatch("Opaque<JubjubPoint> missing field 'x'".into())
            })?;
            let y = obj.get("y").ok_or_else(|| {
                IrDriverError::TypeMismatch("Opaque<JubjubPoint> missing field 'y'".into())
            })?;
            let x_av = encode_field(x)?;
            let y_av = encode_field(y)?;
            Ok(AlignedValue::concat([&x_av, &y_av]))
        }
        other => Err(IrDriverError::unimplemented(format!(
            "encode_literal Opaque<{other}>"
        ))),
    }
}

/// Encode each struct field in declaration order and concatenate.
fn encode_struct(
    name: &str,
    elements: &[moonproof_runtime_ir::ir::StructField],
    value: &Value,
) -> Result<AlignedValue> {
    let obj = value.as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("expected object for struct {name}, got {value}"))
    })?;
    let mut atoms: Vec<AlignedValue> = Vec::with_capacity(elements.len());
    for field in elements {
        let field_v = obj.get(&field.name).ok_or_else(|| {
            IrDriverError::TypeMismatch(format!(
                "struct {name} missing field '{}'; got keys {:?}",
                field.name,
                obj.keys().collect::<Vec<_>>()
            ))
        })?;
        atoms.push(encode_literal(&field.field_type, field_v)?);
    }
    Ok(AlignedValue::concat(atoms.iter()))
}

/// Encode tuple elements positionally and concatenate.
fn encode_tuple(types: &[TypeDescriptor], value: &Value) -> Result<AlignedValue> {
    let arr = value.as_array().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("expected array for tuple, got {value}"))
    })?;
    if arr.len() != types.len() {
        return Err(IrDriverError::TypeMismatch(format!(
            "tuple arity mismatch: expected {}, got {}",
            types.len(),
            arr.len()
        )));
    }
    let mut atoms: Vec<AlignedValue> = Vec::with_capacity(types.len());
    for (t, v) in types.iter().zip(arr.iter()) {
        atoms.push(encode_literal(t, v)?);
    }
    Ok(AlignedValue::concat(atoms.iter()))
}

/// Encode a fixed-length vector. Element count must match `length`.
fn encode_vector(elt_type: &TypeDescriptor, length: u32, value: &Value) -> Result<AlignedValue> {
    let arr = value.as_array().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("expected array for vector, got {value}"))
    })?;
    if u32::try_from(arr.len()) != Ok(length) {
        return Err(IrDriverError::TypeMismatch(format!(
            "vector length mismatch: expected {length}, got {}",
            arr.len()
        )));
    }
    let mut atoms: Vec<AlignedValue> = Vec::with_capacity(length as usize);
    for v in arr {
        atoms.push(encode_literal(elt_type, v)?);
    }
    Ok(AlignedValue::concat(atoms.iter()))
}

/// Encode an enum by looking up the variant name in the descriptor's
/// element list. Compact enums fit in a single byte (256 variants
/// max) — encode as `u8`. Variant must match by string name.
fn encode_enum(name: &str, elements: &[String], value: &Value) -> Result<AlignedValue> {
    let variant = value.as_str().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "expected enum-variant string for {name}, got {value}"
        ))
    })?;
    let index = elements.iter().position(|v| v == variant).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "enum {name}: variant '{variant}' not in {elements:?}"
        ))
    })?;
    let index_u8 = u8::try_from(index).map_err(|_| {
        IrDriverError::TypeMismatch(format!(
            "enum {name} variant index {index} exceeds u8 — wire encoding assumes ≤256 variants"
        ))
    })?;
    Ok(AlignedValue::from(index_u8))
}

/// Produce the wire-format zero `AlignedValue` for any descriptor —
/// the value `{vm: null, type: ...}` carries in IR pushdowns. Recurses
/// through compound types so a default `Either` is `(false, default
/// ZswapCoinPublicKey, default ContractAddress)`, etc.
pub fn encode_default(descriptor: &TypeDescriptor) -> Result<AlignedValue> {
    match descriptor {
        TypeDescriptor::Boolean => Ok(AlignedValue::from(false)),
        TypeDescriptor::Uint { maxval, .. } => encode_uint(maxval, &Value::Int(0)),
        TypeDescriptor::Counter => Ok(AlignedValue::from(0u64)),
        TypeDescriptor::Bytes { length } => {
            encode_bytes(*length, &Value::Bytes(vec![0u8; *length as usize]))
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => encode_default(of),
        TypeDescriptor::Struct { elements, .. } => {
            let mut atoms: Vec<AlignedValue> = Vec::with_capacity(elements.len());
            for field in elements {
                atoms.push(encode_default(&field.field_type)?);
            }
            Ok(AlignedValue::concat(atoms.iter()))
        }
        TypeDescriptor::Tuple { types } => {
            let mut atoms: Vec<AlignedValue> = Vec::with_capacity(types.len());
            for t in types {
                atoms.push(encode_default(t)?);
            }
            Ok(AlignedValue::concat(atoms.iter()))
        }
        TypeDescriptor::Vector { elt_type, length } => {
            let mut atoms: Vec<AlignedValue> = Vec::with_capacity(*length as usize);
            for _ in 0..*length {
                atoms.push(encode_default(elt_type)?);
            }
            Ok(AlignedValue::concat(atoms.iter()))
        }
        TypeDescriptor::Enum { .. } => Ok(AlignedValue::from(0u8)),
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" | "Uint8Array" => Ok(AlignedValue::from(Vec::<u8>::new())),
            "JubjubPoint" => encode_default(&TypeDescriptor::JubjubPoint),
            other => Err(IrDriverError::unimplemented(format!(
                "encode_default for Opaque<{other}>"
            ))),
        },
        TypeDescriptor::Field => encode_field(&Value::Int(0)),
        // Zero in each foreign field. The secp encoders rotate that to
        // `modulus - 1` on the wire, which is what upstream writes.
        TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => encode_literal(descriptor, &Value::Int(0)),
        // The Edwards identity is (0, 1), per `EmbeddedGroupAffine::identity`
        // in transient-crypto and `print-typescript.ss`'s default. (0, 0) is
        // not a curve point at all.
        TypeDescriptor::JubjubPoint => {
            let x = encode_field(&Value::Int(0))?;
            let y = encode_field(&Value::Int(1))?;
            Ok(AlignedValue::concat([&x, &y]))
        }
        // A Weierstrass identity is the point at infinity, flagged rather
        // than coordinate-encoded.
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point => {
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), Value::Int(0));
            obj.insert("y".to_owned(), Value::Int(0));
            obj.insert("identity".to_owned(), Value::Bool(true));
            encode_literal(descriptor, &Value::Object(obj))
        }
        // Curve25519 is an Edwards curve: the identity is (0, 1).
        TypeDescriptor::Curve25519Point => {
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), Value::Int(0));
            obj.insert("y".to_owned(), Value::Int(1));
            super::curve::encode_curve25519_point(&Value::Object(obj))
        }
        TypeDescriptor::Contract { .. } => encode_default(&TypeDescriptor::contract_address()),
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Unknown => Err(IrDriverError::unimplemented(format!(
            "encode_default for descriptor {descriptor:?} (container types have no flat default)"
        ))),
    }
}

/// Encode a Uint literal sized by its `maxval`. Picks the alignment
/// width matching the JS backend's `_descriptor_N`-emit convention:
/// `≤ u8::MAX` → 1 byte, `≤ u16::MAX` → 2 bytes, `≤ u32::MAX` → 4
/// bytes, `≤ u64::MAX` → 8 bytes, otherwise 16 bytes.
pub fn encode_uint(
    maxval: &moonproof_runtime_ir::ir::IntLit,
    value: &Value,
) -> Result<AlignedValue> {
    let max = maxval
        .as_u128()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("Uint maxval {maxval} out of u128")))?;
    let v = json_as_u128(value)?;
    let exceeds = || IrDriverError::TypeMismatch(format!("value {v} exceeds Uint maxval {max}"));
    if v > max {
        return Err(exceeds());
    }
    if max <= u128::from(u8::MAX) {
        Ok(AlignedValue::from(u8::try_from(v).map_err(|_| exceeds())?))
    } else if max <= u128::from(u16::MAX) {
        Ok(AlignedValue::from(u16::try_from(v).map_err(|_| exceeds())?))
    } else if max <= u128::from(u32::MAX) {
        Ok(AlignedValue::from(u32::try_from(v).map_err(|_| exceeds())?))
    } else if max <= u128::from(u64::MAX) {
        Ok(AlignedValue::from(u64::try_from(v).map_err(|_| exceeds())?))
    } else {
        // Use the native 128-bit encoding via the From impl, which
        // produces a 16-byte alignment.
        Ok(AlignedValue::from(v))
    }
}

/// Encode a `Field` literal as an `AlignedValue` with
/// `AlignmentAtom::Field` (matches the upstream `Aligned for Fr` impl
/// in `transient-crypto/src/curve.rs:291`).
///
/// JSON representation for Field is a hex-encoded little-endian byte
/// string of the underlying `Fr` (32 bytes for BLS12-381's scalar
/// field). This matches what `Expression::CastFromBytes` produces:
/// the input bytes are read little-endian (per
/// `compact-runtime/dist/casts.js::convertBytesToField`), zero-padded
/// to 32 bytes, and the result is the same hex string.
pub fn encode_field(value: &Value) -> Result<AlignedValue> {
    // Canonical: `RuntimeValue::Bytes` (32-byte LE BLS scalar repr).
    // `Int` / decimal `String` accepted for arithmetic results
    // (`Expression::Binop` on Field operands; the >u64::MAX path
    // promotes to decimal-string).
    let fr = if let Some(b) = value.as_bytes() {
        moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(b).ok_or_else(|| {
            IrDriverError::TypeMismatch(format!(
                "Field value out of range: {} bytes does not fit in Fr",
                b.len()
            ))
        })?
    } else if let Some(n) = value.as_u128() {
        moonproof_ledger::transient_crypto::curve::Fr::from(n)
    } else if let Some(s) = value.as_str() {
        let n: u128 = s.parse().map_err(|e| {
            IrDriverError::TypeMismatch(format!("Field decimal-string parse failed: '{s}' ({e})"))
        })?;
        moonproof_ledger::transient_crypto::curve::Fr::from(n)
    } else {
        return Err(IrDriverError::TypeMismatch(format!(
            "Field expects bytes or numeric, got {value}"
        )));
    };
    Ok(AlignedValue::from(fr))
}

/// Encode a fixed-length Bytes literal. Accepts hex-encoded strings.
///
/// The encoded `AlignedValue` is built directly from `Value` +
/// `Alignment::singleton(AlignmentAtom::Bytes { length: N })` so any
/// declared length is supported (the JS path's
/// `_descriptor_N.toValue(...)` produces the same shape for arbitrary
/// `N`). The `ValueAtom::from([u8; N])` impl strips trailing zeros, so
/// we produce the same wire bytes by mirroring that strip rule on the
/// raw vec.
pub fn encode_bytes(length: u32, value: &Value) -> Result<AlignedValue> {
    let owned: Vec<u8>;
    let bytes: &[u8] = if let Some(b) = value.as_bytes() {
        b
    } else if let Some(s) = value.as_str() {
        let trimmed = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s);
        owned = hex::decode(trimmed).map_err(|e| {
            IrDriverError::TypeMismatch(format!(
                "Bytes<{length}> string is not valid hex: {s:?} ({e})"
            ))
        })?;
        owned.as_slice()
    } else {
        return Err(IrDriverError::TypeMismatch(format!(
            "expected Bytes for Bytes<{length}>, got {value}"
        )));
    };
    if bytes.len() != length as usize {
        return Err(IrDriverError::TypeMismatch(format!(
            "Bytes<{length}> received {} bytes",
            bytes.len()
        )));
    }
    bytes_aligned_value(length, bytes)
}

/// Build a `Bytes<length>`-shaped `AlignedValue` from a length-N byte
/// slice. Mirrors `ValueAtom::from([u8; N])`'s trailing-zero strip
/// (`base-crypto/src/fab/conversions.rs:272-279`).
fn bytes_aligned_value(length: u32, bytes: &[u8]) -> Result<AlignedValue> {
    use moonproof_ledger::base_crypto::fab::{
        Alignment, AlignmentAtom, Value as FabValue, ValueAtom,
    };
    let mut atom_bytes = bytes.to_vec();
    while atom_bytes.last() == Some(&0) {
        atom_bytes.pop();
    }
    let value = FabValue(vec![ValueAtom(atom_bytes)]);
    let alignment = Alignment::singleton(AlignmentAtom::Bytes { length });
    AlignedValue::new(value, alignment).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "Bytes<{length}> AlignedValue construction failed (alignment/value mismatch)"
        ))
    })
}

/// Encode a boolean literal.
pub fn encode_bool(value: &Value) -> Result<AlignedValue> {
    let b = value
        .as_bool()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("expected bool, got {value}")))?;
    Ok(AlignedValue::from(b))
}

/// Decode an `AlignedValue` to a JSON value typed by `descriptor` —
/// the inverse of [`encode_literal`]. Used both to decode circuit
/// arguments back into JSON-shaped local bindings and to surface
/// popeq read results (Cell.read, Map.lookup, etc.) inside the
/// interpreter.
///
/// The `atoms` cursor advances by however many `ValueAtom`s the
/// descriptor consumes — primitives consume 1, structs consume the
/// sum of their field consumption.
pub fn decode_aligned_value(
    descriptor: &TypeDescriptor,
    atoms: &[moonproof_ledger::base_crypto::fab::ValueAtom],
    cursor: &mut usize,
) -> Result<Value> {
    match descriptor {
        TypeDescriptor::Boolean => {
            let atom = consume(atoms, cursor, descriptor)?;
            let n = u8::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("bool atom decode: {e:?}")))?;
            Ok(Value::Bool(n != 0))
        }
        TypeDescriptor::Uint { maxval, .. } => {
            let atom = consume(atoms, cursor, descriptor)?;
            decode_uint(maxval, atom)
        }
        TypeDescriptor::Counter => {
            let atom = consume(atoms, cursor, descriptor)?;
            let n = u64::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("counter→u64 decode: {e:?}")))?;
            Ok(Value::Int(i128::from(n)))
        }
        TypeDescriptor::Bytes { length } => {
            let atom = consume(atoms, cursor, descriptor)?;
            // ValueAtom strips trailing zeros — re-pad to declared N
            // before returning the byte-honest `Bytes` variant.
            let mut buf = atom.0.clone();
            buf.resize(*length as usize, 0);
            Ok(Value::Bytes(buf))
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            decode_aligned_value(of, atoms, cursor)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = std::collections::BTreeMap::<String, Value>::new();
            for field in elements {
                let v = decode_aligned_value(&field.field_type, atoms, cursor)?;
                obj.insert(field.name.clone(), v);
            }
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                return Ok(Value::Array(Vec::new()));
            }
            let mut arr = Vec::with_capacity(types.len());
            for t in types {
                arr.push(decode_aligned_value(t, atoms, cursor)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Vector { elt_type, length } => {
            let mut arr = Vec::with_capacity(*length as usize);
            for _ in 0..*length {
                arr.push(decode_aligned_value(elt_type, atoms, cursor)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Enum { elements, name } => {
            let atom = consume(atoms, cursor, descriptor)?;
            decode_enum(name, elements, atom)
        }
        TypeDescriptor::Opaque { ts_type } => decode_opaque(ts_type, descriptor, atoms, cursor),
        TypeDescriptor::Field | TypeDescriptor::JubjubScalar => {
            let atom = consume(atoms, cursor, descriptor)?;
            // 32-byte LE repr (BLS scalar Fr). ValueAtom strips
            // trailing zeros — re-pad to 32 before emitting.
            let mut buf = atom.0.clone();
            buf.resize(32, 0);
            Ok(Value::Bytes(buf))
        }
        // A foreign field element spans two atoms and is stored rotated;
        // `decode_foreign_field` undoes both.
        TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => decode_foreign_field(descriptor, atoms, cursor),
        TypeDescriptor::JubjubPoint
        | TypeDescriptor::Curve25519Point
        | TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point => decode_point(descriptor, atoms, cursor),
        TypeDescriptor::Contract { .. } => {
            decode_aligned_value(&TypeDescriptor::contract_address(), atoms, cursor)
        }
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Unknown => Err(IrDriverError::unimplemented(format!(
            "decode_aligned_value for descriptor {descriptor:?}"
        ))),
    }
}

fn decode_uint(
    maxval: &moonproof_runtime_ir::ir::IntLit,
    atom: &moonproof_ledger::base_crypto::fab::ValueAtom,
) -> Result<Value> {
    let max = maxval
        .as_u128()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("Uint maxval out of u128: {maxval}")))?;
    let n: u128 = if max <= u128::from(u8::MAX) {
        u128::from(
            u8::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("uint→u8 decode: {e:?}")))?,
        )
    } else if max <= u128::from(u16::MAX) {
        u128::from(
            u16::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("uint→u16 decode: {e:?}")))?,
        )
    } else if max <= u128::from(u32::MAX) {
        u128::from(
            u32::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("uint→u32 decode: {e:?}")))?,
        )
    } else if max <= u128::from(u64::MAX) {
        u128::from(
            u64::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("uint→u64 decode: {e:?}")))?,
        )
    } else {
        u128::try_from(atom)
            .map_err(|e| IrDriverError::TypeMismatch(format!("uint→u128 decode: {e:?}")))?
    };
    match u64::try_from(n) {
        Ok(n) => Ok(Value::Int(i128::from(n))),
        Err(_) => Ok(Value::String(n.to_string())),
    }
}

fn decode_enum(
    name: &str,
    elements: &[String],
    atom: &moonproof_ledger::base_crypto::fab::ValueAtom,
) -> Result<Value> {
    let idx = u8::try_from(atom)
        .map_err(|e| IrDriverError::TypeMismatch(format!("enum→u8 decode: {e:?}")))?;
    elements
        .get(usize::from(idx))
        .map(|s| Value::String(s.clone()))
        .ok_or_else(|| {
            IrDriverError::TypeMismatch(format!(
                "enum {name}: index {idx} out of range (variants: {elements:?})"
            ))
        })
}

fn decode_foreign_field(
    descriptor: &TypeDescriptor,
    atoms: &[moonproof_ledger::base_crypto::fab::ValueAtom],
    cursor: &mut usize,
) -> Result<Value> {
    let field_type = FieldType::of_descriptor(descriptor).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("{descriptor:?} is not a foreign field"))
    })?;
    let low = consume(atoms, cursor, descriptor)?.clone();
    let high = consume(atoms, cursor, descriptor)?.clone();
    let v =
        super::curve::decode_foreign_field(field_type, &low, &high, &format!("{field_type:?}"))?;
    Ok(Value::Bytes(v.to_le_bytes().to_vec()))
}

fn decode_opaque(
    ts_type: &str,
    descriptor: &TypeDescriptor,
    atoms: &[moonproof_ledger::base_crypto::fab::ValueAtom],
    cursor: &mut usize,
) -> Result<Value> {
    match ts_type {
        "string" => {
            let atom = consume(atoms, cursor, descriptor)?;
            let s = std::str::from_utf8(&atom.0).map_err(|e| {
                IrDriverError::TypeMismatch(format!("Opaque<string> not valid UTF-8: {e}"))
            })?;
            Ok(Value::String(s.to_owned()))
        }
        "Uint8Array" => {
            // Raw byte buffer — byte-honest. No length declared,
            // so atom bytes are returned verbatim (no padding).
            let atom = consume(atoms, cursor, descriptor)?;
            Ok(Value::Bytes(atom.0.clone()))
        }
        // `Opaque<'JubjubPoint'>` consumes two consecutive Field atoms and
        // reassembles them into `Object { x: Bytes, y: Bytes }`. Mirrors
        // upstream `CompactTypeJubjubPoint.fromValue`.
        "JubjubPoint" => {
            let x_atom = consume(atoms, cursor, descriptor)?;
            let y_atom = consume(atoms, cursor, descriptor)?;
            let mut x_buf = x_atom.0.clone();
            x_buf.resize(32, 0);
            let mut y_buf = y_atom.0.clone();
            y_buf.resize(32, 0);
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), Value::Bytes(x_buf));
            obj.insert("y".to_owned(), Value::Bytes(y_buf));
            Ok(Value::Object(obj))
        }
        other => Err(IrDriverError::unimplemented(format!(
            "decode_aligned_value Opaque<{other}>"
        ))),
    }
}

fn decode_point(
    descriptor: &TypeDescriptor,
    atoms: &[moonproof_ledger::base_crypto::fab::ValueAtom],
    cursor: &mut usize,
) -> Result<Value> {
    match descriptor {
        TypeDescriptor::JubjubPoint => {
            let x = decode_aligned_value(&TypeDescriptor::Field, atoms, cursor)?;
            let y = decode_aligned_value(&TypeDescriptor::Field, atoms, cursor)?;
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), x);
            obj.insert("y".to_owned(), y);
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Curve25519Point => {
            let x = decode_aligned_value(&TypeDescriptor::Curve25519Base, atoms, cursor)?;
            let y = decode_aligned_value(&TypeDescriptor::Curve25519Base, atoms, cursor)?;
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), x);
            obj.insert("y".to_owned(), y);
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point => {
            let base = if matches!(descriptor, TypeDescriptor::Secp256k1Point) {
                TypeDescriptor::Secp256k1Base
            } else {
                TypeDescriptor::Secp256r1Base
            };
            let x = decode_aligned_value(&base, atoms, cursor)?;
            let y = decode_aligned_value(&base, atoms, cursor)?;
            let flag = consume(atoms, cursor, descriptor)?;
            let identity = u8::try_from(flag).map_err(|e| {
                IrDriverError::TypeMismatch(format!("{descriptor:?} identity decode: {e:?}"))
            })? != 0;
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("x".to_owned(), x);
            obj.insert("y".to_owned(), y);
            obj.insert("identity".to_owned(), Value::Bool(identity));
            Ok(Value::Object(obj))
        }
        _ => Err(IrDriverError::TypeMismatch(format!(
            "{descriptor:?} is not a curve point"
        ))),
    }
}

fn consume<'a>(
    atoms: &'a [moonproof_ledger::base_crypto::fab::ValueAtom],
    cursor: &mut usize,
    descriptor: &TypeDescriptor,
) -> Result<&'a moonproof_ledger::base_crypto::fab::ValueAtom> {
    let atom = atoms.get(*cursor).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "AlignedValue ran out of atoms decoding {descriptor:?} (cursor={}, atoms={})",
            *cursor,
            atoms.len()
        ))
    })?;
    *cursor += 1;
    Ok(atom)
}

/// Convenience wrapper: decode a complete `AlignedValue` against a
/// descriptor and verify exact atom count.
pub fn decode_aligned_value_full(
    descriptor: &TypeDescriptor,
    av: &moonproof_ledger::base_crypto::fab::AlignedValue,
) -> Result<Value> {
    let mut cursor = 0;
    let v = decode_aligned_value(descriptor, &av.value.0, &mut cursor)?;
    if cursor != av.value.0.len() {
        return Err(IrDriverError::TypeMismatch(format!(
            "AlignedValue had {} atoms but descriptor consumed {cursor}",
            av.value.0.len()
        )));
    }
    Ok(v)
}

/// Decode a JSON value as `u128`. Accepts unsigned numbers and
/// decimal strings (matching the IR's big-int convention).
pub fn json_as_u128(value: &Value) -> Result<u128> {
    if let Some(n) = value.as_u64() {
        return Ok(u128::from(n));
    }
    if let Some(s) = value.as_str() {
        return s
            .parse()
            .map_err(|e| IrDriverError::TypeMismatch(format!("not a u128: {s} ({e})")));
    }
    Err(IrDriverError::TypeMismatch(format!(
        "expected u128-shaped value, got {value}"
    )))
}
