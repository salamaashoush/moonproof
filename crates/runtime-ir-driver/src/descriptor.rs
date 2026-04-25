//! Descriptor → AlignedValue helpers.
//!
//! The IR's `descriptors` table assigns numeric IDs to every type that
//! appears at a runtime boundary. Encoding a JSON literal into an
//! `AlignedValue` (Compact's wire-format atom) requires knowing the
//! target descriptor: a `Uint<16>` literal of `5` is one byte sequence;
//! a `Uint<64>` literal of `5` is a different one. This module is the
//! mapping from descriptor + JSON value to `AlignedValue`.

use midnight_base_crypto::fab::AlignedValue;
use moonproof_runtime_ir::ir::TypeDescriptor;
use serde_json::Value;

use crate::error::{IrDriverError, Result};

/// Convert a JSON literal to an `AlignedValue` typed by `descriptor`.
///
/// Compound shapes (`Struct`, `Tuple`, `Vector`, `Cell`) recursively
/// concat their elements' AlignedValues. `Enum` looks up the variant
/// name in the descriptor's element list and encodes the index as a
/// 1-byte aligned value (Compact's enums fit in a u8). `Counter` is
/// a u64 cell. Container types (Map, Set, List, MerkleTree,
/// HistoricMerkleTree) have no flat AlignedValue encoding — they
/// live as `StateValue::{Map,BoundedMerkleTree}` slots, not as
/// circuit-arg-shaped values.
pub fn encode_literal(descriptor: &TypeDescriptor, value: &Value) -> Result<AlignedValue> {
    match descriptor {
        TypeDescriptor::Uint { maxval, .. } => encode_uint(maxval, value),
        TypeDescriptor::Bytes { length } => encode_bytes(*length, value),
        TypeDescriptor::Boolean => encode_bool(value),
        TypeDescriptor::Alias { of, .. } => encode_literal(of, value),
        TypeDescriptor::Counter => encode_uint(
            &moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
            value,
        ),
        TypeDescriptor::Cell { of } => encode_literal(of, value),
        TypeDescriptor::Struct { elements, name } => encode_struct(name, elements, value),
        TypeDescriptor::Tuple { types } => encode_tuple(types, value),
        TypeDescriptor::Vector { elt_type, length } => encode_vector(elt_type, *length, value),
        TypeDescriptor::Enum { elements, name } => encode_enum(name, elements, value),
        TypeDescriptor::Opaque { ts_type } => encode_opaque(ts_type, value),
        TypeDescriptor::Field
        | TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(IrDriverError::unimplemented(format!(
            "encode_literal not implemented for descriptor {descriptor:?}"
        ))),
    }
}

