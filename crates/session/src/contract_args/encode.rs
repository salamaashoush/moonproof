//! `TypeDescriptor`-driven CLI-string → JSON encoder.
//!
//! Each variant accepts user-friendly forms in addition to canonical
//! JSON, so a caller can write `1.5M` for a Uint, `true`/`1`/`false`/
//! `0` for a Boolean, hex with or without a `0x` prefix for `Bytes`,
//! `--field name=value` repeats for a struct, etc. Output JSON is
//! shaped 1:1 against `moonproof_runtime::ir::descriptor::encode_literal`.
//!
//! `--field name=value` and `--entry k=v` extras are folded in via
//! [`EncodeOptions::field_overrides`] and [`EncodeOptions::map_entries`]
//! so a callable like
//!
//! ```text
//! moonproof contract call mint mint <domainSep> <value> <nonce> \
//!     --field recipient.bytes=@wallet
//! ```
//!
//! can fill in nested struct fields without quoting JSON.
//!
//! Sentinels (`@wallet`, `@contract:<n>`, `@now`, …) are dispatched
//! through [`super::sentinels::SentinelContext`].

use std::collections::BTreeMap;

use moonproof_runtime_ir::ir::{Argument, IntLit, StructField, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue as Value;

use super::sentinels::{ResolvedSentinel, SentinelContext, SentinelError};

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("circuit takes {expected} arg(s); got {got} on the command line")]
    Arity { expected: usize, got: usize },

    #[error("argument `{name}` ({descriptor}): {reason}")]
    Arg {
        name: String,
        descriptor: String,
        reason: String,
    },

    #[error("argument `{name}`: descriptor {descriptor} is not callable from the CLI: {reason}")]
    NotCallable {
        name: String,
        descriptor: String,
        reason: String,
    },

    #[error("argument `{name}`: sentinel resolution failed: {0}", .source)]
    Sentinel {
        name: String,
        #[source]
        source: SentinelError,
    },
}

pub type Result<T, E = EncodeError> = std::result::Result<T, E>;

/// Per-call extras a CLI front-end can inject into the encoder.
#[derive(Debug, Default, Clone)]
pub struct EncodeOptions {
    /// `--field <name.path>=<value>` overrides indexed by full
    /// dot-separated path (e.g. `recipient.bytes`).
    pub field_overrides: BTreeMap<String, String>,
    /// Pre-built named struct fillers, indexed by struct name.  When
    /// the encoder sees a `Struct{name, ..}` whose name appears here,
    /// it returns the stored JSON value verbatim and skips per-arg
    /// CLI parsing.  Used by `--coin` / `--coin-color` / `--recipient`
    /// to fill `ShieldedCoinInfo` / `QualifiedShieldedCoinInfo` /
    /// `ZswapCoinPublicKey` arg slots from the wallet's live state.
    pub struct_overrides: BTreeMap<String, Value>,
}

/// Encode a flat positional arg list against a circuit's argument
/// descriptors.  Returns either:
/// - `Value::Null` when the circuit takes zero args.
/// - The single arg's value when the circuit takes one arg.
/// - `Value::Array(values)` when the circuit takes multiple args.
///
/// This mirrors what `IrExecutable::call` expects on the wire.
pub fn encode_arguments(
    descriptors: &[Argument],
    raw: &[String],
    sentinels: &dyn SentinelContext,
    options: &EncodeOptions,
) -> Result<Value> {
    // Count the descriptors a struct-override fills; the rest must
    // be supplied positionally on the command line.
    let auto_filled: Vec<bool> = descriptors
        .iter()
        .map(|d| struct_override_for(&d.arg_type, &options.struct_overrides).is_some())
        .collect();
    let positional_required = auto_filled.iter().filter(|b| !**b).count();
    if positional_required != raw.len() {
        return Err(EncodeError::Arity {
            expected: positional_required,
            got: raw.len(),
        });
    }
    if descriptors.is_empty() {
        return Ok(Value::Null);
    }
    let mut values = Vec::with_capacity(descriptors.len());
    let mut raw_iter = raw.iter();
    for (descriptor, auto) in descriptors.iter().zip(auto_filled.iter()) {
        let mut v = if *auto {
            struct_override_for(&descriptor.arg_type, &options.struct_overrides)
                .cloned()
                .expect("auto_filled implies an override exists")
        } else {
            let literal = raw_iter
                .next()
                .expect("positional_required matched raw.len()");
            encode_argument(&descriptor.arg_type, literal, sentinels)
                .map_err(|e| attach_arg_name(e, &descriptor.name))?
        };
        apply_field_overrides(
            &mut v,
            &descriptor.arg_type,
            &descriptor.name,
            sentinels,
            &options.field_overrides,
        )?;
        values.push(v);
    }
    if values.len() == 1 {
        return Ok(values.into_iter().next().unwrap());
    }
    Ok(Value::Array(values))
}

