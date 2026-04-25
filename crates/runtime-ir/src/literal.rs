//! Helpers for decoding literal values out of `Expression::Literal`'s
//! `serde_json::Value`.  The IR represents literals as JSON-typed
//! values (`true`, `42`, `"deadbeef"` for bytes, `"123..."` for big
//! ints), so consumers need a small typed decoder to extract them.

use serde_json::Value;

use crate::error::{IrError, Result};

/// Decode a literal as a `bool`.
pub fn as_bool(v: &Value) -> Result<bool> {
    v.as_bool()
        .ok_or_else(|| IrError::Interp(format!("expected bool literal, got {v}")))
}

/// Decode a literal as a `u128`.  Accepts both JSON numbers (within
/// the safe-integer range) and decimal strings.
pub fn as_u128(v: &Value) -> Result<u128> {
    if let Some(n) = v.as_u64() {
        return Ok(u128::from(n));
    }
    if let Some(s) = v.as_str() {
        return s
            .parse()
            .map_err(|e| IrError::Interp(format!("not a u128: {s} ({e})")));
    }
    Err(IrError::Interp(format!("expected u128 literal, got {v}")))
}

/// Decode a literal as a hex-encoded byte string into a `Vec<u8>`.
pub fn as_bytes(v: &Value) -> Result<Vec<u8>> {
    let s = v
        .as_str()
        .ok_or_else(|| IrError::Interp(format!("expected hex string literal, got {v}")))?;
    Ok(hex::decode(s)?)
}
