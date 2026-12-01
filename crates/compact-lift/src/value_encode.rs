//! Direct, byte-honest conversions between typed IR nodes
//! ([`TypeDescriptor`], [`Expression`], [`Statement`]) and [`RuntimeValue`].
//!
//! Avoids intermediate `serde_json::Value` round-trips so `RuntimeValue::Bytes`
//! literals stay raw bytes and descriptor embedding into `vm:ref` / `vm:null` /
//! `vm:max-sizeof` / `map` / `fold` runs in a single pass.

use std::collections::BTreeMap;

use moonproof_runtime_ir::ir::{Expression, IntLit, Statement, TypeDescriptor};
use moonproof_runtime_ir::{RuntimeValue, from_runtime_value, to_runtime_value};

/// `TypeDescriptor` → its lean `RuntimeValue` embedding (the form used inside
/// `vm:ref` `type` fields, `vm:null`, `vm:max-sizeof`, and `map`/`fold`
/// type annotations).
///
/// Omits `alignment-bytes` on `Uint` when `None` and stores `maxval`/`depth`
/// as `RuntimeValue::Int` whenever they fit in `i64` or `u64` (matching the
/// fork's CBOR encoding; `Uint<128>`'s `2^128 - 1` stays a decimal string).
#[expect(
    clippy::too_many_lines,
    reason = "exhaustive match over all TypeDescriptor variants"
)]
pub fn descriptor_to_value(desc: &TypeDescriptor) -> RuntimeValue {
    let tag = |name: &str| {
        let mut m = BTreeMap::new();
        m.insert(
            "type-name".to_owned(),
            RuntimeValue::String(name.to_owned()),
        );
        m
    };

    match desc {
        TypeDescriptor::Boolean => RuntimeValue::Object(tag("Boolean")),
        TypeDescriptor::Field => RuntimeValue::Object(tag("Field")),
        TypeDescriptor::JubjubScalar => RuntimeValue::Object(tag("JubjubScalar")),
        TypeDescriptor::Secp256k1Base => RuntimeValue::Object(tag("Secp256k1Base")),
        TypeDescriptor::Secp256k1Scalar => RuntimeValue::Object(tag("Secp256k1Scalar")),
        TypeDescriptor::Secp256r1Base => RuntimeValue::Object(tag("Secp256r1Base")),
        TypeDescriptor::Secp256r1Scalar => RuntimeValue::Object(tag("Secp256r1Scalar")),
        TypeDescriptor::Curve25519Base => RuntimeValue::Object(tag("Curve25519Base")),
        TypeDescriptor::Curve25519Scalar => RuntimeValue::Object(tag("Curve25519Scalar")),
        TypeDescriptor::JubjubPoint => RuntimeValue::Object(tag("JubjubPoint")),
        TypeDescriptor::Secp256k1Point => RuntimeValue::Object(tag("Secp256k1Point")),
        TypeDescriptor::Secp256r1Point => RuntimeValue::Object(tag("Secp256r1Point")),
        TypeDescriptor::Curve25519Point => RuntimeValue::Object(tag("Curve25519Point")),
        TypeDescriptor::Unknown => RuntimeValue::Object(tag("Unknown")),
        TypeDescriptor::Counter => RuntimeValue::Object(tag("Counter")),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes,
        } => {
            let mut m = tag("Uint");
            m.insert("maxval".to_owned(), int_lit_to_rv(maxval));
            if let Some(bytes) = alignment_bytes {
                m.insert(
                    "alignment-bytes".to_owned(),
                    RuntimeValue::Int(i128::from(*bytes)),
                );
            }
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Bytes { length } => {
            let mut m = tag("Bytes");
            m.insert("length".to_owned(), RuntimeValue::Int(i128::from(*length)));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Opaque { ts_type } => {
            let mut m = tag("Opaque");
            m.insert("tsType".to_owned(), RuntimeValue::String(ts_type.clone()));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Vector { length, elt_type } => {
            let mut m = tag("Vector");
            m.insert("length".to_owned(), RuntimeValue::Int(i128::from(*length)));
            m.insert("type".to_owned(), descriptor_to_value(elt_type));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Tuple { types } => {
            let mut m = tag("Tuple");
            m.insert(
                "types".to_owned(),
                RuntimeValue::Array(types.iter().map(descriptor_to_value).collect()),
            );
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Struct { name, elements } => {
            let mut m = tag("Struct");
            m.insert("name".to_owned(), RuntimeValue::String(name.clone()));
            m.insert(
                "elements".to_owned(),
                RuntimeValue::Array(
                    elements
                        .iter()
                        .map(|f| {
                            let mut fm = BTreeMap::new();
                            fm.insert("name".to_owned(), RuntimeValue::String(f.name.clone()));
                            fm.insert("type".to_owned(), descriptor_to_value(&f.field_type));
                            RuntimeValue::Object(fm)
                        })
                        .collect(),
                ),
            );
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Enum { name, elements } => {
            let mut m = tag("Enum");
            m.insert("name".to_owned(), RuntimeValue::String(name.clone()));
            m.insert(
                "elements".to_owned(),
                RuntimeValue::Array(
                    elements
                        .iter()
                        .map(|e| RuntimeValue::String(e.clone()))
                        .collect(),
                ),
            );
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Alias { name, of } => {
            let mut m = tag("Alias");
            m.insert("name".to_owned(), RuntimeValue::String(name.clone()));
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Contract { name, circuits } => {
            let mut m = tag("Contract");
            m.insert("name".to_owned(), RuntimeValue::String(name.clone()));
            m.insert(
                "circuits".to_owned(),
                RuntimeValue::Array(
                    circuits
                        .iter()
                        .map(|c| {
                            let mut cm = BTreeMap::new();
                            cm.insert("name".to_owned(), RuntimeValue::String(c.name.clone()));
                            cm.insert(
                                "argument-types".to_owned(),
                                RuntimeValue::Array(
                                    c.argument_types.iter().map(descriptor_to_value).collect(),
                                ),
                            );
                            cm.insert(
                                "result-type".to_owned(),
                                descriptor_to_value(&c.result_type),
                            );
                            RuntimeValue::Object(cm)
                        })
                        .collect(),
                ),
            );
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Cell { of } => {
            let mut m = tag("Cell");
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Map { key, value } => {
            let mut m = tag("Map");
            m.insert("key".to_owned(), descriptor_to_value(key));
            m.insert("value".to_owned(), descriptor_to_value(value));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::Set { of } => {
            let mut m = tag("Set");
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::List { of } => {
            let mut m = tag("List");
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::MerkleTree { depth, of } => {
            let mut m = tag("MerkleTree");
            m.insert("depth".to_owned(), int_lit_to_rv(depth));
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
        TypeDescriptor::HistoricMerkleTree { depth, of } => {
            let mut m = tag("HistoricMerkleTree");
            m.insert("depth".to_owned(), int_lit_to_rv(depth));
            m.insert("type".to_owned(), descriptor_to_value(of));
            RuntimeValue::Object(m)
        }
    }
}

fn int_lit_to_rv(lit: &IntLit) -> RuntimeValue {
    if let Some(i) = lit.as_i128()
        && (u64::try_from(i).is_ok() || i64::try_from(i).is_ok())
    {
        RuntimeValue::Int(i)
    } else {
        RuntimeValue::String(lit.0.to_string())
    }
}

/// Encode an [`Expression`] into a [`RuntimeValue`] directly without JSON
/// round-tripping, preserving `RuntimeValue::Bytes` literals natively.
pub fn expr_to_value(expr: &Expression) -> RuntimeValue {
    to_runtime_value(expr).unwrap_or(RuntimeValue::Null)
}

/// Decode an [`Expression`] directly from a [`RuntimeValue`].
pub fn value_to_expr(rv: &RuntimeValue) -> Option<Expression> {
    from_runtime_value(rv).ok()
}

/// Encode a [`Statement`] into a [`RuntimeValue`] directly without JSON
/// round-tripping, preserving `RuntimeValue::Bytes` literals natively.
pub fn stmt_to_value(stmt: &Statement) -> RuntimeValue {
    to_runtime_value(stmt).unwrap_or(RuntimeValue::Null)
}

/// Decode a [`Statement`] directly from a [`RuntimeValue`].
pub fn value_to_stmt(rv: &RuntimeValue) -> Option<Statement> {
    from_runtime_value(rv).ok()
}
