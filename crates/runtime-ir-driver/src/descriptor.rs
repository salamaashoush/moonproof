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
/// Currently handles the descriptor variants used by registry-shape
/// contracts (Uint up to u128, Bytes, Boolean). Other variants
/// (Struct, Enum, Vector, Tuple) error with `Unimplemented`.
pub fn encode_literal(descriptor: &TypeDescriptor, value: &Value) -> Result<AlignedValue> {
    match descriptor {
        TypeDescriptor::Uint { maxval, .. } => encode_uint(maxval, value),
        TypeDescriptor::Bytes { length } => encode_bytes(*length, value),
        TypeDescriptor::Boolean => encode_bool(value),
        TypeDescriptor::Alias { of, .. } => encode_literal(of, value),
        TypeDescriptor::Counter
        | TypeDescriptor::Cell { .. }
        | TypeDescriptor::Field
        | TypeDescriptor::Vector { .. }
        | TypeDescriptor::Tuple { .. }
        | TypeDescriptor::Struct { .. }
        | TypeDescriptor::Enum { .. }
        | TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Opaque { .. }
        | TypeDescriptor::Contract { .. } => Err(IrDriverError::unimplemented(format!(
            "encode_literal not implemented for descriptor {descriptor:?}"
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
        IrDriverError::TypeMismatch(format!("expected hex string for Bytes<{length}>, got {value}"))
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
        1 => Ok(AlignedValue::from(<[u8; 1]>::try_from(bytes.as_slice()).unwrap())),
        2 => Ok(AlignedValue::from(<[u8; 2]>::try_from(bytes.as_slice()).unwrap())),
        4 => Ok(AlignedValue::from(<[u8; 4]>::try_from(bytes.as_slice()).unwrap())),
        8 => Ok(AlignedValue::from(<[u8; 8]>::try_from(bytes.as_slice()).unwrap())),
        16 => Ok(AlignedValue::from(<[u8; 16]>::try_from(bytes.as_slice()).unwrap())),
        32 => Ok(AlignedValue::from(<[u8; 32]>::try_from(bytes.as_slice()).unwrap())),
        64 => Ok(AlignedValue::from(<[u8; 64]>::try_from(bytes.as_slice()).unwrap())),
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