/// Walk through `Alias` / `Cell` wrappers to find a top-level
/// `Struct{name}` and return a matching override.
fn struct_override_for<'a>(
    descriptor: &TypeDescriptor,
    overrides: &'a BTreeMap<String, Value>,
) -> Option<&'a Value> {
    match descriptor {
        TypeDescriptor::Struct { name, .. } => overrides.get(name),
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            struct_override_for(of, overrides)
        }
        _ => None,
    }
}

/// Encode a single CLI literal against `descriptor`.  Public so the
/// constructor-args path can reuse it value-by-value.
pub fn encode_argument(
    descriptor: &TypeDescriptor,
    literal: &str,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    if let Some(stripped) = literal.strip_prefix('@') {
        let raw = format!("@{stripped}");
        return resolve_sentinel(&raw, descriptor, sentinels);
    }
    encode_value(descriptor, literal, sentinels)
}

/// Encode a JSON value against `descriptor` — used by the
/// constructor-args path which pulls structured TOML values out of
/// `moonproof.toml`.  Strings are re-routed through the CLI string
/// encoder so a `[contracts.foo.constructor_args] admin =
/// "@wallet"` stanza expands sentinels just like a `--field`
/// override would.
pub fn encode_json_argument(
    descriptor: &TypeDescriptor,
    raw: Value,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    coerce_json(descriptor, raw, sentinels)
}

fn resolve_sentinel(
    raw: &str,
    descriptor: &TypeDescriptor,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    let ResolvedSentinel(v) =
        sentinels
            .resolve(raw, descriptor)
            .map_err(|source| EncodeError::Sentinel {
                name: String::new(),
                source,
            })?;
    Ok(v)
}

fn encode_value(
    descriptor: &TypeDescriptor,
    literal: &str,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    match descriptor {
        TypeDescriptor::Boolean => parse_bool(literal, descriptor),
        // Every field element parses the same way from the command
        // line; the range check belongs to the encoder, which knows the
        // modulus.
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => parse_field(literal, descriptor),
        TypeDescriptor::JubjubPoint
        | TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => parse_curve_point(literal, descriptor),
        TypeDescriptor::Uint { maxval, .. } => parse_uint(literal, maxval, descriptor),
        TypeDescriptor::Bytes { length } => parse_bytes(literal, *length, descriptor),
        TypeDescriptor::Opaque { ts_type } => parse_opaque(literal, ts_type, descriptor),
        TypeDescriptor::Vector { length, elt_type } => {
            parse_vector(literal, *length, elt_type, sentinels, descriptor)
        }
        TypeDescriptor::Tuple { types } => parse_tuple(literal, types, sentinels, descriptor),
        TypeDescriptor::Struct { name, elements } => {
            parse_struct(literal, name, elements, sentinels, descriptor)
        }
        TypeDescriptor::Enum { name, elements } => parse_enum(literal, name, elements, descriptor),
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            encode_value(of, literal, sentinels)
        }
        TypeDescriptor::Counter
        | TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Unknown => Err(EncodeError::NotCallable {
            name: String::new(),
            descriptor: render_type(descriptor),
            reason: "ledger storage shape, not a circuit argument — Compact disallows passing \
                     storage types as parameters; access via ADT-Op (.member()/.lookup()/etc) \
                     inside the circuit body and supply the primitive arguments here"
                .into(),
        }),
        TypeDescriptor::Contract { name, .. } => Err(EncodeError::NotCallable {
            name: String::new(),
            descriptor: format!("Contract<{name}>"),
            reason: "use the `@contract:<name>` sentinel to pass a deployed contract address"
                .into(),
        }),
    }
}

