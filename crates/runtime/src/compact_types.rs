//! Typed wrappers + named shapes returned by the Rust source emitted
//! by `moonproof-codegen`. Mirrors compactc's `compact-types.ts`
//! type SET; the projection from atom buffers happens through
//! [`crate::walker`] (single source of truth across every binding
//! language).
//!
//! These live in `moonproof-runtime` so generated code, library code,
//! and downstream consumers all reach for the same type — there's no
//! per-language duplicate.

use std::collections::{BTreeMap, BTreeSet};

use moonproof_runtime_ir::value::ValueProjectionError;
use moonproof_runtime_ir::RuntimeValue;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Multi-element storage views
// ---------------------------------------------------------------------------

/// Typed wrapper over a `Map<K, V>` ledger snapshot.
#[derive(Debug, Clone)]
pub struct CompactMap<K, V> {
    inner: BTreeMap<K, V>,
}

impl<K: Ord, V> CompactMap<K, V> {
    #[must_use]
    pub fn new(inner: BTreeMap<K, V>) -> Self {
        Self { inner }
    }
    #[must_use]
    pub fn lookup(&self, k: &K) -> Option<&V> {
        self.inner.get(k)
    }
    #[must_use]
    pub fn member(&self, k: &K) -> bool {
        self.inner.contains_key(k)
    }
    #[must_use]
    pub fn size(&self) -> u64 {
        self.inner.len() as u64
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
    pub fn iter(&self) -> std::collections::btree_map::Iter<'_, K, V> {
        self.inner.iter()
    }
    #[must_use]
    pub fn into_inner(self) -> BTreeMap<K, V> {
        self.inner
    }
}

impl<'a, K: Ord, V> IntoIterator for &'a CompactMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::collections::btree_map::Iter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K: Ord, V> IntoIterator for CompactMap<K, V> {
    type Item = (K, V);
    type IntoIter = std::collections::btree_map::IntoIter<K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.inner.into_iter()
    }
}

/// Typed wrapper over a `Set<T>` snapshot.
#[derive(Debug, Clone)]
pub struct CompactSet<T> {
    inner: BTreeSet<T>,
}

impl<T: Ord> CompactSet<T> {
    #[must_use]
    pub fn new(elements: Vec<T>) -> Self {
        Self {
            inner: elements.into_iter().collect(),
        }
    }
    #[must_use]
    pub fn member(&self, t: &T) -> bool {
        self.inner.contains(t)
    }
    #[must_use]
    pub fn size(&self) -> u64 {
        self.inner.len() as u64
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
    pub fn iter(&self) -> std::collections::btree_set::Iter<'_, T> {
        self.inner.iter()
    }
}

impl<'a, T: Ord> IntoIterator for &'a CompactSet<T> {
    type Item = &'a T;
    type IntoIter = std::collections::btree_set::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Typed wrapper over a `List<T>` snapshot.
#[derive(Debug, Clone)]
pub struct CompactList<T> {
    inner: Vec<T>,
}

impl<T> CompactList<T> {
    #[must_use]
    pub fn new(inner: Vec<T>) -> Self {
        Self { inner }
    }
    #[must_use]
    pub fn head(&self) -> Option<&T> {
        self.inner.first()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
    #[must_use]
    pub fn length(&self) -> u64 {
        self.inner.len() as u64
    }
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.inner.iter()
    }
    #[must_use]
    pub fn into_inner(self) -> Vec<T> {
        self.inner
    }
}

impl<'a, T> IntoIterator for &'a CompactList<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

// Merkle tree snapshot views live in `crate::ledger` —
// [`MerkleTreeSnapshot`](crate::ledger::MerkleTreeSnapshot) and
// [`HistoricMerkleTreeSnapshot`](crate::ledger::HistoricMerkleTreeSnapshot)
// are the single canonical types; FFI bindings (uniffi / napi / wasm)
// re-expose them under the same names.

// ---------------------------------------------------------------------------
// Named scalar / tuple shapes (descriptor projections)
// ---------------------------------------------------------------------------

/// Point in the embedded elliptic curve. Field elements are little-
/// endian 32-byte BLS-scalar repr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JubjubPoint {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

/// Point on secp256k1. `x` and `y` are little-endian 32-byte values in
/// the secp256k1 base field; `identity` flags the point at infinity,
/// which has no coordinate representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secp256k1Point {
    pub x: [u8; 32],
    pub y: [u8; 32],
    pub identity: bool,
}

/// Point on secp256r1 (P-256), laid out as [`Secp256k1Point`]: `x` and
/// `y` little-endian in the secp256r1 base field, `identity` flagging
/// the point at infinity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secp256r1Point {
    pub x: [u8; 32],
    pub y: [u8; 32],
    pub identity: bool,
}

/// Point on Curve25519 in twisted-Edwards form. `x` and `y` are
/// little-endian 32-byte values in the Curve25519 base field. Unlike
/// the secp curves there is no identity flag: the identity is the
/// ordinary point `(0, 1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Curve25519Point {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

// The `RuntimeValue` shape of each point is the object
// `ir::descriptor::encode_literal` accepts for its descriptor and
// `decode_aligned_value_full` produces: coordinates as 32-byte
// little-endian `Bytes`, the secp identity flag as a `Bool`.

fn point_object(
    value: RuntimeValue,
    what: &str,
) -> Result<BTreeMap<String, RuntimeValue>, ValueProjectionError> {
    match value {
        RuntimeValue::Object(o) => Ok(o),
        other => Err(ValueProjectionError::new(format!(
            "expected Object for {what}, got {}",
            other.type_label()
        ))),
    }
}

