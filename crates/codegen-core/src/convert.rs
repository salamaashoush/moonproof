//! How a host-typed value lowers into a `RuntimeValue`.
//!
//! Emitters render circuit arguments in host types — a `Uint<64>`
//! becomes a Kotlin `ULong`, a `Bytes<32>` a `ByteArray`, a struct its
//! own generated class. The FFI takes exactly one thing: a
//! `RuntimeValue`. This module names the lowering for each descriptor
//! once, so every language performs the same one.
//!
//! The target shapes are not a choice made here — they are what
//! `moonproof_runtime::ir::descriptor::encode_literal` accepts when it
//! turns a `RuntimeValue` back into an `AlignedValue`. An emitter that
//! disagrees with this table produces bindings that type-check and then
//! fail at the boundary, so the table follows that decoder:
//!
//! | descriptor | `RuntimeValue` |
//! |---|---|
//! | `Boolean` | `Bool` |
//! | `Uint`, `Counter` | `Int` |
//! | `Field`, `JubjubScalar`, the secp256k1 / secp256r1 / Curve25519 fields | `Bytes` (32-byte LE scalar) |
//! | `Bytes<N>` | `Bytes` |
//! | `Opaque<"string">` | `Str` |
//! | `Opaque<"Uint8Array">` | `Bytes` |
//! | `Vector`, `Tuple` | `Array` |
//! | `Struct` | `Object`, keyed by field name |
//! | `Enum` | `Str` — the *variant name*, not its ordinal |
//! | `JubjubPoint`, `Curve25519Point` | `Object { x, y }` |
//! | `Secp256k1Point`, `Secp256r1Point` | `Object { x, y, identity }` |
//! | `Alias`, `Cell` | whatever they wrap |
//!
//! Container descriptors (`Map`, `Set`, `List`, the merkle trees) and
//! `Contract` never appear as a circuit argument — they are ledger
//! slots, not values — so they have no lowering and surface as
//! [`CodegenError::UnsupportedDescriptor`].

use moonproof_runtime_ir::ir::TypeDescriptor;

use crate::error::{CodegenError, Result};

/// The lowering for one host value.
///
/// Nominal types ([`Self::Struct`], [`Self::Enum`]) carry only their
/// name: emitters give every generated nominal its own converter and
/// call it by name, which keeps the conversion of a deeply nested
/// struct from being inlined at every call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueConv {
    /// Already a `RuntimeValue` — pass through untouched.
    Identity,
    Bool,
    /// Integer-like. `RuntimeValue::Int` carries a decimal string over
    /// `UniFFI`, because no binding language has a native 128-bit type.
    Int,
    /// 32-byte little-endian scalar, as raw bytes.
    Field,
    Bytes,
    Str,
    /// `Enum` lowers to its variant *name*, matching `encode_enum`,
    /// which looks the string up in the descriptor's element list.
    EnumName {
        name: String,
    },
    /// Homogeneous fixed-length sequence.
    Vector(Box<ValueConv>),
    /// Heterogeneous fixed-length sequence.
    Tuple(Vec<ValueConv>),
    /// Named record — lowers via the nominal's generated converter.
    Struct {
        name: String,
    },
    /// `Object { x, y }`, both `Field`.
    JubjubPoint,
    /// `Object { x, y, identity }` — the coordinates are
    /// `Secp256k1Base`, the flag a `Bool`.
    Secp256k1Point,
    /// `Object { x, y, identity }` — the coordinates are
    /// `Secp256r1Base`, the flag a `Bool`.
    Secp256r1Point,
    /// `Object { x, y }`, both `Curve25519Base`. An Edwards point has
    /// no flag: its identity is `(0, 1)`.
    Curve25519Point,
    /// `Contract<T>` handle — 32-byte address wrapped as
    /// `Object { bytes: Bytes<32> }` to match `encode_literal`'s
    /// `TypeDescriptor::contract_address()` lowering.
    ContractAddress,
}