// ---------------------------------------------------------------------------
// per-shape parsers

fn parse_bool(literal: &str, descriptor: &TypeDescriptor) -> Result<Value> {
    match literal.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "y" => Ok(Value::Bool(true)),
        "false" | "0" | "no" | "n" => Ok(Value::Bool(false)),
        other => Err(arg_err(
            descriptor,
            format!("expected one of true/false/1/0, got `{other}`"),
        )),
    }
}

fn parse_field(literal: &str, descriptor: &TypeDescriptor) -> Result<Value> {
    // Three accepted shapes — disambiguated to match what the runtime
    // encoder (`encode_field`) ultimately produces:
    //
    //  1. `0x…` prefix → big-endian-padded little-endian hex (≤ 32 bytes).
    //  2. Any string containing alpha hex digits → treated as hex.
    //  3. Pure decimal-digit strings → parsed as u128 and re-emitted
    //     as the canonical 32-byte LE hex representation, which keeps
    //     downstream `encode_literal` (hex-first) round-trip-stable.
    if let Some(stripped) = literal
        .strip_prefix("0x")
        .or_else(|| literal.strip_prefix("0X"))
    {
        return field_from_hex(stripped, descriptor);
    }
    if literal.chars().any(|c| c.is_ascii_alphabetic()) {
        return field_from_hex(literal, descriptor);
    }
    if literal.chars().all(|c| c.is_ascii_digit()) {
        let n: u128 = literal.parse().map_err(|e: std::num::ParseIntError| {
            arg_err(descriptor, format!("Field decimal parse failed: {e}"))
        })?;
        let mut le = vec![0u8; 32];
        le[..16].copy_from_slice(&n.to_le_bytes());
        return Ok(Value::Bytes(le));
    }
    Err(arg_err(
        descriptor,
        format!("Field expects 0x-hex (≤32 bytes) or decimal integer, got `{literal}`"),
    ))
}

fn field_from_hex(hex_str: &str, descriptor: &TypeDescriptor) -> Result<Value> {
    let bytes =
        hex::decode(hex_str).map_err(|e| arg_err(descriptor, format!("not valid hex: {e}")))?;
    if bytes.len() > 32 {
        return Err(arg_err(
            descriptor,
            format!("Field hex must encode ≤ 32 bytes, got {}", bytes.len()),
        ));
    }
    let mut padded = bytes;
    padded.resize(32, 0);
    Ok(Value::Bytes(padded))
}

fn parse_uint(literal: &str, maxval: &IntLit, descriptor: &TypeDescriptor) -> Result<Value> {
    let max = maxval
        .as_u128()
        .ok_or_else(|| arg_err(descriptor, format!("Uint maxval out of range: {maxval}")))?;
    let v = parse_amount_literal(literal)
        .map_err(|e| arg_err(descriptor, format!("invalid Uint literal `{literal}`: {e}")))?;
    if v > max {
        return Err(arg_err(
            descriptor,
            format!("value {v} exceeds Uint maxval {max}"),
        ));
    }
    if let Ok(i) = i128::try_from(v) {
        Ok(Value::Int(i))
    } else {
        Ok(Value::String(v.to_string()))
    }
}

fn parse_bytes(literal: &str, length: u32, descriptor: &TypeDescriptor) -> Result<Value> {
    let trimmed = literal.trim_start_matches("0x");
    let bytes =
        hex::decode(trimmed).map_err(|e| arg_err(descriptor, format!("not valid hex: {e}")))?;
    if bytes.len() != length as usize {
        return Err(arg_err(
            descriptor,
            format!("Bytes<{length}> got {} bytes", bytes.len()),
        ));
    }
    Ok(Value::Bytes(bytes))
}

fn parse_opaque(literal: &str, ts_type: &str, descriptor: &TypeDescriptor) -> Result<Value> {
    match ts_type {
        "string" => Ok(Value::String(literal.to_owned())),
        "Uint8Array" => {
            let trimmed = literal.trim_start_matches("0x");
            let bytes = hex::decode(trimmed)
                .map_err(|e| arg_err(descriptor, format!("not valid hex: {e}")))?;
            Ok(Value::Bytes(bytes))
        }
        other => Err(arg_err(
            descriptor,
            format!("Opaque<{other}> not supported by the encoder"),
        )),
    }
}