/// Encode an `Opaque<tsType>` literal. Today supports `tsType="string"`,
/// which the JS runtime encodes as a single `ValueAtom` of UTF-8
/// bytes (alignment `Compress`). Matches
/// `CompactTypeOpaqueString.toValue` in `@midnight-ntwrk/compact-runtime`.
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
    if arr.len() as u32 != length {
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

/// Produce the wire-format zero AlignedValue for any descriptor —
/// the value `{vm: null, type: ...}` carries in IR pushdowns. Recurses
/// through compound types so a default `Either` is `(false, default
/// ZswapCoinPublicKey, default ContractAddress)`, etc.
pub fn encode_default(descriptor: &TypeDescriptor) -> Result<AlignedValue> {
    match descriptor {
        TypeDescriptor::Boolean => Ok(AlignedValue::from(false)),
        TypeDescriptor::Uint { maxval, .. } => encode_uint(maxval, &Value::Number(0.into())),
        TypeDescriptor::Counter => Ok(AlignedValue::from(0u64)),
        TypeDescriptor::Bytes { length } => {
            let zeros = "00".repeat(*length as usize);
            encode_bytes(*length, &Value::String(zeros))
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
            "string" => Ok(AlignedValue::from(Vec::<u8>::new())),
            other => Err(IrDriverError::unimplemented(format!(
                "encode_default for Opaque<{other}>"
            ))),
        },
        TypeDescriptor::Field
        | TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(IrDriverError::unimplemented(format!(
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
    if v > max {
        return Err(IrDriverError::TypeMismatch(format!(
            "value {v} exceeds Uint maxval {max}"
        )));
    }
    if max <= u128::from(u8::MAX) {
        Ok(AlignedValue::from(v as u8))
    } else if max <= u128::from(u16::MAX) {
        Ok(AlignedValue::from(v as u16))
    } else if max <= u128::from(u32::MAX) {
        Ok(AlignedValue::from(v as u32))
    } else if max <= u128::from(u64::MAX) {
        Ok(AlignedValue::from(v as u64))
    } else {
        // Use the native 128-bit encoding via the From impl, which
        // produces a 16-byte alignment.
        Ok(AlignedValue::from(v))
    }
}

/// Encode a fixed-length Bytes literal. Accepts hex-encoded strings.
/// Today supports the Bytes<32> case (the by-far-most-common in
/// OwlID's contracts — DID hashes, public-key hashes, credential root
/// hashes); other lengths surface as Unimplemented so callers know the
/// shape they need to add. Using a fixed-N array is required because
/// `AlignedValue::from(&[u8])` doesn't exist (the upstream impl is on
/// `&[u8; N]` only — `[u8]: Clone` does not hold).
pub fn encode_bytes(length: u32, value: &Value) -> Result<AlignedValue> {
    let s = value.as_str().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "expected hex string for Bytes<{length}>, got {value}"
        ))
    })?;
    let bytes = hex::decode(s).map_err(|e| {
        IrDriverError::TypeMismatch(format!("invalid hex for Bytes<{length}>: {e}"))
    })?;
    if bytes.len() != length as usize {
        return Err(IrDriverError::TypeMismatch(format!(
            "Bytes<{length}> received {} bytes",
            bytes.len()
        )));
    }
    // The upstream `Aligned` impls cover both `[u8; N]` (line 83 of
    // base-crypto/src/fab/alignments.rs) and `&[u8]` (line 89), but
    // the generic `Value::From<&T>` chain forces `T: Clone` which
    // unsized `[u8]` doesn't satisfy. Dispatch on common fixed
    // lengths (Bytes<32> covers OwlID's DID hashes / public-key
    // hashes / credential roots; Bytes<64> covers Schnorr sig
    // payloads; smaller lengths surface for completeness).
    match length {
        1 => Ok(AlignedValue::from(
            <[u8; 1]>::try_from(bytes.as_slice()).unwrap(),
        )),
        2 => Ok(AlignedValue::from(
            <[u8; 2]>::try_from(bytes.as_slice()).unwrap(),
        )),
        4 => Ok(AlignedValue::from(
            <[u8; 4]>::try_from(bytes.as_slice()).unwrap(),
        )),
        8 => Ok(AlignedValue::from(
            <[u8; 8]>::try_from(bytes.as_slice()).unwrap(),
        )),
        16 => Ok(AlignedValue::from(
            <[u8; 16]>::try_from(bytes.as_slice()).unwrap(),
        )),
        32 => Ok(AlignedValue::from(
            <[u8; 32]>::try_from(bytes.as_slice()).unwrap(),
        )),
        64 => Ok(AlignedValue::from(
            <[u8; 64]>::try_from(bytes.as_slice()).unwrap(),
        )),
        other => Err(IrDriverError::unimplemented(format!(
            "encode_bytes for Bytes<{other}> (currently 1/2/4/8/16/32/64; other widths land alongside the contracts that use them)"
        ))),
    }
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
    atoms: &[midnight_base_crypto::fab::ValueAtom],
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
            let max = maxval.as_u128().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("Uint maxval out of u128: {maxval}"))
            })?;
            let n: u128 =
                if max <= u128::from(u8::MAX) {
                    u128::from(u8::try_from(atom).map_err(|e| {
                        IrDriverError::TypeMismatch(format!("uint→u8 decode: {e:?}"))
                    })?)
                } else if max <= u128::from(u16::MAX) {
                    u128::from(u16::try_from(atom).map_err(|e| {
                        IrDriverError::TypeMismatch(format!("uint→u16 decode: {e:?}"))
                    })?)
                } else if max <= u128::from(u32::MAX) {
                    u128::from(u32::try_from(atom).map_err(|e| {
                        IrDriverError::TypeMismatch(format!("uint→u32 decode: {e:?}"))
                    })?)
                } else if max <= u128::from(u64::MAX) {
                    u128::from(u64::try_from(atom).map_err(|e| {
                        IrDriverError::TypeMismatch(format!("uint→u64 decode: {e:?}"))
                    })?)
                } else {
                    u128::try_from(atom).map_err(|e| {
                        IrDriverError::TypeMismatch(format!("uint→u128 decode: {e:?}"))
                    })?
                };
            if n <= u128::from(u64::MAX) {
                Ok(Value::Number((n as u64).into()))
            } else {
                Ok(Value::String(n.to_string()))
            }
        }
        TypeDescriptor::Counter => {
            let atom = consume(atoms, cursor, descriptor)?;
            let n = u64::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("counter→u64 decode: {e:?}")))?;
            Ok(Value::Number(n.into()))
        }
        TypeDescriptor::Bytes { length } => {
            let atom = consume(atoms, cursor, descriptor)?;
            // ValueAtom strips trailing zeros, so we re-pad to the
            // declared length before hex-encoding. The atom's raw
            // bytes are the prefix; pad with zeros to N.
            let mut buf = atom.0.clone();
            buf.resize(*length as usize, 0);
            Ok(Value::String(hex::encode(&buf)))
        }
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            decode_aligned_value(of, atoms, cursor)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = serde_json::Map::with_capacity(elements.len());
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
            let idx = u8::try_from(atom)
                .map_err(|e| IrDriverError::TypeMismatch(format!("enum→u8 decode: {e:?}")))?;
            elements
                .get(idx as usize)
                .map(|s| Value::String(s.clone()))
                .ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!(
                        "enum {name}: index {idx} out of range (variants: {elements:?})"
                    ))
                })
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => {
                let atom = consume(atoms, cursor, descriptor)?;
                let s = std::str::from_utf8(&atom.0).map_err(|e| {
                    IrDriverError::TypeMismatch(format!("Opaque<string> not valid UTF-8: {e}"))
                })?;
                Ok(Value::String(s.to_owned()))
            }
            other => Err(IrDriverError::unimplemented(format!(
                "decode_aligned_value Opaque<{other}>"
            ))),
        },
        TypeDescriptor::Field
        | TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(IrDriverError::unimplemented(format!(
            "decode_aligned_value for descriptor {descriptor:?}"
        ))),
    }
}

fn consume<'a>(
    atoms: &'a [midnight_base_crypto::fab::ValueAtom],
    cursor: &mut usize,
    descriptor: &TypeDescriptor,
) -> Result<&'a midnight_base_crypto::fab::ValueAtom> {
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
    av: &midnight_base_crypto::fab::AlignedValue,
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