impl ValueConv {
    /// Whether this lowering needs no work at all.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        matches!(self, Self::Identity)
    }
}

/// The lowering for `descriptor`.
///
/// # Errors
///
/// [`CodegenError::UnsupportedDescriptor`] for descriptors that cannot
/// appear as a circuit argument.
pub fn value_conv(descriptor: &TypeDescriptor) -> Result<ValueConv> {
    Ok(match descriptor {
        TypeDescriptor::Boolean => ValueConv::Bool,
        TypeDescriptor::Uint { .. } | TypeDescriptor::Counter => ValueConv::Int,
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => ValueConv::Field,
        TypeDescriptor::Bytes { .. } => ValueConv::Bytes,
        TypeDescriptor::JubjubPoint => ValueConv::JubjubPoint,
        TypeDescriptor::Secp256k1Point => ValueConv::Secp256k1Point,
        TypeDescriptor::Secp256r1Point => ValueConv::Secp256r1Point,
        TypeDescriptor::Curve25519Point => ValueConv::Curve25519Point,
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => ValueConv::Str,
            "Uint8Array" => ValueConv::Bytes,
            "JubjubPoint" => ValueConv::JubjubPoint,
            // An opaque the host models as its own type already
            // arrives shaped; there is nothing generic to do with it.
            _ => ValueConv::Identity,
        },
        TypeDescriptor::Vector { elt_type, .. } => {
            ValueConv::Vector(Box::new(value_conv(elt_type)?))
        }
        TypeDescriptor::Tuple { types } => {
            ValueConv::Tuple(types.iter().map(value_conv).collect::<Result<Vec<_>>>()?)
        }
        TypeDescriptor::Struct { name, .. } => ValueConv::Struct { name: name.clone() },
        TypeDescriptor::Enum { name, .. } => ValueConv::EnumName { name: name.clone() },
        // An alias is a spelling, not a shape — the host renders the
        // alias name but the value lowers as whatever it wraps. Same
        // for a cell, which is a storage wrapper.
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => value_conv(of)?,
        TypeDescriptor::Unknown => bare("Unknown")?,
        TypeDescriptor::Contract { .. } => ValueConv::ContractAddress,
        TypeDescriptor::Map { .. } => bare("Map")?,
        TypeDescriptor::Set { .. } => bare("Set")?,
        TypeDescriptor::List { .. } => bare("List")?,
        TypeDescriptor::MerkleTree { .. } => bare("MerkleTree")?,
        TypeDescriptor::HistoricMerkleTree { .. } => bare("HistoricMerkleTree")?,
    })
}

fn bare(variant: &'static str) -> Result<ValueConv> {
    Err(CodegenError::UnsupportedDescriptor { variant })
}

#[cfg(test)]
mod tests {
    use moonproof_runtime_ir::ir::{IntLit, StructField};

    use super::*;

    fn uint(max: u128) -> TypeDescriptor {
        TypeDescriptor::Uint {
            maxval: IntLit::from_u128(max),
            alignment_bytes: None,
        }
    }

    #[test]
    fn scalars_lower_to_their_runtime_variant() {
        assert_eq!(
            value_conv(&TypeDescriptor::Boolean).unwrap(),
            ValueConv::Bool
        );
        assert_eq!(value_conv(&uint(255)).unwrap(), ValueConv::Int);
        assert_eq!(
            value_conv(&TypeDescriptor::Counter).unwrap(),
            ValueConv::Int
        );
        assert_eq!(
            value_conv(&TypeDescriptor::Field).unwrap(),
            ValueConv::Field
        );
        assert_eq!(
            value_conv(&TypeDescriptor::Bytes { length: 32 }).unwrap(),
            ValueConv::Bytes
        );
    }

    #[test]
    fn secp_and_jubjub_scalars_share_the_field_lowering() {
        for d in [
            TypeDescriptor::JubjubScalar,
            TypeDescriptor::Secp256k1Base,
            TypeDescriptor::Secp256k1Scalar,
        ] {
            assert_eq!(value_conv(&d).unwrap(), ValueConv::Field, "{d:?}");
        }
    }