/// Parse a curve point from its JSON object form — `{"x": …, "y": …}`
/// for Jubjub, plus `"identity"` for secp256k1, whose point at infinity
/// has no coordinate representation.
fn parse_curve_point(literal: &str, descriptor: &TypeDescriptor) -> Result<Value> {
    let json: serde_json::Value = serde_json::from_str(literal)
        .map_err(|e| arg_err(descriptor, format!("not a JSON object: {e}")))?;
    let obj = json
        .as_object()
        .ok_or_else(|| arg_err(descriptor, "expected a JSON object with x and y".to_owned()))?;
    let mut out = std::collections::BTreeMap::new();
    for key in ["x", "y"] {
        let raw = obj
            .get(key)
            .ok_or_else(|| arg_err(descriptor, format!("missing '{key}'")))?;
        let text = raw
            .as_str()
            .map_or_else(|| raw.to_string(), str::to_owned);
        out.insert(key.to_owned(), parse_field(&text, descriptor)?);
    }
    if matches!(
        descriptor,
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point
    ) {
        let identity = obj
            .get("identity")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| arg_err(descriptor, "missing boolean 'identity'".to_owned()))?;
        out.insert("identity".to_owned(), Value::Bool(identity));
    }
    Ok(Value::Object(out))
}

fn parse_vector(
    literal: &str,
    length: u32,
    elt_type: &TypeDescriptor,
    sentinels: &dyn SentinelContext,
    descriptor: &TypeDescriptor,
) -> Result<Value> {
    let parts = parse_array_or_csv(literal, descriptor)?;
    if parts.len() != length as usize {
        return Err(arg_err(
            descriptor,
            format!("Vector<{length}> got {} elements", parts.len()),
        ));
    }
    parts
        .iter()
        .map(|p| coerce_element(elt_type, p, sentinels))
        .collect::<Result<Vec<_>>>()
        .map(Value::Array)
}

fn parse_tuple(
    literal: &str,
    types: &[TypeDescriptor],
    sentinels: &dyn SentinelContext,
    descriptor: &TypeDescriptor,
) -> Result<Value> {
    let parts = parse_array_or_csv(literal, descriptor)?;
    if parts.len() != types.len() {
        return Err(arg_err(
            descriptor,
            format!(
                "tuple arity mismatch: descriptor has {}, got {}",
                types.len(),
                parts.len(),
            ),
        ));
    }
    let mut out = Vec::with_capacity(types.len());
    for (t, p) in types.iter().zip(&parts) {
        out.push(coerce_element(t, p, sentinels)?);
    }
    Ok(Value::Array(out))
}

fn parse_struct(
    literal: &str,
    name: &str,
    elements: &[StructField],
    sentinels: &dyn SentinelContext,
    descriptor: &TypeDescriptor,
) -> Result<Value> {
    let parsed_json: serde_json::Value = serde_json::from_str(literal).map_err(|e| {
        arg_err(
            descriptor,
            format!("struct {name} expects a JSON object literal: {e}"),
        )
    })?;
    let parsed: Value = parsed_json.into();
    let obj = parsed.as_object().cloned().ok_or_else(|| {
        arg_err(
            descriptor,
            format!("struct {name}: expected JSON object, got {parsed}"),
        )
    })?;
    let mut out = std::collections::BTreeMap::new();
    for field in elements {
        let raw = obj.get(&field.name).cloned().ok_or_else(|| {
            arg_err(
                descriptor,
                format!(
                    "struct {name} missing field `{}` (have keys {:?})",
                    field.name,
                    obj.keys().collect::<Vec<_>>()
                ),
            )
        })?;
        out.insert(
            field.name.clone(),
            coerce_json(&field.field_type, raw, sentinels)?,
        );
    }
    Ok(Value::Object(out))
}

fn parse_enum(
    literal: &str,
    name: &str,
    elements: &[String],
    descriptor: &TypeDescriptor,
) -> Result<Value> {
    if !elements.iter().any(|v| v == literal) {
        return Err(arg_err(
            descriptor,
            format!("enum {name}: variant `{literal}` not in {elements:?}"),
        ));
    }
    Ok(Value::String(literal.to_owned()))
}

