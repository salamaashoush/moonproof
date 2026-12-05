//! Zero-copy single-pass RFC 8949 CBOR decoder for [`MoonIr`].
//!
//! Why this exists instead of `ciborium::de::from_reader`:
//! 1. `MoonIr` has six internally-tagged Serde enums (`Statement`,
//!    `Expression`, `TypeDescriptor`, `PathElement`, `StateValue`, and flattened
//!    `LedgerField`/`Storage`). Derived `#[serde(tag = "...")]` buffers every
//!    AST node and all of its descendants into `serde::__private::de::Content`
//!    at every nesting depth — causing quadratic $O(D \cdot N)$ heap
//!    allocations and double deserialization.
//! 2. `ciborium::de::from_reader` reads byte-by-byte through `std::io::Read`
//!    and allocates a fresh `String` for every map key and enum tag.
//!
//! This decoder operates directly on `&[u8]`, borrows map keys and tag strings
//! with zero allocations, peeks the tag directly (fast path when the tag key
//! is first; zero-allocation skip-scan + slice rewind otherwise), and constructs
//! every typed AST node in a single linear pass. Wire format is 100% unchanged
//! RFC 8949 CBOR.

use std::borrow::Cow;
use std::collections::BTreeMap;

use ethnum::I256;
use indexmap::IndexMap;

use crate::error::{IrError, Result};
use crate::ir::{
    AdtOpInvocation, Argument, BindingTarget, CapabilitiesMeta, CapabilityDef, CapabilityKind,
    CircuitBody, CircuitBoundsMeta, CircuitCapUsage, Constructor, ContractCircuitSig, DebugInfo,
    Expression, FieldRole, FieldType, FrontendLanguage, FrontendMeta, GovernanceSpec, IntLit,
    LedgerField, MapEntry, MoonIr, Native, PathElement, PrivacyClass, PrivacyMeta,
    SemanticTypeRole, SourceSpan, StateValue, Statement, Storage, StructField, TupleItem,
    TypeDescriptor, VmInstr, Witness, WorkflowMeta, WorkflowStepMeta,
};
use crate::value::RuntimeValue;

/// Parse a `MoonIr` directly from a CBOR byte slice.
pub(crate) fn decode_mpir_slice(bytes: &[u8]) -> Result<MoonIr> {
    let mut dec = CborSlice::new(bytes);
    decode_mpir(&mut dec)
}

#[derive(Clone, Copy)]
struct CborSlice<'a> {
    bytes: &'a [u8],
    pos: usize,
}

#[derive(Clone, Copy)]
enum Len {
    Definite(usize),
    Indefinite,
}

impl<'a> CborSlice<'a> {
    #[inline]
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    #[inline]
    fn err(&self, msg: impl Into<String>) -> IrError {
        IrError::Cbor(format!("at byte {}: {}", self.pos, msg.into()))
    }

    #[inline]
    fn peek_byte(&self) -> Result<u8> {
        self.bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| self.err("unexpected EOF"))
    }

    #[inline]
    fn read_byte(&mut self) -> Result<u8> {
        let b = self.peek_byte()?;
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    fn read_exact(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| self.err("length overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| self.err(format!("unexpected EOF reading {n} bytes")))?;
        self.pos = end;
        Ok(slice)
    }

    /// Skip any leading CBOR semantic tags (major type 6).
    #[inline]
    fn skip_tags(&mut self) -> Result<()> {
        while let Ok(b) = self.peek_byte() {
            if (b >> 5) != 6 {
                break;
            }
            self.pos += 1;
            let _ = self.read_arg_u64(b & 0x1f)?;
        }
        Ok(())
    }

    #[inline]
    fn read_arg_u64(&mut self, ai: u8) -> Result<u64> {
        match ai {
            0..=23 => Ok(u64::from(ai)),
            24 => Ok(u64::from(self.read_byte()?)),
            25 => {
                let s = self.read_exact(2)?;
                Ok(u64::from(u16::from_be_bytes([s[0], s[1]])))
            }
            26 => {
                let s = self.read_exact(4)?;
                Ok(u64::from(u32::from_be_bytes([s[0], s[1], s[2], s[3]])))
            }
            27 => {
                let s = self.read_exact(8)?;
                Ok(u64::from_be_bytes([
                    s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
                ]))
            }
            other => Err(self.err(format!("invalid CBOR additional info {other}"))),
        }
    }

    #[inline]
    fn read_arg_usize(&mut self, ai: u8) -> Result<usize> {
        let n = self.read_arg_u64(ai)?;
        usize::try_from(n).map_err(|_| self.err(format!("length {n} exceeds usize")))
    }

    #[inline]
    fn consume_null(&mut self) -> Result<bool> {
        self.skip_tags()?;
        let b = self.peek_byte()?;
        if b == 0xf6 || b == 0xf7 {
            self.pos += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    #[inline]
    fn read_bool(&mut self) -> Result<bool> {
        self.skip_tags()?;
        match self.read_byte()? {
            0xf4 => Ok(false),
            0xf5 => Ok(true),
            other => Err(self.err(format!("expected bool, got 0x{other:02x}"))),
        }
    }

    #[inline]
    fn read_u64(&mut self) -> Result<u64> {
        self.skip_tags()?;
        let b = self.read_byte()?;
        if (b >> 5) != 0 {
            return Err(self.err(format!("expected unsigned int, got major {}", b >> 5)));
        }
        self.read_arg_u64(b & 0x1f)
    }

    #[inline]
    fn read_u32(&mut self) -> Result<u32> {
        let v = self.read_u64()?;
        u32::try_from(v).map_err(|_| self.err(format!("integer {v} exceeds u32")))
    }

    #[inline]
    fn read_u16(&mut self) -> Result<u16> {
        let v = self.read_u64()?;
        u16::try_from(v).map_err(|_| self.err(format!("integer {v} exceeds u16")))
    }

    #[inline]
    fn read_u8(&mut self) -> Result<u8> {
        let v = self.read_u64()?;
        u8::try_from(v).map_err(|_| self.err(format!("integer {v} exceeds u8")))
    }

    /// Skip any leading CBOR semantic tags (major type 6), stopping when a
    /// bignum tag is encountered (tag 2 = positive, tag 3 = negative).
    /// Returns `Ok(Some(false))` for tag 2, `Ok(Some(true))` for tag 3, or
    /// `Ok(None)` when the next item is not a bignum tag.
    #[inline]
    fn consume_bignum_tag(&mut self) -> Result<Option<bool>> {
        while let Ok(b) = self.peek_byte() {
            if (b >> 5) != 6 {
                break;
            }
            self.pos += 1;
            let tag = self.read_arg_u64(b & 0x1f)?;
            match tag {
                2 => return Ok(Some(false)),
                3 => return Ok(Some(true)),
                _ => {}
            }
        }
        Ok(None)
    }

    /// Decode the big-endian byte string payload of a CBOR bignum tag
    /// (tag 2 when `negative == false`, tag 3 `-1 - n` when `negative == true`)
    /// into a checked `i128`.
    fn read_bignum_i128(&mut self, negative: bool) -> Result<i128> {
        let raw = self.read_bytes()?;
        let first_nz = raw.iter().position(|&b| b != 0).unwrap_or(raw.len());
        let trimmed = &raw[first_nz..];
        if trimmed.len() > 16 {
            return Err(self.err(format!(
                "CBOR {} bignum ({} bytes) exceeds i128 range",
                if negative { "negative" } else { "positive" },
                trimmed.len()
            )));
        }
        let mut buf = [0u8; 16];
        buf[16 - trimmed.len()..].copy_from_slice(trimmed);
        let mag = u128::from_be_bytes(buf);
        let signed = i128::try_from(mag).map_err(|_| {
            self.err(format!(
                "CBOR {} bignum {mag} exceeds i128 range",
                if negative { "negative" } else { "positive" }
            ))
        })?;
        Ok(if negative { -1 - signed } else { signed })
    }

    #[inline]
    fn read_i128(&mut self) -> Result<i128> {
        if let Some(negative) = self.consume_bignum_tag()? {
            return self.read_bignum_i128(negative);
        }
        let b = self.read_byte()?;
        let major = b >> 5;
        let ai = b & 0x1f;
        match major {
            0 => Ok(i128::from(self.read_arg_u64(ai)?)),
            1 => Ok(-1 - i128::from(self.read_arg_u64(ai)?)),
            _ => Err(self.err(format!("expected integer, got major {major}"))),
        }
    }

    #[inline]
    fn read_str(&mut self) -> Result<Cow<'a, str>> {
        self.skip_tags()?;
        let b = self.read_byte()?;
        if (b >> 5) != 3 {
            return Err(self.err(format!("expected text string, got major {}", b >> 5)));
        }
        let ai = b & 0x1f;
        if ai == 31 {
            let mut out = String::new();
            loop {
                if self.peek_byte()? == 0xff {
                    self.pos += 1;
                    return Ok(Cow::Owned(out));
                }
                let cb = self.read_byte()?;
                if (cb >> 5) != 3 || (cb & 0x1f) == 31 {
                    return Err(self.err("invalid indefinite text string chunk"));
                }
                let n = self.read_arg_usize(cb & 0x1f)?;
                let chunk = self.read_exact(n)?;
                let s = std::str::from_utf8(chunk)
                    .map_err(|e| self.err(format!("invalid utf-8: {e}")))?;
                out.push_str(s);
            }
        }
        let n = self.read_arg_usize(ai)?;
        let raw = self.read_exact(n)?;
        let s = std::str::from_utf8(raw).map_err(|e| self.err(format!("invalid utf-8: {e}")))?;
        Ok(Cow::Borrowed(s))
    }

    #[inline]
    fn read_string(&mut self) -> Result<String> {
        Ok(self.read_str()?.into_owned())
    }

    #[inline]
    fn read_bytes(&mut self) -> Result<Vec<u8>> {
        self.skip_tags()?;
        let b = self.read_byte()?;
        if (b >> 5) != 2 {
            return Err(self.err(format!("expected byte string, got major {}", b >> 5)));
        }
        let ai = b & 0x1f;
        if ai == 31 {
            let mut out = Vec::new();
            loop {
                if self.peek_byte()? == 0xff {
                    self.pos += 1;
                    return Ok(out);
                }
                let cb = self.read_byte()?;
                if (cb >> 5) != 2 || (cb & 0x1f) == 31 {
                    return Err(self.err("invalid indefinite byte string chunk"));
                }
                let n = self.read_arg_usize(cb & 0x1f)?;
                out.extend_from_slice(self.read_exact(n)?);
            }
        }
        let n = self.read_arg_usize(ai)?;
        Ok(self.read_exact(n)?.to_vec())
    }

    #[inline]
    fn read_array_len(&mut self) -> Result<Len> {
        self.skip_tags()?;
        let b = self.read_byte()?;
        if (b >> 5) != 4 {
            return Err(self.err(format!("expected array, got major {}", b >> 5)));
        }
        let ai = b & 0x1f;
        if ai == 31 {
            Ok(Len::Indefinite)
        } else {
            Ok(Len::Definite(self.read_arg_usize(ai)?))
        }
    }

    #[inline]
    fn read_map_len(&mut self) -> Result<Len> {
        self.skip_tags()?;
        let b = self.read_byte()?;
        if (b >> 5) != 5 {
            return Err(self.err(format!("expected map, got major {}", b >> 5)));
        }
        let ai = b & 0x1f;
        if ai == 31 {
            Ok(Len::Indefinite)
        } else {
            Ok(Len::Definite(self.read_arg_usize(ai)?))
        }
    }

    #[inline]
    fn read_vec<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        match self.read_array_len()? {
            Len::Definite(n) => {
                // Cap initial pre-allocation against corrupted lengths.
                let mut out = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    out.push(f(self)?);
                }
                Ok(out)
            }
            Len::Indefinite => {
                let mut out = Vec::new();
                while self.peek_byte()? != 0xff {
                    out.push(f(self)?);
                }
                self.pos += 1;
                Ok(out)
            }
        }
    }

    #[inline]
    fn read_opt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        if self.consume_null()? {
            Ok(None)
        } else {
            f(self).map(Some)
        }
    }

    /// Iterate every `(key, self)` in a CBOR map whose header has already been
    /// consumed.
    #[inline]
    fn visit_map_entries(
        &mut self,
        len: Len,
        mut f: impl FnMut(&str, &mut Self) -> Result<()>,
    ) -> Result<()> {
        match len {
            Len::Definite(n) => {
                for _ in 0..n {
                    let key = self.read_str()?;
                    f(key.as_ref(), self)?;
                }
            }
            Len::Indefinite => {
                while self.peek_byte()? != 0xff {
                    let key = self.read_str()?;
                    f(key.as_ref(), self)?;
                }
                self.pos += 1;
            }
        }
        Ok(())
    }

    #[inline]
    fn visit_map(&mut self, f: impl FnMut(&str, &mut Self) -> Result<()>) -> Result<()> {
        let len = self.read_map_len()?;
        self.visit_map_entries(len, f)
    }

    /// Consume a tagged CBOR map header and determine its tag value with zero
    /// `serde::Content` buffering.
    ///
    /// Fast path (tag key is first in the map): consumes the tag entry in place
    /// and returns `(remaining_len, tag)` with zero rewinds.
    /// Fallback path (tag key appears later): scans keys via zero-allocation
    /// `skip_value`, captures the tag, and rewinds to the first entry so the
    /// caller parses every remaining field in one linear pass.
    fn begin_tagged_map(&mut self, tag_key: &str) -> Result<(Len, Cow<'a, str>)> {
        let len = self.read_map_len()?;
        let entries_start = self.pos;
        match len {
            Len::Definite(0) => Err(self.err(format!("empty map missing tag '{tag_key}'"))),
            Len::Definite(n) => {
                let first_key = self.read_str()?;
                if first_key.as_ref() == tag_key {
                    let tag = self.read_str()?;
                    return Ok((Len::Definite(n - 1), tag));
                }
                self.skip_value()?;
                for _ in 1..n {
                    let k = self.read_str()?;
                    if k.as_ref() == tag_key {
                        let tag = self.read_str()?;
                        self.pos = entries_start;
                        return Ok((Len::Definite(n), tag));
                    }
                    self.skip_value()?;
                }
                Err(self.err(format!("map missing tag '{tag_key}'")))
            }
            Len::Indefinite => {
                if self.peek_byte()? == 0xff {
                    return Err(self.err(format!("empty map missing tag '{tag_key}'")));
                }
                let first_key = self.read_str()?;
                if first_key.as_ref() == tag_key {
                    let tag = self.read_str()?;
                    return Ok((Len::Indefinite, tag));
                }
                self.skip_value()?;
                while self.peek_byte()? != 0xff {
                    let k = self.read_str()?;
                    if k.as_ref() == tag_key {
                        let tag = self.read_str()?;
                        self.pos = entries_start;
                        return Ok((Len::Indefinite, tag));
                    }
                    self.skip_value()?;
                }
                Err(self.err(format!("map missing tag '{tag_key}'")))
            }
        }
    }

    /// Skip any complete CBOR data item with zero heap allocations.
    fn skip_value(&mut self) -> Result<()> {
        let b = self.read_byte()?;
        let major = b >> 5;
        let ai = b & 0x1f;
        match major {
            0 | 1 => {
                let _ = self.read_arg_u64(ai)?;
                Ok(())
            }
            2 | 3 => {
                if ai == 31 {
                    while self.peek_byte()? != 0xff {
                        self.skip_value()?;
                    }
                    self.pos += 1;
                    Ok(())
                } else {
                    let n = self.read_arg_usize(ai)?;
                    let _ = self.read_exact(n)?;
                    Ok(())
                }
            }
            4 => {
                if ai == 31 {
                    while self.peek_byte()? != 0xff {
                        self.skip_value()?;
                    }
                    self.pos += 1;
                } else {
                    let n = self.read_arg_usize(ai)?;
                    for _ in 0..n {
                        self.skip_value()?;
                    }
                }
                Ok(())
            }
            5 => {
                if ai == 31 {
                    while self.peek_byte()? != 0xff {
                        self.skip_value()?;
                        self.skip_value()?;
                    }
                    self.pos += 1;
                } else {
                    let n = self.read_arg_usize(ai)?;
                    for _ in 0..n {
                        self.skip_value()?;
                        self.skip_value()?;
                    }
                }
                Ok(())
            }
            6 => {
                let _ = self.read_arg_u64(ai)?;
                self.skip_value()
            }
            7 => match ai {
                0..=23 => Ok(()),
                24 => {
                    let _ = self.read_byte()?;
                    Ok(())
                }
                25 => {
                    let _ = self.read_exact(2)?;
                    Ok(())
                }
                26 => {
                    let _ = self.read_exact(4)?;
                    Ok(())
                }
                27 => {
                    let _ = self.read_exact(8)?;
                    Ok(())
                }
                _ => Err(self.err(format!("invalid simple/float ai {ai}"))),
            },
            _ => unreachable!(),
        }
    }

    fn read_int_lit(&mut self) -> Result<IntLit> {
        self.skip_tags()?;
        let b = self.peek_byte()?;
        match b >> 5 {
            0 => {
                self.pos += 1;
                let v = self.read_arg_u64(b & 0x1f)?;
                Ok(IntLit(I256::from(v)))
            }
            1 => {
                self.pos += 1;
                let v = self.read_arg_u64(b & 0x1f)?;
                Ok(IntLit(-I256::ONE - I256::from(v)))
            }
            3 => {
                let s = self.read_str()?;
                s.parse::<I256>()
                    .map(IntLit)
                    .map_err(|e| self.err(format!("invalid integer literal '{s}': {e}")))
            }
            other => Err(self.err(format!(
                "expected IntLit (int or string), got major {other}"
            ))),
        }
    }

    fn read_runtime_value(&mut self) -> Result<RuntimeValue> {
        if let Some(negative) = self.consume_bignum_tag()? {
            return Ok(RuntimeValue::Int(self.read_bignum_i128(negative)?));
        }
        let b = self.peek_byte()?;
        let major = b >> 5;
        let ai = b & 0x1f;
        match major {
            0 => {
                self.pos += 1;
                Ok(RuntimeValue::Int(i128::from(self.read_arg_u64(ai)?)))
            }
            1 => {
                self.pos += 1;
                Ok(RuntimeValue::Int(-1 - i128::from(self.read_arg_u64(ai)?)))
            }
            2 => Ok(RuntimeValue::Bytes(self.read_bytes()?)),
            3 => Ok(RuntimeValue::String(self.read_string()?)),
            4 => Ok(RuntimeValue::Array(
                self.read_vec(Self::read_runtime_value)?,
            )),
            5 => {
                let mut map = BTreeMap::new();
                self.visit_map(|k, d| {
                    let v = d.read_runtime_value()?;
                    map.insert(k.to_owned(), v);
                    Ok(())
                })?;
                Ok(RuntimeValue::Object(map))
            }
            7 => {
                self.pos += 1;
                match ai {
                    20 => Ok(RuntimeValue::Bool(false)),
                    21 => Ok(RuntimeValue::Bool(true)),
                    22 | 23 => Ok(RuntimeValue::Null),
                    25 => {
                        let s = self.read_exact(2)?;
                        let f = decode_f16(u16::from_be_bytes([s[0], s[1]]));
                        Ok(RuntimeValue::String(format!("{f}")))
                    }
                    26 => {
                        let s = self.read_exact(4)?;
                        let f = f32::from_be_bytes([s[0], s[1], s[2], s[3]]);
                        Ok(RuntimeValue::String(format!("{f}")))
                    }
                    27 => {
                        let s = self.read_exact(8)?;
                        let f =
                            f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
                        Ok(RuntimeValue::String(format!("{f}")))
                    }
                    other => Err(self.err(format!("unsupported CBOR simple value {other}"))),
                }
            }
            _ => unreachable!(),
        }
    }
}