fn point_entry(
    obj: &mut BTreeMap<String, RuntimeValue>,
    key: &str,
    what: &str,
) -> Result<RuntimeValue, ValueProjectionError> {
    obj.remove(key)
        .ok_or_else(|| ValueProjectionError::new(format!("{what} missing field `{key}`")))
}

macro_rules! edwards_point_value {
    ($ty:ident) => {
        impl From<$ty> for RuntimeValue {
            fn from(p: $ty) -> Self {
                RuntimeValue::Object(BTreeMap::from([
                    ("x".to_owned(), RuntimeValue::from(p.x)),
                    ("y".to_owned(), RuntimeValue::from(p.y)),
                ]))
            }
        }

        impl TryFrom<RuntimeValue> for $ty {
            type Error = ValueProjectionError;
            fn try_from(value: RuntimeValue) -> Result<Self, Self::Error> {
                let what = stringify!($ty);
                let mut obj = point_object(value, what)?;
                Ok(Self {
                    x: point_entry(&mut obj, "x", what)?.try_into()?,
                    y: point_entry(&mut obj, "y", what)?.try_into()?,
                })
            }
        }
    };
}

macro_rules! weierstrass_point_value {
    ($ty:ident) => {
        impl From<$ty> for RuntimeValue {
            fn from(p: $ty) -> Self {
                RuntimeValue::Object(BTreeMap::from([
                    ("x".to_owned(), RuntimeValue::from(p.x)),
                    ("y".to_owned(), RuntimeValue::from(p.y)),
                    ("identity".to_owned(), RuntimeValue::Bool(p.identity)),
                ]))
            }
        }

        impl TryFrom<RuntimeValue> for $ty {
            type Error = ValueProjectionError;
            fn try_from(value: RuntimeValue) -> Result<Self, Self::Error> {
                let what = stringify!($ty);
                let mut obj = point_object(value, what)?;
                Ok(Self {
                    x: point_entry(&mut obj, "x", what)?.try_into()?,
                    y: point_entry(&mut obj, "y", what)?.try_into()?,
                    identity: point_entry(&mut obj, "identity", what)?.try_into()?,
                })
            }
        }
    };
}

edwards_point_value!(JubjubPoint);
edwards_point_value!(Curve25519Point);
weierstrass_point_value!(Secp256k1Point);
weierstrass_point_value!(Secp256r1Point);

/// Hash value of a Merkle tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MerkleTreeDigest {
    pub field: [u8; 32],
}

/// Entry in a Merkle path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MerkleTreePathEntry {
    pub sibling: MerkleTreeDigest,
    pub goes_left: bool,
}

/// Path demonstrating inclusion in a Merkle tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerkleTreePath<A> {
    pub leaf: A,
    pub path: Vec<MerkleTreePathEntry>,
}

/// Coin public-key wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZswapCoinPublicKey {
    pub bytes: [u8; 32],
}

/// Contract-address wrapper (the descriptor-projection shape; distinct
/// from [`moonproof_ledger::coin_structure::contract::ContractAddress`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContractAddress {
    pub bytes: [u8; 32],
}

/// Shielded coin descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedCoinInfo {
    pub nonce: [u8; 32],
    pub color: [u8; 32],
    pub value: u128,
}

/// Recipient of a coin produced by a circuit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipient {
    pub is_left: bool,
    pub left: ZswapCoinPublicKey,
    pub right: ContractAddress,
}

/// Shielded-coin recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedCoinRecipient {
    pub is_left: bool,
    pub left: ZswapCoinPublicKey,
    pub right: ContractAddress,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_view_methods() {
        let m = CompactMap::new(BTreeMap::from([
            ("a".to_owned(), 1u64),
            ("b".to_owned(), 2),
        ]));
        assert_eq!(m.size(), 2);
        assert!(!m.is_empty());
        assert_eq!(m.lookup(&"a".to_owned()).copied(), Some(1));
        assert!(m.member(&"b".to_owned()));
        assert!(!m.member(&"missing".to_owned()));
    }

    #[test]
    fn points_round_trip_through_runtime_value() {
        let (x, y) = ([1u8; 32], [2u8; 32]);
        for p in [
            Secp256k1Point {
                x,
                y,
                identity: false,
            },
            Secp256k1Point {
                x,
                y,
                identity: true,
            },
        ] {
            assert_eq!(Secp256k1Point::try_from(RuntimeValue::from(p)).unwrap(), p);
        }
        let p = Secp256r1Point {
            x,
            y,
            identity: true,
        };
        assert_eq!(Secp256r1Point::try_from(RuntimeValue::from(p)).unwrap(), p);
        let p = Curve25519Point { x, y };
        assert_eq!(Curve25519Point::try_from(RuntimeValue::from(p)).unwrap(), p);
        let p = JubjubPoint { x, y };
        assert_eq!(JubjubPoint::try_from(RuntimeValue::from(p)).unwrap(), p);
    }

    #[test]
    fn weierstrass_point_without_identity_flag_is_rejected() {
        let edwards = RuntimeValue::from(Curve25519Point {
            x: [1; 32],
            y: [2; 32],
        });
        let err = Secp256r1Point::try_from(edwards).unwrap_err();
        assert!(err.0.contains("identity"), "{err}");
    }

    #[test]
    fn list_view_methods() {
        let l: CompactList<u64> = CompactList::new(vec![10, 20, 30]);
        assert_eq!(l.length(), 3);
        assert_eq!(l.head().copied(), Some(10));
        assert!(!l.is_empty());
    }
}