// ---------------------------------------------------------------------------
// shared helpers

/// When parsing a Vector / Tuple literal, accept either a JSON array
/// (`[1, 2, 3]`) or a comma-separated form (`1,2,3`).
fn parse_array_or_csv(literal: &str, descriptor: &TypeDescriptor) -> Result<Vec<String>> {
    let trimmed = literal.trim();
    if trimmed.starts_with('[') {
        let parsed: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| arg_err(descriptor, format!("expected JSON array: {e}")))?;
        let v: Value = parsed.into();
        let arr = v
            .as_array()
            .cloned()
            .ok_or_else(|| arg_err(descriptor, format!("expected JSON array, got {v}")))?;
        return Ok(arr
            .into_iter()
            .map(|elem| match elem {
                Value::String(s) => s,
                other => other.to_string(),
            })
            .collect());
    }
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    Ok(trimmed.split(',').map(|s| s.trim().to_owned()).collect())
}

/// Coerce a CLI string element into a JSON value typed as `descriptor`.
fn coerce_element(
    descriptor: &TypeDescriptor,
    literal: &str,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    encode_argument(descriptor, literal, sentinels)
}

/// Coerce a JSON value (already parsed from a struct/tuple literal)
/// into a descriptor-shaped `Value`.  Strings get re-parsed so a user
/// can write `{"foo": "@wallet"}` and have the sentinel expand.
fn coerce_json(
    descriptor: &TypeDescriptor,
    raw: Value,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    match raw {
        Value::String(s) => encode_argument(descriptor, &s, sentinels),
        Value::Int(i) => match descriptor {
            TypeDescriptor::Uint { maxval, .. } => parse_uint(&i.to_string(), maxval, descriptor),
            _ => Ok(Value::Int(i)),
        },
        Value::Bool(b) => match descriptor {
            TypeDescriptor::Boolean => Ok(Value::Bool(b)),
            _ => Err(arg_err(
                descriptor,
                format!("expected `{}`, got bool", render_type(descriptor)),
            )),
        },
        Value::Object(_) | Value::Array(_) => {
            // Recurse element-by-element so nested sentinels resolve.
            descend_json(descriptor, raw, sentinels)
        }
        Value::Bytes(_) => Ok(raw),
        Value::Null => Ok(Value::Null),
    }
}

fn descend_json(
    descriptor: &TypeDescriptor,
    raw: Value,
    sentinels: &dyn SentinelContext,
) -> Result<Value> {
    match (descriptor, raw) {
        (TypeDescriptor::Struct { elements, .. }, Value::Object(map)) => {
            let mut out = std::collections::BTreeMap::new();
            for field in elements {
                let v = map.get(&field.name).cloned().ok_or_else(|| {
                    arg_err(descriptor, format!("struct missing field `{}`", field.name))
                })?;
                out.insert(
                    field.name.clone(),
                    coerce_json(&field.field_type, v, sentinels)?,
                );
            }
            Ok(Value::Object(out))
        }
        (TypeDescriptor::Tuple { types }, Value::Array(arr)) => {
            if arr.len() != types.len() {
                return Err(arg_err(
                    descriptor,
                    format!(
                        "tuple arity mismatch: descriptor has {}, got {}",
                        types.len(),
                        arr.len()
                    ),
                ));
            }
            let mut out = Vec::with_capacity(types.len());
            for (t, v) in types.iter().zip(arr) {
                out.push(coerce_json(t, v, sentinels)?);
            }
            Ok(Value::Array(out))
        }
        (TypeDescriptor::Vector { elt_type, length }, Value::Array(arr)) => {
            if u32::try_from(arr.len()).ok() != Some(*length) {
                return Err(arg_err(
                    descriptor,
                    format!("Vector<{length}> got {} elements", arr.len()),
                ));
            }
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                out.push(coerce_json(elt_type, v, sentinels)?);
            }
            Ok(Value::Array(out))
        }
        (TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of }, raw) => {
            coerce_json(of, raw, sentinels)
        }
        (_, raw) => Ok(raw),
    }
}