/// Minimal IEEE 754 binary16 -> f64 converter (matches `ciborium` float handling).
fn decode_f16(bits: u16) -> f64 {
    let sign = if (bits & 0x8000) != 0 { -1.0_f64 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let mant = f64::from(bits & 0x03ff);
    match exp {
        0 => sign * mant * (2.0_f64).powi(-24),
        31 => {
            if mant == 0.0 {
                sign * f64::INFINITY
            } else {
                f64::NAN
            }
        }
        _ => sign * (1.0 + mant / 1024.0) * (2.0_f64).powi(exp - 15),
    }
}

#[inline]
fn missing<T>(ctx: &str, field: &str) -> Result<T> {
    Err(IrError::Cbor(format!("{ctx}: missing field '{field}'")))
}

// ===========================================================================
// Typed IR decoders
// ===========================================================================

fn decode_mpir(d: &mut CborSlice<'_>) -> Result<MoonIr> {
    let mut schema_version = None;
    let mut compiler_version = None;
    let mut language_version = None;
    let mut runtime_version = None;
    let mut contracts = Vec::new();
    let mut ledger = Vec::new();
    let mut witnesses = Vec::new();
    let mut natives = Vec::new();
    let mut circuits = Vec::new();
    let mut descriptors = IndexMap::new();
    let mut constructor = None;
    let mut external_contracts = Vec::new();
    let mut pure_circuits = Vec::new();
    let mut frontend = None;
    let mut debug_info = None;
    let mut capabilities = None;
    let mut workflows = Vec::new();
    let mut privacy = None;
    let mut type_roles = IndexMap::new();

    d.visit_map(|k, d| {
        match k {
            "schema-version" => schema_version = Some(d.read_u32()?),
            "compiler-version" => compiler_version = Some(d.read_string()?),
            "language-version" => language_version = Some(d.read_string()?),
            "runtime-version" => runtime_version = Some(d.read_string()?),
            "contracts" => contracts = d.read_vec(decode_type_descriptor)?,
            "ledger" => ledger = d.read_vec(decode_ledger_field)?,
            "witnesses" => witnesses = d.read_vec(decode_witness)?,
            "natives" => natives = d.read_vec(decode_native)?,
            "circuits" => circuits = d.read_vec(decode_circuit_body)?,
            "descriptors" => {
                let len = d.read_map_len()?;
                if let Len::Definite(n) = len {
                    descriptors.reserve(n.min(4096));
                }
                d.visit_map_entries(len, |dk, d| {
                    let td = decode_type_descriptor(d)?;
                    descriptors.insert(dk.to_owned(), td);
                    Ok(())
                })?;
            }
            "constructor" => constructor = Some(decode_constructor(d)?),
            "external-contracts" => {
                external_contracts = d.read_vec(CborSlice::read_runtime_value)?;
            }
            "pure-circuits" => pure_circuits = d.read_vec(CborSlice::read_runtime_value)?,
            "frontend" => frontend = d.read_opt(decode_frontend_meta)?,
            "debug-info" => debug_info = d.read_opt(decode_debug_info)?,
            "capabilities" => capabilities = d.read_opt(decode_capabilities_meta)?,
            "workflows" => {
                workflows = d
                    .read_opt(|d| d.read_vec(decode_workflow_meta))?
                    .unwrap_or_default();
            }
            "privacy" => privacy = d.read_opt(decode_privacy_meta)?,
            "type-roles" => {
                type_roles = d.read_opt(decode_type_roles_map)?.unwrap_or_default();
            }
            _ => d.skip_value()?,
        }
        Ok(())
    })?;

    Ok(MoonIr {
        schema_version: schema_version.map_or_else(|| missing("MoonIr", "schema-version"), Ok)?,
        compiler_version: compiler_version
            .map_or_else(|| missing("MoonIr", "compiler-version"), Ok)?,
        language_version: language_version
            .map_or_else(|| missing("MoonIr", "language-version"), Ok)?,
        runtime_version: runtime_version
            .map_or_else(|| missing("MoonIr", "runtime-version"), Ok)?,
        contracts,
        ledger,
        witnesses,
        natives,
        circuits,
        descriptors,
        constructor: constructor.map_or_else(|| missing("MoonIr", "constructor"), Ok)?,
        external_contracts,
        pure_circuits,
        frontend,
        debug_info,
        capabilities,
        workflows,
        privacy,
        type_roles,
    })
}

fn decode_type_roles_map(d: &mut CborSlice<'_>) -> Result<IndexMap<String, SemanticTypeRole>> {
    let mut map = IndexMap::new();
    let len = d.read_map_len()?;
    if let Len::Definite(n) = len {
        map.reserve(n.min(4096));
    }
    d.visit_map_entries(len, |rk, d| {
        let role = decode_semantic_type_role(d)?;
        map.insert(rk.to_owned(), role);
        Ok(())
    })?;
    Ok(map)
}

fn decode_string_map(d: &mut CborSlice<'_>) -> Result<IndexMap<String, String>> {
    let mut map = IndexMap::new();
    let len = d.read_map_len()?;
    if let Len::Definite(n) = len {
        map.reserve(n.min(4096));
    }
    d.visit_map_entries(len, |k, d| {
        let v = d.read_string()?;
        map.insert(k.to_owned(), v);
        Ok(())
    })?;
    Ok(map)
}

fn decode_frontend_language(d: &mut CborSlice<'_>) -> Result<FrontendLanguage> {
    d.skip_tags()?;
    let major = d.peek_byte()? >> 5;
    match major {
        3 => {
            let s = d.read_str()?;
            match s.as_ref() {
                "compact" => Ok(FrontendLanguage::Compact),
                "pact5" => Ok(FrontendLanguage::Pact5),
                other => Err(d.err(format!("unknown FrontendLanguage '{other}'"))),
            }
        }
        5 => {
            let mut custom = None;
            d.visit_map(|k, d| {
                if k == "custom" {
                    custom = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(FrontendLanguage::Custom(custom.map_or_else(
                || missing("FrontendLanguage::Custom", "custom"),
                Ok,
            )?))
        }
        other => Err(d.err(format!(
            "expected FrontendLanguage (string or map), got major {other}"
        ))),
    }
}

fn decode_frontend_meta(d: &mut CborSlice<'_>) -> Result<FrontendMeta> {
    let mut language = None;
    let mut frontend_version = None;
    let mut source_module = None;
    let mut source_hash = None;
    let mut metadata = IndexMap::new();
    d.visit_map(|k, d| {
        match k {
            "language" => language = Some(decode_frontend_language(d)?),
            "frontend-version" => frontend_version = Some(d.read_string()?),
            "source-module" => source_module = d.read_opt(CborSlice::read_string)?,
            "source-hash" => source_hash = d.read_opt(CborSlice::read_string)?,
            "metadata" => metadata = decode_string_map(d)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(FrontendMeta {
        language: language.map_or_else(|| missing("FrontendMeta", "language"), Ok)?,
        frontend_version: frontend_version
            .map_or_else(|| missing("FrontendMeta", "frontend-version"), Ok)?,
        source_module,
        source_hash,
        metadata,
    })
}

fn decode_source_span(d: &mut CborSlice<'_>) -> Result<SourceSpan> {
    let mut file = None;
    let mut start_line = None;
    let mut start_col = None;
    let mut end_line = None;
    let mut end_col = None;
    d.visit_map(|k, d| {
        match k {
            "file" => file = d.read_opt(CborSlice::read_string)?,
            "start-line" => start_line = Some(d.read_u32()?),
            "start-col" => start_col = Some(d.read_u32()?),
            "end-line" => end_line = Some(d.read_u32()?),
            "end-col" => end_col = Some(d.read_u32()?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(SourceSpan {
        file,
        start_line: start_line.map_or_else(|| missing("SourceSpan", "start-line"), Ok)?,
        start_col: start_col.map_or_else(|| missing("SourceSpan", "start-col"), Ok)?,
        end_line: end_line.map_or_else(|| missing("SourceSpan", "end-line"), Ok)?,
        end_col: end_col.map_or_else(|| missing("SourceSpan", "end-col"), Ok)?,
    })
}

fn decode_span_map(d: &mut CborSlice<'_>) -> Result<IndexMap<String, SourceSpan>> {
    let mut map = IndexMap::new();
    let len = d.read_map_len()?;
    if let Len::Definite(n) = len {
        map.reserve(n.min(4096));
    }
    d.visit_map_entries(len, |k, d| {
        let span = decode_source_span(d)?;
        map.insert(k.to_owned(), span);
        Ok(())
    })?;
    Ok(map)
}

fn decode_debug_info(d: &mut CborSlice<'_>) -> Result<DebugInfo> {
    let mut sources = Vec::new();
    let mut circuit_spans = IndexMap::new();
    let mut field_spans = IndexMap::new();
    let mut return_spans = IndexMap::new();
    d.visit_map(|k, d| {
        match k {
            "sources" => sources = d.read_vec(CborSlice::read_string)?,
            "circuit-spans" => circuit_spans = decode_span_map(d)?,
            "field-spans" => field_spans = decode_span_map(d)?,
            "return-spans" => return_spans = decode_span_map(d)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(DebugInfo {
        sources,
        circuit_spans,
        field_spans,
        return_spans,
    })
}

fn decode_governance_spec(d: &mut CborSlice<'_>) -> Result<GovernanceSpec> {
    let (len, tag) = d.begin_tagged_map("kind")?;
    match tag.as_ref() {
        "keyset" => {
            let mut name = None;
            d.visit_map_entries(len, |k, d| {
                if k == "name" {
                    name = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(GovernanceSpec::Keyset {
                name: name.map_or_else(|| missing("GovernanceSpec::Keyset", "name"), Ok)?,
            })
        }
        "capability" => {
            let mut name = None;
            d.visit_map_entries(len, |k, d| {
                if k == "name" {
                    name = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(GovernanceSpec::Capability {
                name: name.map_or_else(|| missing("GovernanceSpec::Capability", "name"), Ok)?,
            })
        }
        "custom" => {
            let mut description = None;
            d.visit_map_entries(len, |k, d| {
                if k == "description" {
                    description = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(GovernanceSpec::Custom {
                description: description
                    .map_or_else(|| missing("GovernanceSpec::Custom", "description"), Ok)?,
            })
        }
        other => Err(d.err(format!("unknown GovernanceSpec '{other}'"))),
    }
}

fn decode_capability_kind(d: &mut CborSlice<'_>) -> Result<CapabilityKind> {
    let s = d.read_str()?;
    match s.as_ref() {
        "basic" => Ok(CapabilityKind::Basic),
        "managed" => Ok(CapabilityKind::Managed),
        "event" => Ok(CapabilityKind::Event),
        other => Err(d.err(format!("unknown CapabilityKind '{other}'"))),
    }
}

fn decode_capability_def(d: &mut CborSlice<'_>) -> Result<CapabilityDef> {
    let mut name = None;
    let mut kind = None;
    let mut arguments = Vec::new();
    let mut managed_param = None;
    let mut manager_circuit = None;
    let mut composes = Vec::new();
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "kind" => kind = Some(decode_capability_kind(d)?),
            "arguments" => arguments = d.read_vec(decode_argument)?,
            "managed-param" => managed_param = d.read_opt(CborSlice::read_string)?,
            "manager-circuit" => manager_circuit = d.read_opt(CborSlice::read_string)?,
            "composes" => composes = d.read_vec(CborSlice::read_string)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CapabilityDef {
        name: name.map_or_else(|| missing("CapabilityDef", "name"), Ok)?,
        kind: kind.map_or_else(|| missing("CapabilityDef", "kind"), Ok)?,
        arguments,
        managed_param,
        manager_circuit,
        composes,
    })
}

fn decode_circuit_cap_usage(d: &mut CborSlice<'_>) -> Result<CircuitCapUsage> {
    let mut acquires = Vec::new();
    let mut requires = Vec::new();
    let mut emits = Vec::new();
    d.visit_map(|k, d| {
        match k {
            "acquires" => acquires = d.read_vec(CborSlice::read_string)?,
            "requires" => requires = d.read_vec(CborSlice::read_string)?,
            "emits" => emits = d.read_vec(CborSlice::read_string)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CircuitCapUsage {
        acquires,
        requires,
        emits,
    })
}

fn decode_capabilities_meta(d: &mut CborSlice<'_>) -> Result<CapabilitiesMeta> {
    let mut governance = None;
    let mut capabilities = Vec::new();
    let mut circuit_usage = IndexMap::new();
    d.visit_map(|k, d| {
        match k {
            "governance" => governance = d.read_opt(decode_governance_spec)?,
            "capabilities" => capabilities = d.read_vec(decode_capability_def)?,
            "circuit-usage" => {
                let len = d.read_map_len()?;
                if let Len::Definite(n) = len {
                    circuit_usage.reserve(n.min(4096));
                }
                d.visit_map_entries(len, |ck, d| {
                    let usage = decode_circuit_cap_usage(d)?;
                    circuit_usage.insert(ck.to_owned(), usage);
                    Ok(())
                })?;
            }
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CapabilitiesMeta {
        governance,
        capabilities,
        circuit_usage,
    })
}

fn decode_workflow_step_meta(d: &mut CborSlice<'_>) -> Result<WorkflowStepMeta> {
    let mut index = None;
    let mut circuit = None;
    let mut rollback_circuit = None;
    let mut entity = None;
    let mut yields = Vec::new();
    d.visit_map(|k, d| {
        match k {
            "index" => index = Some(d.read_u32()?),
            "circuit" => circuit = Some(d.read_string()?),
            "rollback-circuit" => rollback_circuit = d.read_opt(CborSlice::read_string)?,
            "entity" => entity = d.read_opt(CborSlice::read_string)?,
            "yields" => yields = d.read_vec(CborSlice::read_string)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(WorkflowStepMeta {
        index: index.map_or_else(|| missing("WorkflowStepMeta", "index"), Ok)?,
        circuit: circuit.map_or_else(|| missing("WorkflowStepMeta", "circuit"), Ok)?,
        rollback_circuit,
        entity,
        yields,
    })
}

fn decode_workflow_meta(d: &mut CborSlice<'_>) -> Result<WorkflowMeta> {
    let mut name = None;
    let mut steps = Vec::new();
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "steps" => steps = d.read_vec(decode_workflow_step_meta)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(WorkflowMeta {
        name: name.map_or_else(|| missing("WorkflowMeta", "name"), Ok)?,
        steps,
    })
}

fn decode_privacy_class(d: &mut CborSlice<'_>) -> Result<PrivacyClass> {
    let s = d.read_str()?;
    match s.as_ref() {
        "public" => Ok(PrivacyClass::Public),
        "private" => Ok(PrivacyClass::Private),
        "shielded" => Ok(PrivacyClass::Shielded),
        "disclosed" => Ok(PrivacyClass::Disclosed),
        other => Err(d.err(format!("unknown PrivacyClass '{other}'"))),
    }
}

fn decode_field_role(d: &mut CborSlice<'_>) -> Result<FieldRole> {
    let s = d.read_str()?;
    match s.as_ref() {
        "state" => Ok(FieldRole::State),
        "commitment" => Ok(FieldRole::Commitment),
        "nullifier" => Ok(FieldRole::Nullifier),
        "ciphertext" => Ok(FieldRole::Ciphertext),
        "authority" => Ok(FieldRole::Authority),
        "balance" => Ok(FieldRole::Balance),
        other => Err(d.err(format!("unknown FieldRole '{other}'"))),
    }
}

fn decode_circuit_bounds_meta(d: &mut CborSlice<'_>) -> Result<CircuitBoundsMeta> {
    let mut max_constraints = None;
    let mut max_public_inputs = None;
    let mut max_witness_elements = None;
    d.visit_map(|k, d| {
        match k {
            "max-constraints" => max_constraints = d.read_opt(CborSlice::read_u64)?,
            "max-public-inputs" => max_public_inputs = d.read_opt(CborSlice::read_u32)?,
            "max-witness-elements" => max_witness_elements = d.read_opt(CborSlice::read_u32)?,
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CircuitBoundsMeta {
        max_constraints,
        max_public_inputs,
        max_witness_elements,
    })
}

fn decode_privacy_meta(d: &mut CborSlice<'_>) -> Result<PrivacyMeta> {
    let mut field_classes = IndexMap::new();
    let mut field_roles = IndexMap::new();
    let mut circuit_bounds = IndexMap::new();
    d.visit_map(|k, d| {
        match k {
            "field-classes" => {
                let len = d.read_map_len()?;
                if let Len::Definite(n) = len {
                    field_classes.reserve(n.min(4096));
                }
                d.visit_map_entries(len, |fk, d| {
                    let cls = decode_privacy_class(d)?;
                    field_classes.insert(fk.to_owned(), cls);
                    Ok(())
                })?;
            }
            "field-roles" => {
                let len = d.read_map_len()?;
                if let Len::Definite(n) = len {
                    field_roles.reserve(n.min(4096));
                }
                d.visit_map_entries(len, |fk, d| {
                    let role = decode_field_role(d)?;
                    field_roles.insert(fk.to_owned(), role);
                    Ok(())
                })?;
            }
            "circuit-bounds" => {
                let len = d.read_map_len()?;
                if let Len::Definite(n) = len {
                    circuit_bounds.reserve(n.min(4096));
                }
                d.visit_map_entries(len, |ck, d| {
                    let bounds = decode_circuit_bounds_meta(d)?;
                    circuit_bounds.insert(ck.to_owned(), bounds);
                    Ok(())
                })?;
            }
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(PrivacyMeta {
        field_classes,
        field_roles,
        circuit_bounds,
    })
}

fn decode_semantic_type_role(d: &mut CborSlice<'_>) -> Result<SemanticTypeRole> {
    let (len, tag) = d.begin_tagged_map("role")?;
    match tag.as_ref() {
        "fixed-decimal" => {
            let mut scale = None;
            let mut signed = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "scale" => scale = Some(d.read_u8()?),
                    "signed" => signed = Some(d.read_bool()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(SemanticTypeRole::FixedDecimal {
                scale: scale
                    .map_or_else(|| missing("SemanticTypeRole::FixedDecimal", "scale"), Ok)?,
                signed: signed
                    .map_or_else(|| missing("SemanticTypeRole::FixedDecimal", "signed"), Ok)?,
            })
        }
        "signed-int" => {
            let mut bits = None;
            d.visit_map_entries(len, |k, d| {
                if k == "bits" {
                    bits = Some(d.read_u16()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(SemanticTypeRole::SignedInt {
                bits: bits.map_or_else(|| missing("SemanticTypeRole::SignedInt", "bits"), Ok)?,
            })
        }
        "bounded-list" => {
            let mut max_len = None;
            d.visit_map_entries(len, |k, d| {
                if k == "max-len" {
                    max_len = Some(d.read_u32()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(SemanticTypeRole::BoundedList {
                max_len: max_len
                    .map_or_else(|| missing("SemanticTypeRole::BoundedList", "max-len"), Ok)?,
            })
        }
        "guard" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(SemanticTypeRole::Guard)
        }
        "timestamp" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(SemanticTypeRole::Timestamp)
        }
        other => Err(d.err(format!("unknown SemanticTypeRole '{other}'"))),
    }
}

fn decode_field_type(d: &mut CborSlice<'_>) -> Result<FieldType> {
    let s = d.read_str()?;
    match s.as_ref() {
        "Field" => Ok(FieldType::Field),
        "JubjubScalar" => Ok(FieldType::JubjubScalar),
        "Secp256k1Base" => Ok(FieldType::Secp256k1Base),
        "Secp256k1Scalar" => Ok(FieldType::Secp256k1Scalar),
        "Secp256r1Base" => Ok(FieldType::Secp256r1Base),
        "Secp256r1Scalar" => Ok(FieldType::Secp256r1Scalar),
        "Curve25519Base" => Ok(FieldType::Curve25519Base),
        "Curve25519Scalar" => Ok(FieldType::Curve25519Scalar),
        other => Err(d.err(format!("unknown FieldType '{other}'"))),
    }
}

#[allow(clippy::too_many_lines)]
fn decode_type_descriptor(d: &mut CborSlice<'_>) -> Result<TypeDescriptor> {
    let (len, tag) = d.begin_tagged_map("type-name")?;
    let unit = |val: TypeDescriptor, d: &mut CborSlice<'_>| -> Result<TypeDescriptor> {
        d.visit_map_entries(len, |_, d| d.skip_value())?;
        Ok(val)
    };
    match tag.as_ref() {
        "Boolean" => unit(TypeDescriptor::Boolean, d),
        "Field" => unit(TypeDescriptor::Field, d),
        "JubjubScalar" => unit(TypeDescriptor::JubjubScalar, d),
        "Secp256k1Base" => unit(TypeDescriptor::Secp256k1Base, d),
        "Secp256k1Scalar" => unit(TypeDescriptor::Secp256k1Scalar, d),
        "Secp256r1Base" => unit(TypeDescriptor::Secp256r1Base, d),
        "Secp256r1Scalar" => unit(TypeDescriptor::Secp256r1Scalar, d),
        "Curve25519Base" => unit(TypeDescriptor::Curve25519Base, d),
        "Curve25519Scalar" => unit(TypeDescriptor::Curve25519Scalar, d),
        "JubjubPoint" => unit(TypeDescriptor::JubjubPoint, d),
        "Secp256k1Point" => unit(TypeDescriptor::Secp256k1Point, d),
        "Secp256r1Point" => unit(TypeDescriptor::Secp256r1Point, d),
        "Curve25519Point" => unit(TypeDescriptor::Curve25519Point, d),
        "Unknown" => unit(TypeDescriptor::Unknown, d),
        "Counter" => unit(TypeDescriptor::Counter, d),
        "Uint" => {
            let mut maxval = None;
            let mut alignment_bytes = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "maxval" => maxval = Some(d.read_int_lit()?),
                    "alignment-bytes" => alignment_bytes = d.read_opt(CborSlice::read_u32)?,
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Uint {
                maxval: maxval.map_or_else(|| missing("Uint", "maxval"), Ok)?,
                alignment_bytes,
            })
        }
        "Bytes" => {
            let mut length = None;
            d.visit_map_entries(len, |k, d| {
                if k == "length" {
                    length = Some(d.read_u32()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Bytes {
                length: length.map_or_else(|| missing("Bytes", "length"), Ok)?,
            })
        }
        "Opaque" => {
            let mut ts_type = None;
            d.visit_map_entries(len, |k, d| {
                if k == "tsType" {
                    ts_type = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Opaque {
                ts_type: ts_type.map_or_else(|| missing("Opaque", "tsType"), Ok)?,
            })
        }
        "Vector" => {
            let mut length = None;
            let mut elt_type = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "length" => length = Some(d.read_u32()?),
                    "type" => elt_type = Some(Box::new(decode_type_descriptor(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Vector {
                length: length.map_or_else(|| missing("Vector", "length"), Ok)?,
                elt_type: elt_type.map_or_else(|| missing("Vector", "type"), Ok)?,
            })
        }
        "Tuple" => {
            let mut types = None;
            d.visit_map_entries(len, |k, d| {
                if k == "types" {
                    types = Some(d.read_vec(decode_type_descriptor)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Tuple {
                types: types.map_or_else(|| missing("Tuple", "types"), Ok)?,
            })
        }
        "Struct" => {
            let mut name = None;
            let mut elements = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "name" => name = Some(d.read_string()?),
                    "elements" => elements = Some(d.read_vec(decode_struct_field)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Struct {
                name: name.map_or_else(|| missing("Struct", "name"), Ok)?,
                elements: elements.map_or_else(|| missing("Struct", "elements"), Ok)?,
            })
        }
        "Enum" => {
            let mut name = None;
            let mut elements = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "name" => name = Some(d.read_string()?),
                    "elements" => elements = Some(d.read_vec(CborSlice::read_string)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Enum {
                name: name.map_or_else(|| missing("Enum", "name"), Ok)?,
                elements: elements.map_or_else(|| missing("Enum", "elements"), Ok)?,
            })
        }
        "Alias" => {
            let mut name = None;
            let mut of = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "name" => name = Some(d.read_string()?),
                    "type" => of = Some(Box::new(decode_type_descriptor(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Alias {
                name: name.map_or_else(|| missing("Alias", "name"), Ok)?,
                of: of.map_or_else(|| missing("Alias", "type"), Ok)?,
            })
        }
        "Contract" => {
            let mut name = None;
            let mut circuits = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "name" => name = Some(d.read_string()?),
                    "circuits" => circuits = Some(d.read_vec(decode_contract_circuit_sig)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Contract {
                name: name.map_or_else(|| missing("Contract", "name"), Ok)?,
                circuits: circuits.map_or_else(|| missing("Contract", "circuits"), Ok)?,
            })
        }
        "Cell" | "Set" | "List" => {
            let mut of = None;
            d.visit_map_entries(len, |k, d| {
                if k == "type" {
                    of = Some(Box::new(decode_type_descriptor(d)?));
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            let of = of.map_or_else(|| missing(tag.as_ref(), "type"), Ok)?;
            Ok(match tag.as_ref() {
                "Cell" => TypeDescriptor::Cell { of },
                "Set" => TypeDescriptor::Set { of },
                _ => TypeDescriptor::List { of },
            })
        }
        "Map" => {
            let mut key = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "key" => key = Some(Box::new(decode_type_descriptor(d)?)),
                    "value" => value = Some(Box::new(decode_type_descriptor(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(TypeDescriptor::Map {
                key: key.map_or_else(|| missing("Map", "key"), Ok)?,
                value: value.map_or_else(|| missing("Map", "value"), Ok)?,
            })
        }
        "MerkleTree" | "HistoricMerkleTree" => {
            let mut depth = None;
            let mut of = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "depth" => depth = Some(d.read_int_lit()?),
                    "type" => of = Some(Box::new(decode_type_descriptor(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let depth = depth.map_or_else(|| missing(tag.as_ref(), "depth"), Ok)?;
            let of = of.map_or_else(|| missing(tag.as_ref(), "type"), Ok)?;
            if tag.as_ref() == "MerkleTree" {
                Ok(TypeDescriptor::MerkleTree { depth, of })
            } else {
                Ok(TypeDescriptor::HistoricMerkleTree { depth, of })
            }
        }
        other => Err(d.err(format!("unknown TypeDescriptor '{other}'"))),
    }
}

fn decode_struct_field(d: &mut CborSlice<'_>) -> Result<StructField> {
    let mut name = None;
    let mut field_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "type" => field_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(StructField {
        name: name.map_or_else(|| missing("StructField", "name"), Ok)?,
        field_type: field_type.map_or_else(|| missing("StructField", "type"), Ok)?,
    })
}

fn decode_contract_circuit_sig(d: &mut CborSlice<'_>) -> Result<ContractCircuitSig> {
    let mut name = None;
    let mut argument_types = None;
    let mut result_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "argument-types" => argument_types = Some(d.read_vec(decode_type_descriptor)?),
            "result-type" => result_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(ContractCircuitSig {
        name: name.map_or_else(|| missing("ContractCircuitSig", "name"), Ok)?,
        argument_types: argument_types
            .map_or_else(|| missing("ContractCircuitSig", "argument-types"), Ok)?,
        result_type: result_type
            .map_or_else(|| missing("ContractCircuitSig", "result-type"), Ok)?,
    })
}

fn decode_field_index(d: &mut CborSlice<'_>) -> Result<Vec<u32>> {
    d.skip_tags()?;
    let major = d.peek_byte()? >> 5;
    match major {
        0 => Ok(vec![d.read_u32()?]),
        1 => {
            let v = d.read_i128()?;
            u32::try_from(v)
                .map(|n| vec![n])
                .map_err(|_| d.err(format!("ledger field index {v} not in u32 range")))
        }
        4 => d.read_vec(|d| {
            let v = d.read_i128()?;
            u32::try_from(v).map_err(|_| {
                d.err(format!(
                    "ledger field index path entry {v} not in u32 range"
                ))
            })
        }),
        other => Err(d.err(format!(
            "expected field index (int or array), got major {other}"
        ))),
    }
}

fn decode_ledger_field(d: &mut CborSlice<'_>) -> Result<LedgerField> {
    let (len, storage_tag) = d.begin_tagged_map("storage")?;
    let mut name = None;
    let mut index = None;
    let mut exported = None;
    let mut of = None;
    let mut key = None;
    let mut value = None;

    d.visit_map_entries(len, |k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "index" => index = Some(decode_field_index(d)?),
            "exported" => exported = Some(d.read_bool()?),
            "type" => of = Some(decode_type_descriptor(d)?),
            "key" => key = Some(decode_type_descriptor(d)?),
            "value" => value = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;

    let storage = match storage_tag.as_ref() {
        "Counter" => Storage::Counter,
        "Cell" => Storage::Cell {
            of: of.map_or_else(|| missing("Storage::Cell", "type"), Ok)?,
        },
        "Map" => Storage::Map {
            key: key.map_or_else(|| missing("Storage::Map", "key"), Ok)?,
            value: value.map_or_else(|| missing("Storage::Map", "value"), Ok)?,
        },
        "Set" => Storage::Set {
            of: of.map_or_else(|| missing("Storage::Set", "type"), Ok)?,
        },
        "List" => Storage::List {
            of: of.map_or_else(|| missing("Storage::List", "type"), Ok)?,
        },
        "MerkleTree" => Storage::MerkleTree {
            of: of.map_or_else(|| missing("Storage::MerkleTree", "type"), Ok)?,
        },
        "HistoricMerkleTree" => Storage::HistoricMerkleTree {
            of: of.map_or_else(|| missing("Storage::HistoricMerkleTree", "type"), Ok)?,
        },
        other => return Err(d.err(format!("unknown Storage '{other}'"))),
    };

    Ok(LedgerField {
        name: name.map_or_else(|| missing("LedgerField", "name"), Ok)?,
        index: index.map_or_else(|| missing("LedgerField", "index"), Ok)?,
        exported: exported.map_or_else(|| missing("LedgerField", "exported"), Ok)?,
        storage,
    })
}

fn decode_argument(d: &mut CborSlice<'_>) -> Result<Argument> {
    let mut name = None;
    let mut arg_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "type" => arg_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(Argument {
        name: name.map_or_else(|| missing("Argument", "name"), Ok)?,
        arg_type: arg_type.map_or_else(|| missing("Argument", "type"), Ok)?,
    })
}

fn decode_witness(d: &mut CborSlice<'_>) -> Result<Witness> {
    let mut name = None;
    let mut arguments = Vec::new();
    let mut result_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "arguments" => arguments = d.read_vec(decode_argument)?,
            "result-type" => result_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(Witness {
        name: name.map_or_else(|| missing("Witness", "name"), Ok)?,
        arguments,
        result_type: result_type.map_or_else(|| missing("Witness", "result-type"), Ok)?,
    })
}

fn decode_native(d: &mut CborSlice<'_>) -> Result<Native> {
    let mut name = None;
    let mut internal_uniq = None;
    let mut host_symbol = None;
    let mut intrinsic = None;
    let mut class = None;
    let mut arguments = Vec::new();
    let mut result_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "internal-uniq" => internal_uniq = d.read_opt(CborSlice::read_u64)?,
            "host-symbol" => host_symbol = Some(d.read_string()?),
            "intrinsic" => intrinsic = d.read_opt(CborSlice::read_string)?,
            "class" => class = Some(d.read_string()?),
            "arguments" => arguments = d.read_vec(decode_argument)?,
            "result-type" => result_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(Native {
        name: name.map_or_else(|| missing("Native", "name"), Ok)?,
        internal_uniq,
        host_symbol: host_symbol.map_or_else(|| missing("Native", "host-symbol"), Ok)?,
        intrinsic,
        class: class.map_or_else(|| missing("Native", "class"), Ok)?,
        arguments,
        result_type: result_type.map_or_else(|| missing("Native", "result-type"), Ok)?,
    })
}

fn decode_constructor(d: &mut CborSlice<'_>) -> Result<Constructor> {
    let mut arguments = Vec::new();
    let mut initial_state = None;
    let mut init_ops = Vec::new();
    let mut register_operations = Vec::new();
    let mut body = None;
    d.visit_map(|k, d| {
        match k {
            "arguments" => arguments = d.read_vec(decode_argument)?,
            "initial-state" => initial_state = Some(decode_state_value(d)?),
            "init-ops" => init_ops = d.read_vec(decode_expression)?,
            "register-operations" => register_operations = d.read_vec(CborSlice::read_string)?,
            "body" => body = Some(decode_statement(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(Constructor {
        arguments,
        initial_state: initial_state.map_or_else(|| missing("Constructor", "initial-state"), Ok)?,
        init_ops,
        register_operations,
        body: body.map_or_else(|| missing("Constructor", "body"), Ok)?,
    })
}

fn decode_circuit_body(d: &mut CborSlice<'_>) -> Result<CircuitBody> {
    let mut name = None;
    let mut internal_name = None;
    let mut internal_uniq = None;
    let mut exported = None;
    let mut pure = None;
    let mut proof = None;
    let mut arguments = Vec::new();
    let mut result_type = None;
    let mut body = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "internal-name" => internal_name = Some(d.read_string()?),
            "internal-uniq" => internal_uniq = d.read_opt(CborSlice::read_u64)?,
            "exported" => exported = Some(d.read_bool()?),
            "pure" => pure = Some(d.read_bool()?),
            "proof" => proof = Some(d.read_bool()?),
            "arguments" => arguments = d.read_vec(decode_argument)?,
            "result-type" => result_type = Some(decode_type_descriptor(d)?),
            "body" => body = Some(decode_statement(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CircuitBody {
        name: name.map_or_else(|| missing("CircuitBody", "name"), Ok)?,
        internal_name: internal_name.map_or_else(|| missing("CircuitBody", "internal-name"), Ok)?,
        internal_uniq,
        exported: exported.map_or_else(|| missing("CircuitBody", "exported"), Ok)?,
        pure: pure.map_or_else(|| missing("CircuitBody", "pure"), Ok)?,
        proof: proof.map_or_else(|| missing("CircuitBody", "proof"), Ok)?,
        arguments,
        result_type: result_type.map_or_else(|| missing("CircuitBody", "result-type"), Ok)?,
        body: body.map_or_else(|| missing("CircuitBody", "body"), Ok)?,
    })
}

fn decode_binding_target(d: &mut CborSlice<'_>) -> Result<BindingTarget> {
    let mut name = None;
    let mut binding_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "type" => binding_type = Some(decode_type_descriptor(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(BindingTarget {
        name: name.map_or_else(|| missing("BindingTarget", "name"), Ok)?,
        binding_type: binding_type.map_or_else(|| missing("BindingTarget", "type"), Ok)?,
    })
}

fn decode_statement(d: &mut CborSlice<'_>) -> Result<Statement> {
    let (len, tag) = d.begin_tagged_map("stmt")?;
    match tag.as_ref() {
        "seq" => {
            let mut items = None;
            d.visit_map_entries(len, |k, d| {
                if k == "items" {
                    items = Some(d.read_vec(decode_statement)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Statement::Seq {
                items: items.map_or_else(|| missing("Statement::Seq", "items"), Ok)?,
            })
        }
        "if" => {
            let mut cond = None;
            let mut then = None;
            let mut r#else = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "cond" => cond = Some(decode_expression(d)?),
                    "then" => then = Some(Box::new(decode_statement(d)?)),
                    "else" => r#else = d.read_opt(|d| Ok(Box::new(decode_statement(d)?)))?,
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Statement::If {
                cond: cond.map_or_else(|| missing("Statement::If", "cond"), Ok)?,
                then: then.map_or_else(|| missing("Statement::If", "then"), Ok)?,
                r#else,
            })
        }
        "const" => {
            let mut binding = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "binding" => binding = Some(decode_binding_target(d)?),
                    "value" => value = Some(decode_expression(d)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Statement::Const {
                binding: binding.map_or_else(|| missing("Statement::Const", "binding"), Ok)?,
                value: value.map_or_else(|| missing("Statement::Const", "value"), Ok)?,
            })
        }
        "const-destructure" => {
            let mut bindings = None;
            d.visit_map_entries(len, |k, d| {
                if k == "bindings" {
                    bindings = Some(d.read_vec(decode_binding_target)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Statement::ConstDestructure {
                bindings: bindings
                    .map_or_else(|| missing("Statement::ConstDestructure", "bindings"), Ok)?,
            })
        }
        "expr" => {
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                if k == "value" {
                    value = Some(decode_expression(d)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Statement::Expr {
                value: value.map_or_else(|| missing("Statement::Expr", "value"), Ok)?,
            })
        }
        "unimplemented" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(Statement::Unimplemented)
        }
        "noop" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(Statement::Noop)
        }
        other => Err(d.err(format!("unknown Statement '{other}'"))),
    }
}

#[allow(clippy::too_many_lines)]
fn decode_expression(d: &mut CborSlice<'_>) -> Result<Expression> {
    let (len, tag) = d.begin_tagged_map("expr")?;
    match tag.as_ref() {
        "literal" => {
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                if k == "value" {
                    value = Some(d.read_runtime_value()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Expression::Literal {
                value: value.map_or_else(|| missing("Expression::Literal", "value"), Ok)?,
            })
        }
        "var" => {
            let mut name = None;
            d.visit_map_entries(len, |k, d| {
                if k == "name" {
                    name = Some(d.read_string()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Expression::Var {
                name: name.map_or_else(|| missing("Expression::Var", "name"), Ok)?,
            })
        }
        "default" => {
            let mut of_type = None;
            d.visit_map_entries(len, |k, d| {
                if k == "type" {
                    of_type = Some(decode_type_descriptor(d)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Expression::Default {
                of_type: of_type.map_or_else(|| missing("Expression::Default", "type"), Ok)?,
            })
        }
        "if" => {
            let mut cond = None;
            let mut then = None;
            let mut r#else = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "cond" => cond = Some(Box::new(decode_expression(d)?)),
                    "then" => then = Some(Box::new(decode_expression(d)?)),
                    "else" => r#else = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::If {
                cond: cond.map_or_else(|| missing("Expression::If", "cond"), Ok)?,
                then: then.map_or_else(|| missing("Expression::If", "then"), Ok)?,
                r#else: r#else.map_or_else(|| missing("Expression::If", "else"), Ok)?,
            })
        }
        "elt-ref" => {
            let mut value = None;
            let mut field = None;
            let mut index = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    "field" => field = Some(d.read_string()?),
                    "index" => index = Some(d.read_int_lit()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::EltRef {
                value: value.map_or_else(|| missing("Expression::EltRef", "value"), Ok)?,
                field: field.map_or_else(|| missing("Expression::EltRef", "field"), Ok)?,
                index: index.map_or_else(|| missing("Expression::EltRef", "index"), Ok)?,
            })
        }
        "enum-ref" => {
            let mut of_type = None;
            let mut variant = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "type" => of_type = Some(decode_type_descriptor(d)?),
                    "variant" => variant = Some(d.read_string()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::EnumRef {
                of_type: of_type.map_or_else(|| missing("Expression::EnumRef", "type"), Ok)?,
                variant: variant.map_or_else(|| missing("Expression::EnumRef", "variant"), Ok)?,
            })
        }
        "tuple" | "vector" => {
            let mut items = None;
            d.visit_map_entries(len, |k, d| {
                if k == "items" {
                    items = Some(d.read_vec(decode_tuple_item)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            let items = items.map_or_else(|| missing(tag.as_ref(), "items"), Ok)?;
            if tag.as_ref() == "tuple" {
                Ok(Expression::Tuple { items })
            } else {
                Ok(Expression::Vector { items })
            }
        }
        "tuple-ref" => {
            let mut value = None;
            let mut index = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    "index" => index = Some(d.read_int_lit()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::TupleRef {
                value: value.map_or_else(|| missing("Expression::TupleRef", "value"), Ok)?,
                index: index.map_or_else(|| missing("Expression::TupleRef", "index"), Ok)?,
            })
        }
        "tuple-slice" => {
            let mut value = None;
            let mut start = None;
            let mut length = None;
            let mut result_type = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    "start" => start = Some(d.read_int_lit()?),
                    "length" => length = Some(d.read_int_lit()?),
                    "result-type" => result_type = Some(decode_type_descriptor(d)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::TupleSlice {
                value: value.map_or_else(|| missing("Expression::TupleSlice", "value"), Ok)?,
                start: start.map_or_else(|| missing("Expression::TupleSlice", "start"), Ok)?,
                length: length.map_or_else(|| missing("Expression::TupleSlice", "length"), Ok)?,
                result_type: result_type
                    .map_or_else(|| missing("Expression::TupleSlice", "result-type"), Ok)?,
            })
        }
        "vector-ref" | "bytes-ref" => {
            let mut value = None;
            let mut index = None;
            let mut result_type = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    "index" => index = Some(Box::new(decode_expression(d)?)),
                    "result-type" => result_type = Some(decode_type_descriptor(d)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let value = value.map_or_else(|| missing(tag.as_ref(), "value"), Ok)?;
            let index = index.map_or_else(|| missing(tag.as_ref(), "index"), Ok)?;
            let result_type =
                result_type.map_or_else(|| missing(tag.as_ref(), "result-type"), Ok)?;
            if tag.as_ref() == "vector-ref" {
                Ok(Expression::VectorRef {
                    value,
                    index,
                    result_type,
                })
            } else {
                Ok(Expression::BytesRef {
                    value,
                    index,
                    result_type,
                })
            }
        }
        "vector-slice" | "bytes-slice" => {
            let mut value = None;
            let mut start = None;
            let mut length = None;
            let mut result_type = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    "start" => start = Some(Box::new(decode_expression(d)?)),
                    "length" => length = Some(d.read_int_lit()?),
                    "result-type" => result_type = Some(decode_type_descriptor(d)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let value = value.map_or_else(|| missing(tag.as_ref(), "value"), Ok)?;
            let start = start.map_or_else(|| missing(tag.as_ref(), "start"), Ok)?;
            let length = length.map_or_else(|| missing(tag.as_ref(), "length"), Ok)?;
            let result_type =
                result_type.map_or_else(|| missing(tag.as_ref(), "result-type"), Ok)?;
            if tag.as_ref() == "vector-slice" {
                Ok(Expression::VectorSlice {
                    value,
                    start,
                    length,
                    result_type,
                })
            } else {
                Ok(Expression::BytesSlice {
                    value,
                    start,
                    length,
                    result_type,
                })
            }
        }
        "binop" => {
            let mut op = None;
            let mut bits = None;
            let mut of_type = None;
            let mut left = None;
            let mut right = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "op" => op = Some(d.read_string()?),
                    "bits" => bits = d.read_opt(CborSlice::read_u32)?,
                    "type" => of_type = d.read_opt(decode_type_descriptor)?,
                    "left" => left = Some(Box::new(decode_expression(d)?)),
                    "right" => right = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Binop {
                op: op.map_or_else(|| missing("Expression::Binop", "op"), Ok)?,
                bits,
                of_type,
                left: left.map_or_else(|| missing("Expression::Binop", "left"), Ok)?,
                right: right.map_or_else(|| missing("Expression::Binop", "right"), Ok)?,
            })
        }
        "eq" | "neq" => {
            let mut of_type = None;
            let mut left = None;
            let mut right = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "type" => of_type = d.read_opt(decode_type_descriptor)?,
                    "left" => left = Some(Box::new(decode_expression(d)?)),
                    "right" => right = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let left = left.map_or_else(|| missing(tag.as_ref(), "left"), Ok)?;
            let right = right.map_or_else(|| missing(tag.as_ref(), "right"), Ok)?;
            if tag.as_ref() == "eq" {
                Ok(Expression::Eq {
                    of_type,
                    left,
                    right,
                })
            } else {
                Ok(Expression::Neq {
                    of_type,
                    left,
                    right,
                })
            }
        }
        "and" | "or" => {
            let mut left = None;
            let mut right = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "left" => left = Some(Box::new(decode_expression(d)?)),
                    "right" => right = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let left = left.map_or_else(|| missing(tag.as_ref(), "left"), Ok)?;
            let right = right.map_or_else(|| missing(tag.as_ref(), "right"), Ok)?;
            if tag.as_ref() == "and" {
                Ok(Expression::And { left, right })
            } else {
                Ok(Expression::Or { left, right })
            }
        }
        "not" => {
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                if k == "value" {
                    value = Some(Box::new(decode_expression(d)?));
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Expression::Not {
                value: value.map_or_else(|| missing("Expression::Not", "value"), Ok)?,
            })
        }
        "assign" => {
            let mut name = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "name" => name = Some(d.read_string()?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Assign {
                name: name.map_or_else(|| missing("Expression::Assign", "name"), Ok)?,
                value: value.map_or_else(|| missing("Expression::Assign", "value"), Ok)?,
            })
        }
        "call" => {
            let mut function = None;
            let mut function_uniq = None;
            let mut arguments = None;
            let mut span = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "function" => function = Some(d.read_string()?),
                    "function-uniq" => function_uniq = d.read_opt(CborSlice::read_u64)?,
                    "arguments" => arguments = Some(d.read_vec(decode_expression)?),
                    "span" => span = Some(Box::new(decode_source_span(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Call {
                function: function.map_or_else(|| missing("Expression::Call", "function"), Ok)?,
                function_uniq,
                arguments: arguments
                    .map_or_else(|| missing("Expression::Call", "arguments"), Ok)?,
                span,
            })
        }
        "new" => {
            let mut of_type = None;
            let mut arguments = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "type" => of_type = Some(decode_type_descriptor(d)?),
                    "arguments" => arguments = Some(d.read_vec(decode_expression)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::New {
                of_type: of_type.map_or_else(|| missing("Expression::New", "type"), Ok)?,
                arguments: arguments.map_or_else(|| missing("Expression::New", "arguments"), Ok)?,
            })
        }
        "seq" => {
            let mut items = None;
            d.visit_map_entries(len, |k, d| {
                if k == "items" {
                    items = Some(d.read_vec(decode_expression)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(Expression::Seq {
                items: items.map_or_else(|| missing("Expression::Seq", "items"), Ok)?,
            })
        }
        "cast" => {
            let mut to = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "to" => to = Some(decode_type_descriptor(d)?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Cast {
                to: to.map_or_else(|| missing("Expression::Cast", "to"), Ok)?,
                value: value.map_or_else(|| missing("Expression::Cast", "value"), Ok)?,
            })
        }
        "safe-cast" | "cast-from-enum" | "cast-to-enum" => {
            let mut to = None;
            let mut from = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "to" => to = Some(decode_type_descriptor(d)?),
                    "from" => from = Some(decode_type_descriptor(d)?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let to = to.map_or_else(|| missing(tag.as_ref(), "to"), Ok)?;
            let from = from.map_or_else(|| missing(tag.as_ref(), "from"), Ok)?;
            let value = value.map_or_else(|| missing(tag.as_ref(), "value"), Ok)?;
            Ok(match tag.as_ref() {
                "safe-cast" => Expression::SafeCast { to, from, value },
                "cast-from-enum" => Expression::CastFromEnum { from, to, value },
                _ => Expression::CastToEnum { from, to, value },
            })
        }
        "downcast-unsigned" => {
            let mut from_bits = None;
            let mut to_bits = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "from-bits" => from_bits = d.read_opt(CborSlice::read_int_lit)?,
                    "to-bits" => to_bits = Some(d.read_int_lit()?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::DowncastUnsigned {
                from_bits,
                to_bits: to_bits
                    .map_or_else(|| missing("Expression::DowncastUnsigned", "to-bits"), Ok)?,
                value: value
                    .map_or_else(|| missing("Expression::DowncastUnsigned", "value"), Ok)?,
            })
        }
        "field->bytes" => {
            let mut length = None;
            let mut field_type = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "length" => length = Some(d.read_u32()?),
                    "field-type" => field_type = d.read_opt(decode_field_type)?,
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::FieldToBytes {
                length: length.map_or_else(|| missing("Expression::FieldToBytes", "length"), Ok)?,
                field_type,
                value: value.map_or_else(|| missing("Expression::FieldToBytes", "value"), Ok)?,
            })
        }
        "cast-to-field" => {
            let mut field_type = None;
            let mut from = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "field-type" => field_type = Some(decode_field_type(d)?),
                    "from" => from = Some(decode_type_descriptor(d)?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::CastToField {
                field_type: field_type
                    .map_or_else(|| missing("Expression::CastToField", "field-type"), Ok)?,
                from: from.map_or_else(|| missing("Expression::CastToField", "from"), Ok)?,
                value: value.map_or_else(|| missing("Expression::CastToField", "value"), Ok)?,
            })
        }
        "cast-from-field" => {
            let mut maxval = None;
            let mut field_type = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "maxval" => maxval = Some(d.read_int_lit()?),
                    "field-type" => field_type = Some(decode_field_type(d)?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::CastFromField {
                maxval: maxval
                    .map_or_else(|| missing("Expression::CastFromField", "maxval"), Ok)?,
                field_type: field_type
                    .map_or_else(|| missing("Expression::CastFromField", "field-type"), Ok)?,
                value: value.map_or_else(|| missing("Expression::CastFromField", "value"), Ok)?,
            })
        }
        "emit" => {
            let mut event_version = None;
            let mut event_tag = None;
            let mut payload_length = None;
            let mut payload = None;
            let mut vm_ops = Vec::new();
            let mut span = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "event-version" => event_version = Some(d.read_u32()?),
                    "event-tag" => event_tag = Some(d.read_u32()?),
                    "payload-length" => payload_length = Some(d.read_u32()?),
                    "payload" => payload = Some(Box::new(decode_expression(d)?)),
                    "vm-ops" => vm_ops = d.read_vec(decode_vm_instr)?,
                    "span" => span = Some(Box::new(decode_source_span(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Emit {
                event_version: event_version
                    .map_or_else(|| missing("Expression::Emit", "event-version"), Ok)?,
                event_tag: event_tag
                    .map_or_else(|| missing("Expression::Emit", "event-tag"), Ok)?,
                payload_length: payload_length
                    .map_or_else(|| missing("Expression::Emit", "payload-length"), Ok)?,
                payload: payload.map_or_else(|| missing("Expression::Emit", "payload"), Ok)?,
                vm_ops,
                span,
            })
        }
        "cast-from-bytes" => {
            let mut to = None;
            let mut length = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "to" => to = Some(decode_type_descriptor(d)?),
                    "length" => length = Some(d.read_u32()?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::CastFromBytes {
                to: to.map_or_else(|| missing("Expression::CastFromBytes", "to"), Ok)?,
                length: length
                    .map_or_else(|| missing("Expression::CastFromBytes", "length"), Ok)?,
                value: value.map_or_else(|| missing("Expression::CastFromBytes", "value"), Ok)?,
            })
        }
        "vector->bytes" | "bytes->vector" => {
            let mut length = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "length" => length = Some(d.read_u32()?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            let length = length.map_or_else(|| missing(tag.as_ref(), "length"), Ok)?;
            let value = value.map_or_else(|| missing(tag.as_ref(), "value"), Ok)?;
            if tag.as_ref() == "vector->bytes" {
                Ok(Expression::VectorToBytes { length, value })
            } else {
                Ok(Expression::BytesToVector { length, value })
            }
        }
        "assert" => {
            let mut cond = None;
            let mut message = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "cond" => cond = Some(Box::new(decode_expression(d)?)),
                    "message" => message = Some(d.read_string()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Assert {
                cond: cond.map_or_else(|| missing("Expression::Assert", "cond"), Ok)?,
                message: message.map_or_else(|| missing("Expression::Assert", "message"), Ok)?,
            })
        }
        "map" => {
            let mut length = None;
            let mut function = None;
            let mut arguments = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "length" => length = Some(d.read_int_lit()?),
                    "function" => function = Some(d.read_runtime_value()?),
                    "arguments" => arguments = Some(d.read_vec(CborSlice::read_runtime_value)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Map {
                length: length.map_or_else(|| missing("Expression::Map", "length"), Ok)?,
                function: function.map_or_else(|| missing("Expression::Map", "function"), Ok)?,
                arguments: arguments.map_or_else(|| missing("Expression::Map", "arguments"), Ok)?,
            })
        }
        "fold" => {
            let mut length = None;
            let mut function = None;
            let mut initial = None;
            let mut arguments = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "length" => length = Some(d.read_int_lit()?),
                    "function" => function = Some(d.read_runtime_value()?),
                    "initial" => initial = Some(d.read_runtime_value()?),
                    "arguments" => arguments = Some(d.read_vec(CborSlice::read_runtime_value)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Fold {
                length: length.map_or_else(|| missing("Expression::Fold", "length"), Ok)?,
                function: function.map_or_else(|| missing("Expression::Fold", "function"), Ok)?,
                initial: initial.map_or_else(|| missing("Expression::Fold", "initial"), Ok)?,
                arguments: arguments
                    .map_or_else(|| missing("Expression::Fold", "arguments"), Ok)?,
            })
        }
        "adt-op" => Ok(Expression::AdtOp(decode_adt_op_entries(d, len)?)),
        "contract-call" => {
            let mut circuit = None;
            let mut address = None;
            let mut address_type = None;
            let mut arguments = None;
            let mut span = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "circuit" => circuit = Some(d.read_string()?),
                    "span" => span = Some(Box::new(decode_source_span(d)?)),
                    "address" => address = Some(Box::new(decode_expression(d)?)),
                    "address-type" => address_type = Some(decode_type_descriptor(d)?),
                    "arguments" => arguments = Some(d.read_vec(decode_expression)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::ContractCall {
                circuit: circuit
                    .map_or_else(|| missing("Expression::ContractCall", "circuit"), Ok)?,
                address: address
                    .map_or_else(|| missing("Expression::ContractCall", "address"), Ok)?,
                address_type: address_type
                    .map_or_else(|| missing("Expression::ContractCall", "address-type"), Ok)?,
                arguments: arguments
                    .map_or_else(|| missing("Expression::ContractCall", "arguments"), Ok)?,
                span,
            })
        }
        "unimplemented" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(Expression::Unimplemented)
        }
        other => Err(d.err(format!("unknown Expression '{other}'"))),
    }
}

fn decode_tuple_item(d: &mut CborSlice<'_>) -> Result<TupleItem> {
    let mut kind = None;
    let mut length = None;
    let mut value = None;
    d.visit_map(|k, d| {
        match k {
            "kind" => kind = Some(d.read_string()?),
            "length" => length = d.read_opt(CborSlice::read_int_lit)?,
            "value" => value = Some(decode_expression(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(TupleItem {
        kind: kind.map_or_else(|| missing("TupleItem", "kind"), Ok)?,
        length,
        value: value.map_or_else(|| missing("TupleItem", "value"), Ok)?,
    })
}

fn decode_adt_op_entries(d: &mut CborSlice<'_>, len: Len) -> Result<AdtOpInvocation> {
    let mut adt = None;
    let mut operation = None;
    let mut op_class = None;
    let mut op_class_coin_index = None;
    let mut op_class_recipient_index = None;
    let mut field = None;
    let mut field_path = Vec::new();
    let mut arguments = Vec::new();
    let mut result_type = None;
    let mut vm_ops = None;
    let mut span = None;

    d.visit_map_entries(len, |k, d| {
        match k {
            "adt" => adt = Some(d.read_string()?),
            "operation" => operation = Some(d.read_string()?),
            "op-class" => op_class = Some(d.read_string()?),
            "op-class-coin-index" => op_class_coin_index = d.read_opt(CborSlice::read_u32)?,
            "op-class-recipient-index" => {
                op_class_recipient_index = d.read_opt(CborSlice::read_u32)?;
            }
            "field" => field = d.read_opt(CborSlice::read_string)?,
            "field-path" => field_path = d.read_vec(decode_path_element)?,
            "arguments" => arguments = d.read_vec(decode_expression)?,
            "result-type" => result_type = Some(decode_type_descriptor(d)?),
            "vm-ops" => vm_ops = Some(d.read_vec(decode_vm_instr)?),
            "span" => span = Some(Box::new(decode_source_span(d)?)),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;

    Ok(AdtOpInvocation {
        adt: adt.map_or_else(|| missing("AdtOpInvocation", "adt"), Ok)?,
        operation: operation.map_or_else(|| missing("AdtOpInvocation", "operation"), Ok)?,
        op_class: op_class.map_or_else(|| missing("AdtOpInvocation", "op-class"), Ok)?,
        op_class_coin_index,
        op_class_recipient_index,
        field,
        field_path,
        arguments,
        result_type: result_type.map_or_else(|| missing("AdtOpInvocation", "result-type"), Ok)?,
        vm_ops: vm_ops.map_or_else(|| missing("AdtOpInvocation", "vm-ops"), Ok)?,
        span,
    })
}

fn decode_path_element(d: &mut CborSlice<'_>) -> Result<PathElement> {
    let (len, tag) = d.begin_tagged_map("kind")?;
    match tag.as_ref() {
        "literal" => {
            let mut index = None;
            d.visit_map_entries(len, |k, d| {
                if k == "index" {
                    index = Some(d.read_u32()?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(PathElement::Literal {
                index: index.map_or_else(|| missing("PathElement::Literal", "index"), Ok)?,
            })
        }
        "expr" => {
            let mut of_type = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "type" => of_type = Some(decode_type_descriptor(d)?),
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(PathElement::Expr {
                of_type: of_type.map_or_else(|| missing("PathElement::Expr", "type"), Ok)?,
                value: value.map_or_else(|| missing("PathElement::Expr", "value"), Ok)?,
            })
        }
        other => Err(d.err(format!("unknown PathElement '{other}'"))),
    }
}

fn decode_vm_instr(d: &mut CborSlice<'_>) -> Result<VmInstr> {
    let mut map = BTreeMap::new();
    d.visit_map(|k, d| {
        let v = d.read_runtime_value()?;
        map.insert(k.to_owned(), v);
        Ok(())
    })?;
    Ok(VmInstr(map))
}

fn decode_state_value(d: &mut CborSlice<'_>) -> Result<StateValue> {
    let (len, tag) = d.begin_tagged_map("kind")?;
    match tag.as_ref() {
        "null" => {
            d.visit_map_entries(len, |_, d| d.skip_value())?;
            Ok(StateValue::Null)
        }
        "cell" => {
            let mut descriptor = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "descriptor" => descriptor = d.read_opt(CborSlice::read_string)?,
                    "value" => value = Some(d.read_runtime_value()?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(StateValue::Cell {
                descriptor,
                value: value.map_or_else(|| missing("StateValue::Cell", "value"), Ok)?,
            })
        }
        "cell-expr" => {
            let mut descriptor = None;
            let mut value = None;
            d.visit_map_entries(len, |k, d| {
                match k {
                    "descriptor" => descriptor = d.read_opt(CborSlice::read_string)?,
                    "value" => value = Some(Box::new(decode_expression(d)?)),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(StateValue::CellExpr {
                descriptor,
                value: value.map_or_else(|| missing("StateValue::CellExpr", "value"), Ok)?,
            })
        }
        "array" => {
            let mut items = None;
            d.visit_map_entries(len, |k, d| {
                if k == "items" {
                    items = Some(d.read_vec(decode_state_value)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(StateValue::Array {
                items: items.map_or_else(|| missing("StateValue::Array", "items"), Ok)?,
            })
        }
        "map" => {
            let mut entries = None;
            d.visit_map_entries(len, |k, d| {
                if k == "entries" {
                    entries = Some(d.read_vec(decode_map_entry)?);
                } else {
                    d.skip_value()?;
                }
                Ok(())
            })?;
            Ok(StateValue::Map {
                entries: entries.map_or_else(|| missing("StateValue::Map", "entries"), Ok)?,
            })
        }
        "merkle-tree" => {
            let mut depth = None;
            let mut entries = Vec::new();
            d.visit_map_entries(len, |k, d| {
                match k {
                    "depth" => depth = Some(d.read_int_lit()?),
                    "entries" => entries = d.read_vec(decode_map_entry)?,
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(StateValue::MerkleTree {
                depth: depth.map_or_else(|| missing("StateValue::MerkleTree", "depth"), Ok)?,
                entries,
            })
        }
        other => Err(d.err(format!("unknown StateValue '{other}'"))),
    }
}

fn decode_map_entry(d: &mut CborSlice<'_>) -> Result<MapEntry> {
    let mut key = None;
    let mut value = None;
    d.visit_map(|k, d| {
        match k {
            "key" => key = Some(decode_state_value(d)?),
            "value" => value = Some(decode_state_value(d)?),
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    Ok(MapEntry {
        key: key.map_or_else(|| missing("MapEntry", "key"), Ok)?,
        value: value.map_or_else(|| missing("MapEntry", "value"), Ok)?,
    })
}

// ===========================================================================
// Direct zero-overhead RFC 8949 CBOR encoder (byte-compatible with ciborium)
// ===========================================================================

/// Encode a [`MoonIr`] directly to RFC 8949 CBOR bytes without Serde
/// dispatch or `std::io::Write` overhead.
#[must_use]
pub fn encode_mpir_vec(ir: &MoonIr) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    encode_mpir_into(ir, &mut out);
    out
}

/// Append a [`MoonIr`]'s RFC 8949 CBOR encoding into `out`.
pub fn encode_mpir_into(ir: &MoonIr, out: &mut Vec<u8>) {
    let mut enc = CborEncoder { out };
    enc.write_mpir(ir);
}

/// Encode a standalone [`RuntimeValue`] directly to RFC 8949 CBOR bytes.
#[must_use]
pub fn encode_runtime_value_vec(v: &RuntimeValue) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    let mut enc = CborEncoder { out: &mut out };
    enc.write_runtime_value(v);
    out
}

/// Decode a standalone [`RuntimeValue`] directly from CBOR bytes.
pub fn decode_runtime_value_slice(bytes: &[u8]) -> Result<RuntimeValue> {
    let mut dec = CborSlice::new(bytes);
    dec.read_runtime_value()
}

/// Decode a standalone [`Expression`] from an in-memory [`RuntimeValue`] tree
/// via the hand-written single-pass decoder (bypassing Serde's internally-tagged
/// `Content` buffer so full-range `i128` literals and raw byte strings decode
/// without loss).
pub fn decode_expression_value(v: &RuntimeValue) -> Result<Expression> {
    let bytes = encode_runtime_value_vec(v);
    let mut dec = CborSlice::new(&bytes);
    decode_expression(&mut dec)
}

/// Decode a standalone [`Statement`] from an in-memory [`RuntimeValue`] tree
/// via the hand-written single-pass decoder (bypassing Serde's internally-tagged
/// `Content` buffer so full-range `i128` literals and raw byte strings decode
/// without loss).
pub fn decode_statement_value(v: &RuntimeValue) -> Result<Statement> {
    let bytes = encode_runtime_value_vec(v);
    let mut dec = CborSlice::new(&bytes);
    decode_statement(&mut dec)
}

struct CborEncoder<'a> {
    out: &'a mut Vec<u8>,
}

impl CborEncoder<'_> {
    #[inline]
    fn write_type_and_arg(&mut self, major: u8, val: u64) {
        let m = major << 5;
        if val < 24 {
            #[allow(clippy::cast_possible_truncation)]
            self.out.push(m | (val as u8));
        } else if let Ok(v) = u8::try_from(val) {
            self.out.push(m | 0x18);
            self.out.push(v);
        } else if let Ok(v) = u16::try_from(val) {
            self.out.push(m | 0x19);
            self.out.extend_from_slice(&v.to_be_bytes());
        } else if let Ok(v) = u32::try_from(val) {
            self.out.push(m | 0x1a);
            self.out.extend_from_slice(&v.to_be_bytes());
        } else {
            self.out.push(m | 0x1b);
            self.out.extend_from_slice(&val.to_be_bytes());
        }
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.write_type_and_arg(0, v);
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_type_and_arg(0, u64::from(v));
    }

    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.write_type_and_arg(0, u64::from(v));
    }

    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.write_type_and_arg(0, u64::from(v));
    }

    #[inline]
    fn write_i64(&mut self, v: i64) {
        if v >= 0 {
            self.write_type_and_arg(0, v.cast_unsigned());
        } else {
            // CBOR major 1 encodes -1 - n, so n = -(v + 1) = (-1 - v) = !v as u64.
            self.write_type_and_arg(1, (!v).cast_unsigned());
        }
    }

    #[inline]
    fn write_i128(&mut self, v: i128) {
        if v >= 0 {
            if let Ok(u) = u64::try_from(v) {
                self.write_type_and_arg(0, u);
            } else {
                // RFC 8949 tag 2: positive bignum (minimal big-endian bytes).
                self.write_type_and_arg(6, 2);
                let be = v.cast_unsigned().to_be_bytes();
                let first = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
                self.write_bytes(&be[first..]);
            }
        } else {
            let n = (!v).cast_unsigned();
            if let Ok(u) = u64::try_from(n) {
                self.write_type_and_arg(1, u);
            } else {
                // RFC 8949 tag 3: negative bignum (-1 - n).
                self.write_type_and_arg(6, 3);
                let be = n.to_be_bytes();
                let first = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
                self.write_bytes(&be[first..]);
            }
        }
    }

    #[inline]
    fn write_bool(&mut self, v: bool) {
        self.out.push(if v { 0xf5 } else { 0xf4 });
    }

    #[inline]
    fn write_null(&mut self) {
        self.out.push(0xf6);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_type_and_arg(2, bytes.len() as u64);
        self.out.extend_from_slice(bytes);
    }

    #[inline]
    fn write_str(&mut self, s: &str) {
        self.write_type_and_arg(3, s.len() as u64);
        self.out.extend_from_slice(s.as_bytes());
    }

    #[inline]
    fn write_array_len(&mut self, len: usize) {
        self.write_type_and_arg(4, len as u64);
    }

    #[inline]
    fn write_map_len(&mut self, len: usize) {
        self.write_type_and_arg(5, len as u64);
    }

    #[inline]
    fn write_indef_map_start(&mut self) {
        self.out.push(0xbf);
    }

    #[inline]
    fn write_break(&mut self) {
        self.out.push(0xff);
    }

    #[inline]
    fn write_opt<T>(&mut self, opt: Option<&T>, f: impl FnOnce(&mut Self, &T)) {
        match opt {
            Some(v) => f(self, v),
            None => self.write_null(),
        }
    }

    #[inline]
    fn write_slice<T>(&mut self, slice: &[T], mut f: impl FnMut(&mut Self, &T)) {
        self.write_array_len(slice.len());
        for item in slice {
            f(self, item);
        }
    }

    #[inline]
    fn write_int_lit(&mut self, lit: &IntLit) {
        if let Some(v) = lit.as_i128().and_then(|v| i64::try_from(v).ok()) {
            self.write_i64(v);
        } else {
            let s = lit.0.to_string();
            self.write_str(&s);
        }
    }

    fn write_runtime_value(&mut self, v: &RuntimeValue) {
        match v {
            RuntimeValue::Null => self.write_null(),
            RuntimeValue::Bool(b) => self.write_bool(*b),
            RuntimeValue::Int(i) => self.write_i128(*i),
            RuntimeValue::Bytes(b) => self.write_bytes(b),
            RuntimeValue::String(s) => self.write_str(s),
            RuntimeValue::Array(arr) => self.write_slice(arr, Self::write_runtime_value),
            RuntimeValue::Object(map) => {
                self.write_map_len(map.len());
                for (k, val) in map {
                    self.write_str(k);
                    self.write_runtime_value(val);
                }
            }
        }
    }

    fn write_mpir(&mut self, ir: &MoonIr) {
        let extra = usize::from(ir.frontend.is_some())
            + usize::from(ir.debug_info.is_some())
            + usize::from(ir.capabilities.is_some())
            + usize::from(!ir.workflows.is_empty())
            + usize::from(ir.privacy.is_some())
            + usize::from(!ir.type_roles.is_empty());
        self.write_map_len(13 + extra);
        self.write_str("schema-version");
        self.write_u32(ir.schema_version);
        self.write_str("compiler-version");
        self.write_str(&ir.compiler_version);
        self.write_str("language-version");
        self.write_str(&ir.language_version);
        self.write_str("runtime-version");
        self.write_str(&ir.runtime_version);
        self.write_str("contracts");
        self.write_slice(&ir.contracts, Self::write_type_descriptor);
        self.write_str("ledger");
        self.write_slice(&ir.ledger, Self::write_ledger_field);
        self.write_str("witnesses");
        self.write_slice(&ir.witnesses, Self::write_witness);
        self.write_str("natives");
        self.write_slice(&ir.natives, Self::write_native);
        self.write_str("circuits");
        self.write_slice(&ir.circuits, Self::write_circuit_body);
        self.write_str("descriptors");
        self.write_map_len(ir.descriptors.len());
        for (k, td) in &ir.descriptors {
            self.write_str(k);
            self.write_type_descriptor(td);
        }
        self.write_str("constructor");
        self.write_constructor(&ir.constructor);
        self.write_str("external-contracts");
        self.write_slice(&ir.external_contracts, Self::write_runtime_value);
        self.write_str("pure-circuits");
        self.write_slice(&ir.pure_circuits, Self::write_runtime_value);
        if let Some(ref frontend) = ir.frontend {
            self.write_str("frontend");
            self.write_frontend_meta(frontend);
        }
        if let Some(ref debug_info) = ir.debug_info {
            self.write_str("debug-info");
            self.write_debug_info(debug_info);
        }
        if let Some(ref capabilities) = ir.capabilities {
            self.write_str("capabilities");
            self.write_capabilities_meta(capabilities);
        }
        if !ir.workflows.is_empty() {
            self.write_str("workflows");
            self.write_slice(&ir.workflows, Self::write_workflow_meta);
        }
        if let Some(ref privacy) = ir.privacy {
            self.write_str("privacy");
            self.write_privacy_meta(privacy);
        }
        if !ir.type_roles.is_empty() {
            self.write_str("type-roles");
            self.write_map_len(ir.type_roles.len());
            for (k, role) in &ir.type_roles {
                self.write_str(k);
                self.write_semantic_type_role(*role);
            }
        }
    }

    fn write_frontend_language(&mut self, lang: &FrontendLanguage) {
        match lang {
            FrontendLanguage::Compact => self.write_str("compact"),
            FrontendLanguage::Pact5 => self.write_str("pact5"),
            FrontendLanguage::Custom(name) => {
                self.write_map_len(1);
                self.write_str("custom");
                self.write_str(name);
            }
        }
    }

    fn write_frontend_meta(&mut self, fm: &FrontendMeta) {
        let len = 2
            + usize::from(fm.source_module.is_some())
            + usize::from(fm.source_hash.is_some())
            + usize::from(!fm.metadata.is_empty());
        self.write_map_len(len);
        self.write_str("language");
        self.write_frontend_language(&fm.language);
        self.write_str("frontend-version");
        self.write_str(&fm.frontend_version);
        if let Some(ref module) = fm.source_module {
            self.write_str("source-module");
            self.write_str(module);
        }
        if let Some(ref hash) = fm.source_hash {
            self.write_str("source-hash");
            self.write_str(hash);
        }
        if !fm.metadata.is_empty() {
            self.write_str("metadata");
            self.write_map_len(fm.metadata.len());
            for (k, v) in &fm.metadata {
                self.write_str(k);
                self.write_str(v);
            }
        }
    }

    fn write_source_span(&mut self, span: &SourceSpan) {
        let len = 4 + usize::from(span.file.is_some());
        self.write_map_len(len);
        if let Some(ref file) = span.file {
            self.write_str("file");
            self.write_str(file);
        }
        self.write_str("start-line");
        self.write_u32(span.start_line);
        self.write_str("start-col");
        self.write_u32(span.start_col);
        self.write_str("end-line");
        self.write_u32(span.end_line);
        self.write_str("end-col");
        self.write_u32(span.end_col);
    }

    fn write_debug_info(&mut self, di: &DebugInfo) {
        let len = usize::from(!di.sources.is_empty())
            + usize::from(!di.circuit_spans.is_empty())
            + usize::from(!di.field_spans.is_empty())
            + usize::from(!di.return_spans.is_empty());
        self.write_map_len(len);
        if !di.sources.is_empty() {
            self.write_str("sources");
            self.write_slice(&di.sources, |e, s| e.write_str(s));
        }
        if !di.circuit_spans.is_empty() {
            self.write_str("circuit-spans");
            self.write_map_len(di.circuit_spans.len());
            for (k, span) in &di.circuit_spans {
                self.write_str(k);
                self.write_source_span(span);
            }
        }
        if !di.field_spans.is_empty() {
            self.write_str("field-spans");
            self.write_map_len(di.field_spans.len());
            for (k, span) in &di.field_spans {
                self.write_str(k);
                self.write_source_span(span);
            }
        }
        if !di.return_spans.is_empty() {
            self.write_str("return-spans");
            self.write_map_len(di.return_spans.len());
            for (k, span) in &di.return_spans {
                self.write_str(k);
                self.write_source_span(span);
            }
        }
    }

    fn write_governance_spec(&mut self, gov: &GovernanceSpec) {
        match gov {
            GovernanceSpec::Keyset { name } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("keyset");
                self.write_str("name");
                self.write_str(name);
            }
            GovernanceSpec::Capability { name } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("capability");
                self.write_str("name");
                self.write_str(name);
            }
            GovernanceSpec::Custom { description } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("custom");
                self.write_str("description");
                self.write_str(description);
            }
        }
    }

    fn write_capability_kind(&mut self, kind: CapabilityKind) {
        let s = match kind {
            CapabilityKind::Basic => "basic",
            CapabilityKind::Managed => "managed",
            CapabilityKind::Event => "event",
        };
        self.write_str(s);
    }

    fn write_capability_def(&mut self, cap: &CapabilityDef) {
        let len = 2
            + usize::from(!cap.arguments.is_empty())
            + usize::from(cap.managed_param.is_some())
            + usize::from(cap.manager_circuit.is_some())
            + usize::from(!cap.composes.is_empty());
        self.write_map_len(len);
        self.write_str("name");
        self.write_str(&cap.name);
        self.write_str("kind");
        self.write_capability_kind(cap.kind);
        if !cap.arguments.is_empty() {
            self.write_str("arguments");
            self.write_slice(&cap.arguments, Self::write_argument);
        }
        if let Some(ref param) = cap.managed_param {
            self.write_str("managed-param");
            self.write_str(param);
        }
        if let Some(ref manager) = cap.manager_circuit {
            self.write_str("manager-circuit");
            self.write_str(manager);
        }
        if !cap.composes.is_empty() {
            self.write_str("composes");
            self.write_slice(&cap.composes, |e, s| e.write_str(s));
        }
    }

    fn write_circuit_cap_usage(&mut self, usage: &CircuitCapUsage) {
        let len = usize::from(!usage.acquires.is_empty())
            + usize::from(!usage.requires.is_empty())
            + usize::from(!usage.emits.is_empty());
        self.write_map_len(len);
        if !usage.acquires.is_empty() {
            self.write_str("acquires");
            self.write_slice(&usage.acquires, |e, s| e.write_str(s));
        }
        if !usage.requires.is_empty() {
            self.write_str("requires");
            self.write_slice(&usage.requires, |e, s| e.write_str(s));
        }
        if !usage.emits.is_empty() {
            self.write_str("emits");
            self.write_slice(&usage.emits, |e, s| e.write_str(s));
        }
    }

    fn write_capabilities_meta(&mut self, caps: &CapabilitiesMeta) {
        let len = usize::from(caps.governance.is_some())
            + usize::from(!caps.capabilities.is_empty())
            + usize::from(!caps.circuit_usage.is_empty());
        self.write_map_len(len);
        if let Some(ref gov) = caps.governance {
            self.write_str("governance");
            self.write_governance_spec(gov);
        }
        if !caps.capabilities.is_empty() {
            self.write_str("capabilities");
            self.write_slice(&caps.capabilities, Self::write_capability_def);
        }
        if !caps.circuit_usage.is_empty() {
            self.write_str("circuit-usage");
            self.write_map_len(caps.circuit_usage.len());
            for (k, usage) in &caps.circuit_usage {
                self.write_str(k);
                self.write_circuit_cap_usage(usage);
            }
        }
    }

    fn write_workflow_step_meta(&mut self, step: &WorkflowStepMeta) {
        let len = 2
            + usize::from(step.rollback_circuit.is_some())
            + usize::from(step.entity.is_some())
            + usize::from(!step.yields.is_empty());
        self.write_map_len(len);
        self.write_str("index");
        self.write_u32(step.index);
        self.write_str("circuit");
        self.write_str(&step.circuit);
        if let Some(ref rollback) = step.rollback_circuit {
            self.write_str("rollback-circuit");
            self.write_str(rollback);
        }
        if let Some(ref entity) = step.entity {
            self.write_str("entity");
            self.write_str(entity);
        }
        if !step.yields.is_empty() {
            self.write_str("yields");
            self.write_slice(&step.yields, |e, s| e.write_str(s));
        }
    }

    fn write_workflow_meta(&mut self, wf: &WorkflowMeta) {
        let len = 1 + usize::from(!wf.steps.is_empty());
        self.write_map_len(len);
        self.write_str("name");
        self.write_str(&wf.name);
        if !wf.steps.is_empty() {
            self.write_str("steps");
            self.write_slice(&wf.steps, Self::write_workflow_step_meta);
        }
    }

    fn write_privacy_class(&mut self, cls: PrivacyClass) {
        let s = match cls {
            PrivacyClass::Public => "public",
            PrivacyClass::Private => "private",
            PrivacyClass::Shielded => "shielded",
            PrivacyClass::Disclosed => "disclosed",
        };
        self.write_str(s);
    }

    fn write_field_role(&mut self, role: FieldRole) {
        let s = match role {
            FieldRole::State => "state",
            FieldRole::Commitment => "commitment",
            FieldRole::Nullifier => "nullifier",
            FieldRole::Ciphertext => "ciphertext",
            FieldRole::Authority => "authority",
            FieldRole::Balance => "balance",
        };
        self.write_str(s);
    }

    fn write_circuit_bounds_meta(&mut self, bounds: &CircuitBoundsMeta) {
        let len = usize::from(bounds.max_constraints.is_some())
            + usize::from(bounds.max_public_inputs.is_some())
            + usize::from(bounds.max_witness_elements.is_some());
        self.write_map_len(len);
        if let Some(v) = bounds.max_constraints {
            self.write_str("max-constraints");
            self.write_u64(v);
        }
        if let Some(v) = bounds.max_public_inputs {
            self.write_str("max-public-inputs");
            self.write_u32(v);
        }
        if let Some(v) = bounds.max_witness_elements {
            self.write_str("max-witness-elements");
            self.write_u32(v);
        }
    }

    fn write_privacy_meta(&mut self, priv_meta: &PrivacyMeta) {
        let len = usize::from(!priv_meta.field_classes.is_empty())
            + usize::from(!priv_meta.field_roles.is_empty())
            + usize::from(!priv_meta.circuit_bounds.is_empty());
        self.write_map_len(len);
        if !priv_meta.field_classes.is_empty() {
            self.write_str("field-classes");
            self.write_map_len(priv_meta.field_classes.len());
            for (k, cls) in &priv_meta.field_classes {
                self.write_str(k);
                self.write_privacy_class(*cls);
            }
        }
        if !priv_meta.field_roles.is_empty() {
            self.write_str("field-roles");
            self.write_map_len(priv_meta.field_roles.len());
            for (k, role) in &priv_meta.field_roles {
                self.write_str(k);
                self.write_field_role(*role);
            }
        }
        if !priv_meta.circuit_bounds.is_empty() {
            self.write_str("circuit-bounds");
            self.write_map_len(priv_meta.circuit_bounds.len());
            for (k, bounds) in &priv_meta.circuit_bounds {
                self.write_str(k);
                self.write_circuit_bounds_meta(bounds);
            }
        }
    }

    fn write_semantic_type_role(&mut self, role: SemanticTypeRole) {
        match role {
            SemanticTypeRole::FixedDecimal { scale, signed } => {
                self.write_map_len(3);
                self.write_str("role");
                self.write_str("fixed-decimal");
                self.write_str("scale");
                self.write_u8(scale);
                self.write_str("signed");
                self.write_bool(signed);
            }
            SemanticTypeRole::SignedInt { bits } => {
                self.write_map_len(2);
                self.write_str("role");
                self.write_str("signed-int");
                self.write_str("bits");
                self.write_u16(bits);
            }
            SemanticTypeRole::BoundedList { max_len } => {
                self.write_map_len(2);
                self.write_str("role");
                self.write_str("bounded-list");
                self.write_str("max-len");
                self.write_u32(max_len);
            }
            SemanticTypeRole::Guard => {
                self.write_map_len(1);
                self.write_str("role");
                self.write_str("guard");
            }
            SemanticTypeRole::Timestamp => {
                self.write_map_len(1);
                self.write_str("role");
                self.write_str("timestamp");
            }
        }
    }

    fn write_field_type(&mut self, ft: FieldType) {
        let s = match ft {
            FieldType::Field => "Field",
            FieldType::JubjubScalar => "JubjubScalar",
            FieldType::Secp256k1Base => "Secp256k1Base",
            FieldType::Secp256k1Scalar => "Secp256k1Scalar",
            FieldType::Secp256r1Base => "Secp256r1Base",
            FieldType::Secp256r1Scalar => "Secp256r1Scalar",
            FieldType::Curve25519Base => "Curve25519Base",
            FieldType::Curve25519Scalar => "Curve25519Scalar",
        };
        self.write_str(s);
    }

    #[allow(clippy::too_many_lines)]
    fn write_type_descriptor(&mut self, td: &TypeDescriptor) {
        let unit = |enc: &mut Self, name: &str| {
            enc.write_map_len(1);
            enc.write_str("type-name");
            enc.write_str(name);
        };
        match td {
            TypeDescriptor::Boolean => unit(self, "Boolean"),
            TypeDescriptor::Field => unit(self, "Field"),
            TypeDescriptor::JubjubScalar => unit(self, "JubjubScalar"),
            TypeDescriptor::Secp256k1Base => unit(self, "Secp256k1Base"),
            TypeDescriptor::Secp256k1Scalar => unit(self, "Secp256k1Scalar"),
            TypeDescriptor::Secp256r1Base => unit(self, "Secp256r1Base"),
            TypeDescriptor::Secp256r1Scalar => unit(self, "Secp256r1Scalar"),
            TypeDescriptor::Curve25519Base => unit(self, "Curve25519Base"),
            TypeDescriptor::Curve25519Scalar => unit(self, "Curve25519Scalar"),
            TypeDescriptor::JubjubPoint => unit(self, "JubjubPoint"),
            TypeDescriptor::Secp256k1Point => unit(self, "Secp256k1Point"),
            TypeDescriptor::Secp256r1Point => unit(self, "Secp256r1Point"),
            TypeDescriptor::Curve25519Point => unit(self, "Curve25519Point"),
            TypeDescriptor::Unknown => unit(self, "Unknown"),
            TypeDescriptor::Counter => unit(self, "Counter"),
            TypeDescriptor::Uint {
                maxval,
                alignment_bytes,
            } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Uint");
                self.write_str("maxval");
                self.write_int_lit(maxval);
                self.write_str("alignment-bytes");
                self.write_opt(alignment_bytes.as_ref(), |e, &v| e.write_u32(v));
            }
            TypeDescriptor::Bytes { length } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("Bytes");
                self.write_str("length");
                self.write_u32(*length);
            }
            TypeDescriptor::Opaque { ts_type } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("Opaque");
                self.write_str("tsType");
                self.write_str(ts_type);
            }
            TypeDescriptor::Vector { length, elt_type } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Vector");
                self.write_str("length");
                self.write_u32(*length);
                self.write_str("type");
                self.write_type_descriptor(elt_type);
            }
            TypeDescriptor::Tuple { types } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("Tuple");
                self.write_str("types");
                self.write_slice(types, Self::write_type_descriptor);
            }
            TypeDescriptor::Struct { name, elements } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Struct");
                self.write_str("name");
                self.write_str(name);
                self.write_str("elements");
                self.write_slice(elements, Self::write_struct_field);
            }
            TypeDescriptor::Enum { name, elements } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Enum");
                self.write_str("name");
                self.write_str(name);
                self.write_str("elements");
                self.write_slice(elements, |e, s| e.write_str(s));
            }
            TypeDescriptor::Alias { name, of } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Alias");
                self.write_str("name");
                self.write_str(name);
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            TypeDescriptor::Contract { name, circuits } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Contract");
                self.write_str("name");
                self.write_str(name);
                self.write_str("circuits");
                self.write_slice(circuits, Self::write_contract_circuit_sig);
            }
            TypeDescriptor::Cell { of } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("Cell");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            TypeDescriptor::Map { key, value } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("Map");
                self.write_str("key");
                self.write_type_descriptor(key);
                self.write_str("value");
                self.write_type_descriptor(value);
            }
            TypeDescriptor::Set { of } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("Set");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            TypeDescriptor::List { of } => {
                self.write_map_len(2);
                self.write_str("type-name");
                self.write_str("List");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            TypeDescriptor::MerkleTree { depth, of } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("MerkleTree");
                self.write_str("depth");
                self.write_int_lit(depth);
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            TypeDescriptor::HistoricMerkleTree { depth, of } => {
                self.write_map_len(3);
                self.write_str("type-name");
                self.write_str("HistoricMerkleTree");
                self.write_str("depth");
                self.write_int_lit(depth);
                self.write_str("type");
                self.write_type_descriptor(of);
            }
        }
    }

    fn write_struct_field(&mut self, sf: &StructField) {
        self.write_map_len(2);
        self.write_str("name");
        self.write_str(&sf.name);
        self.write_str("type");
        self.write_type_descriptor(&sf.field_type);
    }

    fn write_contract_circuit_sig(&mut self, sig: &ContractCircuitSig) {
        self.write_map_len(3);
        self.write_str("name");
        self.write_str(&sig.name);
        self.write_str("argument-types");
        self.write_slice(&sig.argument_types, Self::write_type_descriptor);
        self.write_str("result-type");
        self.write_type_descriptor(&sig.result_type);
    }

    fn write_ledger_field(&mut self, lf: &LedgerField) {
        // Serde's `#[serde(flatten)]` emits an indefinite-length map in CBOR;
        // match byte-for-byte for `ir_sha256` stability.
        self.write_indef_map_start();
        self.write_str("name");
        self.write_str(&lf.name);
        self.write_str("index");
        if lf.index.len() == 1 {
            self.write_u32(lf.index[0]);
        } else {
            self.write_slice(&lf.index, |e, &n| e.write_u32(n));
        }
        self.write_str("exported");
        self.write_bool(lf.exported);
        self.write_str("storage");
        match &lf.storage {
            Storage::Counter => self.write_str("Counter"),
            Storage::Cell { of } => {
                self.write_str("Cell");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            Storage::Map { key, value } => {
                self.write_str("Map");
                self.write_str("key");
                self.write_type_descriptor(key);
                self.write_str("value");
                self.write_type_descriptor(value);
            }
            Storage::Set { of } => {
                self.write_str("Set");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            Storage::List { of } => {
                self.write_str("List");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            Storage::MerkleTree { of } => {
                self.write_str("MerkleTree");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
            Storage::HistoricMerkleTree { of } => {
                self.write_str("HistoricMerkleTree");
                self.write_str("type");
                self.write_type_descriptor(of);
            }
        }
        self.write_break();
    }

    fn write_argument(&mut self, a: &Argument) {
        self.write_map_len(2);
        self.write_str("name");
        self.write_str(&a.name);
        self.write_str("type");
        self.write_type_descriptor(&a.arg_type);
    }

    fn write_witness(&mut self, w: &Witness) {
        self.write_map_len(3);
        self.write_str("name");
        self.write_str(&w.name);
        self.write_str("arguments");
        self.write_slice(&w.arguments, Self::write_argument);
        self.write_str("result-type");
        self.write_type_descriptor(&w.result_type);
    }

    fn write_native(&mut self, n: &Native) {
        let extra = usize::from(n.intrinsic.is_some());
        self.write_map_len(6 + extra);
        self.write_str("name");
        self.write_str(&n.name);
        self.write_str("internal-uniq");
        self.write_opt(n.internal_uniq.as_ref(), |e, &v| e.write_u64(v));
        self.write_str("host-symbol");
        self.write_str(&n.host_symbol);
        if let Some(ref intrinsic) = n.intrinsic {
            self.write_str("intrinsic");
            self.write_str(intrinsic);
        }
        self.write_str("class");
        self.write_str(&n.class);
        self.write_str("arguments");
        self.write_slice(&n.arguments, Self::write_argument);
        self.write_str("result-type");
        self.write_type_descriptor(&n.result_type);
    }

    fn write_constructor(&mut self, c: &Constructor) {
        self.write_map_len(5);
        self.write_str("arguments");
        self.write_slice(&c.arguments, Self::write_argument);
        self.write_str("initial-state");
        self.write_state_value(&c.initial_state);
        self.write_str("init-ops");
        self.write_slice(&c.init_ops, Self::write_expression);
        self.write_str("register-operations");
        self.write_slice(&c.register_operations, |e, s| e.write_str(s));
        self.write_str("body");
        self.write_statement(&c.body);
    }

    fn write_circuit_body(&mut self, c: &CircuitBody) {
        self.write_map_len(9);
        self.write_str("name");
        self.write_str(&c.name);
        self.write_str("internal-name");
        self.write_str(&c.internal_name);
        self.write_str("internal-uniq");
        self.write_opt(c.internal_uniq.as_ref(), |e, &v| e.write_u64(v));
        self.write_str("exported");
        self.write_bool(c.exported);
        self.write_str("pure");
        self.write_bool(c.pure);
        self.write_str("proof");
        self.write_bool(c.proof);
        self.write_str("arguments");
        self.write_slice(&c.arguments, Self::write_argument);
        self.write_str("result-type");
        self.write_type_descriptor(&c.result_type);
        self.write_str("body");
        self.write_statement(&c.body);
    }

    fn write_binding_target(&mut self, b: &BindingTarget) {
        self.write_map_len(2);
        self.write_str("name");
        self.write_str(&b.name);
        self.write_str("type");
        self.write_type_descriptor(&b.binding_type);
    }

    fn write_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Seq { items } => {
                self.write_map_len(2);
                self.write_str("stmt");
                self.write_str("seq");
                self.write_str("items");
                self.write_slice(items, Self::write_statement);
            }
            Statement::If { cond, then, r#else } => {
                self.write_map_len(4);
                self.write_str("stmt");
                self.write_str("if");
                self.write_str("cond");
                self.write_expression(cond);
                self.write_str("then");
                self.write_statement(then);
                self.write_str("else");
                self.write_opt(r#else.as_deref(), Self::write_statement);
            }
            Statement::Const { binding, value } => {
                self.write_map_len(3);
                self.write_str("stmt");
                self.write_str("const");
                self.write_str("binding");
                self.write_binding_target(binding);
                self.write_str("value");
                self.write_expression(value);
            }
            Statement::ConstDestructure { bindings } => {
                self.write_map_len(2);
                self.write_str("stmt");
                self.write_str("const-destructure");
                self.write_str("bindings");
                self.write_slice(bindings, Self::write_binding_target);
            }
            Statement::Expr { value } => {
                self.write_map_len(2);
                self.write_str("stmt");
                self.write_str("expr");
                self.write_str("value");
                self.write_expression(value);
            }
            Statement::Unimplemented => {
                self.write_map_len(1);
                self.write_str("stmt");
                self.write_str("unimplemented");
            }
            Statement::Noop => {
                self.write_map_len(1);
                self.write_str("stmt");
                self.write_str("noop");
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn write_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Literal { value } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("literal");
                self.write_str("value");
                self.write_runtime_value(value);
            }
            Expression::Var { name } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("var");
                self.write_str("name");
                self.write_str(name);
            }
            Expression::Default { of_type } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("default");
                self.write_str("type");
                self.write_type_descriptor(of_type);
            }
            Expression::If { cond, then, r#else } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("if");
                self.write_str("cond");
                self.write_expression(cond);
                self.write_str("then");
                self.write_expression(then);
                self.write_str("else");
                self.write_expression(r#else);
            }
            Expression::EltRef {
                value,
                field,
                index,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("elt-ref");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("field");
                self.write_str(field);
                self.write_str("index");
                self.write_int_lit(index);
            }
            Expression::EnumRef { of_type, variant } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("enum-ref");
                self.write_str("type");
                self.write_type_descriptor(of_type);
                self.write_str("variant");
                self.write_str(variant);
            }
            Expression::Tuple { items } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("tuple");
                self.write_str("items");
                self.write_slice(items, Self::write_tuple_item);
            }
            Expression::Vector { items } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("vector");
                self.write_str("items");
                self.write_slice(items, Self::write_tuple_item);
            }
            Expression::TupleRef { value, index } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("tuple-ref");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("index");
                self.write_int_lit(index);
            }
            Expression::TupleSlice {
                value,
                start,
                length,
                result_type,
            } => {
                self.write_map_len(5);
                self.write_str("expr");
                self.write_str("tuple-slice");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("start");
                self.write_int_lit(start);
                self.write_str("length");
                self.write_int_lit(length);
                self.write_str("result-type");
                self.write_type_descriptor(result_type);
            }
            Expression::VectorRef {
                value,
                index,
                result_type,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("vector-ref");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("index");
                self.write_expression(index);
                self.write_str("result-type");
                self.write_type_descriptor(result_type);
            }
            Expression::VectorSlice {
                value,
                start,
                length,
                result_type,
            } => {
                self.write_map_len(5);
                self.write_str("expr");
                self.write_str("vector-slice");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("start");
                self.write_expression(start);
                self.write_str("length");
                self.write_int_lit(length);
                self.write_str("result-type");
                self.write_type_descriptor(result_type);
            }
            Expression::BytesRef {
                value,
                index,
                result_type,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("bytes-ref");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("index");
                self.write_expression(index);
                self.write_str("result-type");
                self.write_type_descriptor(result_type);
            }
            Expression::BytesSlice {
                value,
                start,
                length,
                result_type,
            } => {
                self.write_map_len(5);
                self.write_str("expr");
                self.write_str("bytes-slice");
                self.write_str("value");
                self.write_expression(value);
                self.write_str("start");
                self.write_expression(start);
                self.write_str("length");
                self.write_int_lit(length);
                self.write_str("result-type");
                self.write_type_descriptor(result_type);
            }
            Expression::Binop {
                op,
                bits,
                of_type,
                left,
                right,
            } => {
                self.write_map_len(6);
                self.write_str("expr");
                self.write_str("binop");
                self.write_str("op");
                self.write_str(op);
                self.write_str("bits");
                self.write_opt(bits.as_ref(), |e, &v| e.write_u32(v));
                self.write_str("type");
                self.write_opt(of_type.as_ref(), Self::write_type_descriptor);
                self.write_str("left");
                self.write_expression(left);
                self.write_str("right");
                self.write_expression(right);
            }
            Expression::Eq {
                of_type,
                left,
                right,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("eq");
                self.write_str("type");
                self.write_opt(of_type.as_ref(), Self::write_type_descriptor);
                self.write_str("left");
                self.write_expression(left);
                self.write_str("right");
                self.write_expression(right);
            }
            Expression::Neq {
                of_type,
                left,
                right,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("neq");
                self.write_str("type");
                self.write_opt(of_type.as_ref(), Self::write_type_descriptor);
                self.write_str("left");
                self.write_expression(left);
                self.write_str("right");
                self.write_expression(right);
            }
            Expression::And { left, right } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("and");
                self.write_str("left");
                self.write_expression(left);
                self.write_str("right");
                self.write_expression(right);
            }
            Expression::Or { left, right } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("or");
                self.write_str("left");
                self.write_expression(left);
                self.write_str("right");
                self.write_expression(right);
            }
            Expression::Not { value } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("not");
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::Assign { name, value } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("assign");
                self.write_str("name");
                self.write_str(name);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::Call {
                function,
                function_uniq,
                arguments,
                span,
            } => {
                self.write_map_len(4 + usize::from(span.is_some()));
                self.write_str("expr");
                self.write_str("call");
                self.write_str("function");
                self.write_str(function);
                self.write_str("function-uniq");
                self.write_opt(function_uniq.as_ref(), |e, &v| e.write_u64(v));
                self.write_str("arguments");
                self.write_slice(arguments, Self::write_expression);
                if let Some(span) = span {
                    self.write_str("span");
                    self.write_source_span(span);
                }
            }
            Expression::New { of_type, arguments } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("new");
                self.write_str("type");
                self.write_type_descriptor(of_type);
                self.write_str("arguments");
                self.write_slice(arguments, Self::write_expression);
            }
            Expression::Seq { items } => {
                self.write_map_len(2);
                self.write_str("expr");
                self.write_str("seq");
                self.write_str("items");
                self.write_slice(items, Self::write_expression);
            }
            Expression::Cast { to, value } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("cast");
                self.write_str("to");
                self.write_type_descriptor(to);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::SafeCast { to, from, value } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("safe-cast");
                self.write_str("to");
                self.write_type_descriptor(to);
                self.write_str("from");
                self.write_type_descriptor(from);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::DowncastUnsigned {
                from_bits,
                to_bits,
                value,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("downcast-unsigned");
                self.write_str("from-bits");
                self.write_opt(from_bits.as_ref(), Self::write_int_lit);
                self.write_str("to-bits");
                self.write_int_lit(to_bits);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::FieldToBytes {
                length,
                field_type,
                value,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("field->bytes");
                self.write_str("length");
                self.write_u32(*length);
                self.write_str("field-type");
                self.write_opt(field_type.as_ref(), |e, &ft| e.write_field_type(ft));
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::CastToField {
                field_type,
                from,
                value,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("cast-to-field");
                self.write_str("field-type");
                self.write_field_type(*field_type);
                self.write_str("from");
                self.write_type_descriptor(from);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::CastFromField {
                maxval,
                field_type,
                value,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("cast-from-field");
                self.write_str("maxval");
                self.write_int_lit(maxval);
                self.write_str("field-type");
                self.write_field_type(*field_type);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::Emit {
                event_version,
                event_tag,
                payload_length,
                payload,
                vm_ops,
                span,
            } => {
                self.write_map_len(6 + usize::from(span.is_some()));
                self.write_str("expr");
                self.write_str("emit");
                self.write_str("event-version");
                self.write_u32(*event_version);
                self.write_str("event-tag");
                self.write_u32(*event_tag);
                self.write_str("payload-length");
                self.write_u32(*payload_length);
                self.write_str("payload");
                self.write_expression(payload);
                self.write_str("vm-ops");
                self.write_slice(vm_ops, Self::write_vm_instr);
                if let Some(span) = span {
                    self.write_str("span");
                    self.write_source_span(span);
                }
            }
            Expression::CastFromBytes { to, length, value } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("cast-from-bytes");
                self.write_str("to");
                self.write_type_descriptor(to);
                self.write_str("length");
                self.write_u32(*length);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::VectorToBytes { length, value } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("vector->bytes");
                self.write_str("length");
                self.write_u32(*length);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::BytesToVector { length, value } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("bytes->vector");
                self.write_str("length");
                self.write_u32(*length);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::CastFromEnum { from, to, value } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("cast-from-enum");
                self.write_str("from");
                self.write_type_descriptor(from);
                self.write_str("to");
                self.write_type_descriptor(to);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::CastToEnum { from, to, value } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("cast-to-enum");
                self.write_str("from");
                self.write_type_descriptor(from);
                self.write_str("to");
                self.write_type_descriptor(to);
                self.write_str("value");
                self.write_expression(value);
            }
            Expression::Assert { cond, message } => {
                self.write_map_len(3);
                self.write_str("expr");
                self.write_str("assert");
                self.write_str("cond");
                self.write_expression(cond);
                self.write_str("message");
                self.write_str(message);
            }
            Expression::Map {
                length,
                function,
                arguments,
            } => {
                self.write_map_len(4);
                self.write_str("expr");
                self.write_str("map");
                self.write_str("length");
                self.write_int_lit(length);
                self.write_str("function");
                self.write_runtime_value(function);
                self.write_str("arguments");
                self.write_slice(arguments, Self::write_runtime_value);
            }
            Expression::Fold {
                length,
                function,
                initial,
                arguments,
            } => {
                self.write_map_len(5);
                self.write_str("expr");
                self.write_str("fold");
                self.write_str("length");
                self.write_int_lit(length);
                self.write_str("function");
                self.write_runtime_value(function);
                self.write_str("initial");
                self.write_runtime_value(initial);
                self.write_str("arguments");
                self.write_slice(arguments, Self::write_runtime_value);
            }
            Expression::AdtOp(inv) => {
                // Definite map of the tag and every AdtOpInvocation field
                // serde writes (`span` only when set), as serde's
                // `TaggedSerializer::serialize_struct` does (len + 1).
                self.write_map_len(11 + usize::from(inv.span.is_some()));
                self.write_str("expr");
                self.write_str("adt-op");
                self.write_str("adt");
                self.write_str(&inv.adt);
                self.write_str("operation");
                self.write_str(&inv.operation);
                self.write_str("op-class");
                self.write_str(&inv.op_class);
                self.write_str("op-class-coin-index");
                self.write_opt(inv.op_class_coin_index.as_ref(), |e, &v| e.write_u32(v));
                self.write_str("op-class-recipient-index");
                self.write_opt(inv.op_class_recipient_index.as_ref(), |e, &v| {
                    e.write_u32(v);
                });
                self.write_str("field");
                self.write_opt(inv.field.as_ref(), |e, s| e.write_str(s));
                self.write_str("field-path");
                self.write_slice(&inv.field_path, Self::write_path_element);
                self.write_str("arguments");
                self.write_slice(&inv.arguments, Self::write_expression);
                self.write_str("result-type");
                self.write_type_descriptor(&inv.result_type);
                self.write_str("vm-ops");
                self.write_slice(&inv.vm_ops, Self::write_vm_instr);
                if let Some(span) = &inv.span {
                    self.write_str("span");
                    self.write_source_span(span);
                }
            }
            Expression::ContractCall {
                circuit,
                address,
                address_type,
                arguments,
                span,
            } => {
                self.write_map_len(5 + usize::from(span.is_some()));
                self.write_str("expr");
                self.write_str("contract-call");
                self.write_str("circuit");
                self.write_str(circuit);
                self.write_str("address");
                self.write_expression(address);
                self.write_str("address-type");
                self.write_type_descriptor(address_type);
                self.write_str("arguments");
                self.write_slice(arguments, Self::write_expression);
                if let Some(span) = span {
                    self.write_str("span");
                    self.write_source_span(span);
                }
            }
            Expression::Unimplemented => {
                self.write_map_len(1);
                self.write_str("expr");
                self.write_str("unimplemented");
            }
        }
    }

    fn write_tuple_item(&mut self, ti: &TupleItem) {
        self.write_map_len(3);
        self.write_str("kind");
        self.write_str(&ti.kind);
        self.write_str("length");
        self.write_opt(ti.length.as_ref(), Self::write_int_lit);
        self.write_str("value");
        self.write_expression(&ti.value);
    }

    fn write_path_element(&mut self, pe: &PathElement) {
        match pe {
            PathElement::Literal { index } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("literal");
                self.write_str("index");
                self.write_u32(*index);
            }
            PathElement::Expr { of_type, value } => {
                self.write_map_len(3);
                self.write_str("kind");
                self.write_str("expr");
                self.write_str("type");
                self.write_type_descriptor(of_type);
                self.write_str("value");
                self.write_expression(value);
            }
        }
    }

    fn write_vm_instr(&mut self, vm: &VmInstr) {
        self.write_map_len(vm.0.len());
        for (k, v) in &vm.0 {
            self.write_str(k);
            self.write_runtime_value(v);
        }
    }

    fn write_state_value(&mut self, sv: &StateValue) {
        match sv {
            StateValue::Null => {
                self.write_map_len(1);
                self.write_str("kind");
                self.write_str("null");
            }
            StateValue::Cell { descriptor, value } => {
                self.write_map_len(3);
                self.write_str("kind");
                self.write_str("cell");
                self.write_str("descriptor");
                self.write_opt(descriptor.as_ref(), |e, s| e.write_str(s));
                self.write_str("value");
                self.write_runtime_value(value);
            }
            StateValue::CellExpr { descriptor, value } => {
                self.write_map_len(3);
                self.write_str("kind");
                self.write_str("cell-expr");
                self.write_str("descriptor");
                self.write_opt(descriptor.as_ref(), |e, s| e.write_str(s));
                self.write_str("value");
                self.write_expression(value);
            }
            StateValue::Array { items } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("array");
                self.write_str("items");
                self.write_slice(items, Self::write_state_value);
            }
            StateValue::Map { entries } => {
                self.write_map_len(2);
                self.write_str("kind");
                self.write_str("map");
                self.write_str("entries");
                self.write_slice(entries, Self::write_map_entry);
            }
            StateValue::MerkleTree { depth, entries } => {
                self.write_map_len(3);
                self.write_str("kind");
                self.write_str("merkle-tree");
                self.write_str("depth");
                self.write_int_lit(depth);
                self.write_str("entries");
                self.write_slice(entries, Self::write_map_entry);
            }
        }
    }

    fn write_map_entry(&mut self, me: &MapEntry) {
        self.write_map_len(2);
        self.write_str("key");
        self.write_state_value(&me.key);
        self.write_str("value");
        self.write_state_value(&me.value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbor_bignum_tag2_and_tag3_round_trip_i128_and_runtime_value() {
        let cases = [
            i128::MIN,
            -(1i128 << 64) - 1,
            -i128::from(u64::MAX) - 1,
            -1,
            0,
            i128::from(u64::MAX),
            i128::from(u64::MAX) + 1,
            i128::MAX,
        ];

        for &val in &cases {
            let mut buf = Vec::new();
            let mut enc = CborEncoder { out: &mut buf };
            enc.write_i128(val);

            let mut dec_i128 = CborSlice::new(&buf);
            assert_eq!(dec_i128.read_i128().unwrap(), val, "read_i128 for {val}");

            let mut dec_rv = CborSlice::new(&buf);
            assert_eq!(
                dec_rv.read_runtime_value().unwrap(),
                RuntimeValue::Int(val),
                "read_runtime_value for {val}"
            );
        }
    }

    #[test]
    fn cbor_bignum_tag2_and_tag3_reject_overflow() {
        // Tag 2 with 2^127 (0x80 followed by 15 zero bytes) exceeds i128::MAX.
        let mut pos_overflow = vec![0xc2, 0x50, 0x80];
        pos_overflow.extend_from_slice(&[0u8; 15]);
        assert!(CborSlice::new(&pos_overflow).read_i128().is_err());
        assert!(CborSlice::new(&pos_overflow).read_runtime_value().is_err());

        // Tag 3 with 2^127 (-1 - 2^127) is less than i128::MIN.
        let mut neg_overflow = vec![0xc3, 0x50, 0x80];
        neg_overflow.extend_from_slice(&[0u8; 15]);
        assert!(CborSlice::new(&neg_overflow).read_i128().is_err());
        assert!(CborSlice::new(&neg_overflow).read_runtime_value().is_err());

        // Tag 2 with 17 non-zero bytes exceeds 128 bits.
        let mut too_wide = vec![0xc2, 0x51, 0x01];
        too_wide.extend_from_slice(&[0u8; 16]);
        assert!(CborSlice::new(&too_wide).read_i128().is_err());
        assert!(CborSlice::new(&too_wide).read_runtime_value().is_err());
    }

    #[test]
    fn explicit_null_on_workflows_and_type_roles_decodes_to_empty() {
        let mut buf = Vec::new();
        let mut enc = CborEncoder { out: &mut buf };
        enc.write_map_len(7);
        enc.write_str("schema-version");
        enc.write_u32(3);
        enc.write_str("compiler-version");
        enc.write_str("0.1.0");
        enc.write_str("language-version");
        enc.write_str("0.1.0");
        enc.write_str("runtime-version");
        enc.write_str("0.1.0");
        enc.write_str("constructor");
        enc.write_constructor(&Constructor::default());
        enc.write_str("workflows");
        enc.write_null();
        enc.write_str("type-roles");
        enc.write_null();

        let decoded = decode_mpir_slice(&buf).expect("explicit null fields must decode");
        assert_eq!(decoded.workflows, Vec::new());
        assert!(decoded.type_roles.is_empty());
    }
}