    #[test]
    fn every_curve_point_has_its_own_lowering() {
        for (d, conv) in [
            (TypeDescriptor::JubjubPoint, ValueConv::JubjubPoint),
            (TypeDescriptor::Secp256k1Point, ValueConv::Secp256k1Point),
            (TypeDescriptor::Secp256r1Point, ValueConv::Secp256r1Point),
            (TypeDescriptor::Curve25519Point, ValueConv::Curve25519Point),
        ] {
            assert_eq!(value_conv(&d).unwrap(), conv, "{d:?}");
        }
    }

    #[test]
    fn opaque_splits_on_its_ts_type() {
        let opaque = |t: &str| TypeDescriptor::Opaque {
            ts_type: t.to_owned(),
        };
        assert_eq!(value_conv(&opaque("string")).unwrap(), ValueConv::Str);
        assert_eq!(value_conv(&opaque("Uint8Array")).unwrap(), ValueConv::Bytes);
        assert_eq!(
            value_conv(&opaque("JubjubPoint")).unwrap(),
            ValueConv::JubjubPoint
        );
        assert_eq!(value_conv(&opaque("Widget")).unwrap(), ValueConv::Identity);
    }

    #[test]
    fn alias_and_cell_lower_as_what_they_wrap() {
        let aliased = TypeDescriptor::Alias {
            name: "Amount".into(),
            of: Box::new(uint(u128::from(u64::MAX))),
        };
        assert_eq!(value_conv(&aliased).unwrap(), ValueConv::Int);

        let celled = TypeDescriptor::Cell {
            of: Box::new(TypeDescriptor::Boolean),
        };
        assert_eq!(value_conv(&celled).unwrap(), ValueConv::Bool);
    }

    #[test]
    fn enum_lowers_to_its_variant_name() {
        let d = TypeDescriptor::Enum {
            name: "Colour".into(),
            elements: vec!["Red".into(), "Green".into()],
        };
        assert_eq!(
            value_conv(&d).unwrap(),
            ValueConv::EnumName {
                name: "Colour".into()
            }
        );
    }

    #[test]
    fn compound_shapes_recurse() {
        let v = TypeDescriptor::Vector {
            length: 3,
            elt_type: Box::new(TypeDescriptor::Bytes { length: 32 }),
        };
        assert_eq!(
            value_conv(&v).unwrap(),
            ValueConv::Vector(Box::new(ValueConv::Bytes))
        );

        let t = TypeDescriptor::Tuple {
            types: vec![TypeDescriptor::Boolean, uint(7)],
        };
        assert_eq!(
            value_conv(&t).unwrap(),
            ValueConv::Tuple(vec![ValueConv::Bool, ValueConv::Int])
        );
    }

    #[test]
    fn struct_defers_to_its_generated_converter() {
        let d = TypeDescriptor::Struct {
            name: "Coin".into(),
            elements: vec![StructField {
                name: "value".into(),
                field_type: uint(u128::from(u64::MAX)),
            }],
        };
        assert_eq!(
            value_conv(&d).unwrap(),
            ValueConv::Struct {
                name: "Coin".into()
            }
        );
    }

    #[test]
    fn ledger_slots_have_no_lowering() {
        let slots = [
            TypeDescriptor::Set {
                of: Box::new(TypeDescriptor::Boolean),
            },
            TypeDescriptor::List {
                of: Box::new(TypeDescriptor::Boolean),
            },
            TypeDescriptor::Map {
                key: Box::new(TypeDescriptor::Boolean),
                value: Box::new(TypeDescriptor::Boolean),
            },
            TypeDescriptor::Unknown,
        ];
        for d in slots {
            assert!(value_conv(&d).is_err(), "{d:?} should have no lowering");
        }
    }
}