fn apply_field_overrides(
    value: &mut Value,
    descriptor: &TypeDescriptor,
    arg_name: &str,
    sentinels: &dyn SentinelContext,
    overrides: &BTreeMap<String, String>,
) -> Result<()> {
    if overrides.is_empty() {
        return Ok(());
    }
    for (path, raw) in overrides {
        let segments: Vec<&str> = path.split('.').collect();
        // Anchor the override either at the bare arg name or the
        // first matching field.  When the user writes
        // `--field bytes=…` against a single-field-arg circuit, we
        // accept it as a direct field of the (only) struct arg.
        let head = segments[0];
        if head == arg_name {
            apply_field_path(value, descriptor, &segments[1..], raw, sentinels)?;
        } else {
            apply_field_path(value, descriptor, &segments, raw, sentinels)?;
        }
    }
    Ok(())
}

fn apply_field_path(
    value: &mut Value,
    descriptor: &TypeDescriptor,
    path: &[&str],
    raw: &str,
    sentinels: &dyn SentinelContext,
) -> Result<()> {
    if path.is_empty() {
        let new_v = encode_argument(descriptor, raw, sentinels)?;
        *value = new_v;
        return Ok(());
    }
    let descend = match descriptor {
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            return apply_field_path(value, of, path, raw, sentinels);
        }
        TypeDescriptor::Struct { elements, name } => {
            let head = path[0];
            let field = elements.iter().find(|f| f.name == head).ok_or_else(|| {
                arg_err(
                    descriptor,
                    format!("struct {name} has no field `{head}` for --field override"),
                )
            })?;
            (field.field_type.clone(), head)
        }
        other => {
            return Err(arg_err(
                other,
                format!(
                    "--field override into descriptor `{}` is not supported",
                    render_type(other)
                ),
            ))
        }
    };
    let snapshot = value.to_string();
    let obj = value.as_object_mut().ok_or_else(|| {
        arg_err(
            descriptor,
            format!("--field override expected JSON object at this level, got {snapshot}"),
        )
    })?;
    let entry = obj
        .entry(descend.1.to_owned())
        .or_insert(Value::Object(std::collections::BTreeMap::new()));
    apply_field_path(entry, &descend.0, &path[1..], raw, sentinels)
}

// ---------------------------------------------------------------------------
// Numeric helpers

/// Parse `100`, `0x1234`, `100k`, `1.5M`, `2_000` styles into u128.
fn parse_amount_literal(s: &str) -> std::result::Result<u128, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("empty literal".into());
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u128::from_str_radix(hex, 16).map_err(|e| e.to_string());
    }
    let cleaned: String = s.chars().filter(|c| *c != '_').collect();
    let last = cleaned.chars().last().unwrap();
    let (digits, factor) = match last.to_ascii_lowercase() {
        'k' => (&cleaned[..cleaned.len() - 1], 1_000u128),
        'm' => (&cleaned[..cleaned.len() - 1], 1_000_000u128),
        'g' | 'b' => (&cleaned[..cleaned.len() - 1], 1_000_000_000u128),
        _ => (cleaned.as_str(), 1u128),
    };
    if digits.contains('.') {
        // Float-style — multiply.  We refuse a fractional part that
        // doesn't divide evenly by `factor`.
        let (whole, frac) = digits.split_once('.').unwrap();
        let whole_n: u128 = whole
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string())?;
        let mut acc = whole_n
            .checked_mul(factor)
            .ok_or_else(|| "overflow".to_owned())?;
        if !frac.is_empty() {
            let scale = u32::try_from(frac.len())
                .ok()
                .and_then(|digits| 10u128.checked_pow(digits))
                .ok_or_else(|| "fractional overflow".to_owned())?;
            let frac_n: u128 = frac
                .parse()
                .map_err(|e: std::num::ParseIntError| e.to_string())?;
            let frac_unit = factor / scale;
            if factor % scale != 0 {
                return Err(format!(
                    "fractional digits ({frac}) don't divide factor {factor} cleanly"
                ));
            }
            acc = acc
                .checked_add(
                    frac_n
                        .checked_mul(frac_unit)
                        .ok_or_else(|| "overflow".to_owned())?,
                )
                .ok_or_else(|| "overflow".to_owned())?;
        }
        return Ok(acc);
    }
    let n: u128 = digits
        .parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())?;
    n.checked_mul(factor).ok_or_else(|| "overflow".to_owned())
}

