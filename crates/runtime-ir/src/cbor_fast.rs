//! Zero-copy single-pass RFC 8949 CBOR decoder for [`RuntimeIr`].
//!
//! Why this exists instead of `ciborium::de::from_reader`:
//! 1. `RuntimeIr` has six internally-tagged Serde enums (`Statement`,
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
    AdtOpInvocation, Argument, BindingTarget, CircuitBody, Constructor, ContractCircuitSig,
    Expression, FieldType, IntLit, LedgerField, MapEntry, Native, PathElement, RuntimeIr,
    StateValue, Statement, Storage, StructField, TupleItem, TypeDescriptor, VmInstr, Witness,
};
use crate::value::RuntimeValue;

/// Parse a `RuntimeIr` directly from a CBOR byte slice.
pub(crate) fn decode_runtime_ir_slice(bytes: &[u8]) -> Result<RuntimeIr> {
    let mut dec = CborSlice::new(bytes);
    decode_runtime_ir(&mut dec)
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
    fn read_i128(&mut self) -> Result<i128> {
        self.skip_tags()?;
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
        self.skip_tags()?;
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

fn decode_runtime_ir(d: &mut CborSlice<'_>) -> Result<RuntimeIr> {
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
            _ => d.skip_value()?,
        }
        Ok(())
    })?;

    Ok(RuntimeIr {
        schema_version: schema_version
            .map_or_else(|| missing("RuntimeIr", "schema-version"), Ok)?,
        compiler_version: compiler_version
            .map_or_else(|| missing("RuntimeIr", "compiler-version"), Ok)?,
        language_version: language_version
            .map_or_else(|| missing("RuntimeIr", "language-version"), Ok)?,
        runtime_version: runtime_version
            .map_or_else(|| missing("RuntimeIr", "runtime-version"), Ok)?,
        contracts,
        ledger,
        witnesses,
        natives,
        circuits,
        descriptors,
        constructor: constructor.map_or_else(|| missing("RuntimeIr", "constructor"), Ok)?,
        external_contracts,
        pure_circuits,
    })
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
    let mut class = None;
    let mut arguments = Vec::new();
    let mut result_type = None;
    d.visit_map(|k, d| {
        match k {
            "name" => name = Some(d.read_string()?),
            "internal-uniq" => internal_uniq = d.read_opt(CborSlice::read_u64)?,
            "host-symbol" => host_symbol = Some(d.read_string()?),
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
            d.visit_map_entries(len, |k, d| {
                match k {
                    "function" => function = Some(d.read_string()?),
                    "function-uniq" => function_uniq = d.read_opt(CborSlice::read_u64)?,
                    "arguments" => arguments = Some(d.read_vec(decode_expression)?),
                    _ => d.skip_value()?,
                }
                Ok(())
            })?;
            Ok(Expression::Call {
                function: function.map_or_else(|| missing("Expression::Call", "function"), Ok)?,
                function_uniq,
                arguments: arguments
                    .map_or_else(|| missing("Expression::Call", "arguments"), Ok)?,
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
            d.visit_map_entries(len, |k, d| {
                match k {
                    "event-version" => event_version = Some(d.read_u32()?),
                    "event-tag" => event_tag = Some(d.read_u32()?),
                    "payload-length" => payload_length = Some(d.read_u32()?),
                    "payload" => payload = Some(Box::new(decode_expression(d)?)),
                    "vm-ops" => vm_ops = d.read_vec(decode_vm_instr)?,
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
            d.visit_map_entries(len, |k, d| {
                match k {
                    "circuit" => circuit = Some(d.read_string()?),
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