// ---------------------------------------------------------------------------
// Diagnostics

/// Render the typed signature for a circuit so `--help`-style output
/// can describe what each positional means.
pub fn render_signature(circuit_name: &str, descriptors: &[Argument]) -> String {
    if descriptors.is_empty() {
        return format!("{circuit_name}()");
    }
    let mut s = format!("{circuit_name}(");
    for (i, arg) in descriptors.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&arg.name);
        s.push_str(": ");
        s.push_str(&render_type(&arg.arg_type));
    }
    s.push(')');
    s
}

pub fn render_type(d: &TypeDescriptor) -> String {
    match d {
        TypeDescriptor::Boolean => "Boolean".into(),
        TypeDescriptor::Field => "Field".into(),
        TypeDescriptor::JubjubScalar => "JubjubScalar".into(),
        TypeDescriptor::Secp256k1Base => "Secp256k1Base".into(),
        TypeDescriptor::Secp256k1Scalar => "Secp256k1Scalar".into(),
        TypeDescriptor::Secp256r1Base => "Secp256r1Base".into(),
        TypeDescriptor::Secp256r1Scalar => "Secp256r1Scalar".into(),
        TypeDescriptor::Curve25519Base => "Curve25519Base".into(),
        TypeDescriptor::Curve25519Scalar => "Curve25519Scalar".into(),
        TypeDescriptor::JubjubPoint => "JubjubPoint".into(),
        TypeDescriptor::Secp256k1Point => "Secp256k1Point".into(),
        TypeDescriptor::Secp256r1Point => "Secp256r1Point".into(),
        TypeDescriptor::Curve25519Point => "Curve25519Point".into(),
        TypeDescriptor::Uint { maxval, .. } => format!("Uint<{maxval}>"),
        TypeDescriptor::Bytes { length } => format!("Bytes<{length}>"),
        TypeDescriptor::Opaque { ts_type } => format!("Opaque<{ts_type}>"),
        TypeDescriptor::Vector { length, elt_type } => {
            format!("Vector<{length}, {}>", render_type(elt_type))
        }
        TypeDescriptor::Tuple { types } => {
            let inner: Vec<String> = types.iter().map(render_type).collect();
            format!("[{}]", inner.join(", "))
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => name.clone(),
        TypeDescriptor::Cell { of } => format!("Cell<{}>", render_type(of)),
        TypeDescriptor::Counter => "Counter".into(),
        TypeDescriptor::Map { key, value } => {
            format!("Map<{}, {}>", render_type(key), render_type(value))
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", render_type(of)),
        TypeDescriptor::List { of } => format!("List<{}>", render_type(of)),
        TypeDescriptor::MerkleTree { depth, of } => {
            format!("MerkleTree<{depth}, {}>", render_type(of))
        }
        TypeDescriptor::HistoricMerkleTree { depth, of } => {
            format!("HistoricMerkleTree<{depth}, {}>", render_type(of))
        }
        TypeDescriptor::Contract { name, .. } => format!("Contract<{name}>"),
        TypeDescriptor::Unknown => "Unknown".into(),
    }
}

fn arg_err(descriptor: &TypeDescriptor, reason: impl Into<String>) -> EncodeError {
    EncodeError::Arg {
        name: String::new(),
        descriptor: render_type(descriptor),
        reason: reason.into(),
    }
}

fn attach_arg_name(err: EncodeError, name: &str) -> EncodeError {
    match err {
        EncodeError::Arg {
            name: empty,
            descriptor,
            reason,
        } if empty.is_empty() => EncodeError::Arg {
            name: name.to_owned(),
            descriptor,
            reason,
        },
        EncodeError::NotCallable {
            name: empty,
            descriptor,
            reason,
        } if empty.is_empty() => EncodeError::NotCallable {
            name: name.to_owned(),
            descriptor,
            reason,
        },
        EncodeError::Sentinel {
            name: empty,
            source,
        } if empty.is_empty() => EncodeError::Sentinel {
            name: name.to_owned(),
            source,
        },
        other => other,
    }
}
