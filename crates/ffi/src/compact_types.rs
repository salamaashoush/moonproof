//! `UniFFI` Records for the named scalar/tuple shapes that descriptor
//! walking can return (`JubjubPoint` / `MerkleTreeDigest` / Recipient /
//! `ShieldedCoinInfo` / etc.). Generic-erased Compact storage views
//! (`Map<K,V>` / `Set<T>` / `List<T>`) come back as
//! `Vec<MapEntry>` / `Vec<RuntimeValue>` from `ContractStateHandle`
//! readers — no separate erased Record needed. Merkle tree views ride
//! through `MerkleTreeSnapshot` / `HistoricMerkleTreeSnapshot`
//! (defined in [`crate::contract_state`]) which mirror
//! [`moonproof_runtime::ledger::MerkleTreeSnapshot`] /
//! [`moonproof_runtime::ledger::HistoricMerkleTreeSnapshot`] one-to-one.

use moonproof_runtime::compact_types as rt_ct;

use crate::runtime_value::RuntimeValue;

// =====================================================================
// Named scalar / tuple shapes (descriptor projections)
// =====================================================================

/// Point in the embedded elliptic curve. Field elements are little-
/// endian 32-byte BLS-scalar repr.
#[derive(Clone, uniffi::Record)]
pub struct JubjubPoint {
    pub x: Vec<u8>,
    pub y: Vec<u8>,
}

impl From<rt_ct::JubjubPoint> for JubjubPoint {
    fn from(p: rt_ct::JubjubPoint) -> Self {
        Self {
            x: p.x.to_vec(),
            y: p.y.to_vec(),
        }
    }
}

/// Point on secp256k1. `x` and `y` are little-endian 32-byte values in
/// the secp256k1 base field; `identity` flags the point at infinity.
#[derive(Clone, uniffi::Record)]
pub struct Secp256k1Point {
    pub x: Vec<u8>,
    pub y: Vec<u8>,
    pub identity: bool,
}

impl From<rt_ct::Secp256k1Point> for Secp256k1Point {
    fn from(p: rt_ct::Secp256k1Point) -> Self {
        Self {
            x: p.x.to_vec(),
            y: p.y.to_vec(),
            identity: p.identity,
        }
    }
}

/// Point on secp256r1 (P-256), laid out as [`Secp256k1Point`] over the
/// secp256r1 base field.
#[derive(Clone, uniffi::Record)]
pub struct Secp256r1Point {
    pub x: Vec<u8>,
    pub y: Vec<u8>,
    pub identity: bool,
}

impl From<rt_ct::Secp256r1Point> for Secp256r1Point {
    fn from(p: rt_ct::Secp256r1Point) -> Self {
        Self {
            x: p.x.to_vec(),
            y: p.y.to_vec(),
            identity: p.identity,
        }
    }
}

/// Point on Curve25519 in twisted-Edwards form. `x` and `y` are
/// little-endian 32-byte values in the Curve25519 base field; the
/// identity is `(0, 1)`, so there is no flag.
#[derive(Clone, uniffi::Record)]
pub struct Curve25519Point {
    pub x: Vec<u8>,
    pub y: Vec<u8>,
}

impl From<rt_ct::Curve25519Point> for Curve25519Point {
    fn from(p: rt_ct::Curve25519Point) -> Self {
        Self {
            x: p.x.to_vec(),
            y: p.y.to_vec(),
        }
    }
}

/// Hash value of a Merkle tree (32-byte digest).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MerkleTreeDigest {
    pub field: Vec<u8>,
}

impl From<rt_ct::MerkleTreeDigest> for MerkleTreeDigest {
    fn from(d: rt_ct::MerkleTreeDigest) -> Self {
        Self {
            field: d.field.to_vec(),
        }
    }
}

/// Entry in a Merkle path.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MerkleTreePathEntry {
    pub sibling: MerkleTreeDigest,
    pub goes_left: bool,
}

impl From<rt_ct::MerkleTreePathEntry> for MerkleTreePathEntry {
    fn from(e: rt_ct::MerkleTreePathEntry) -> Self {
        Self {
            sibling: e.sibling.into(),
            goes_left: e.goes_left,
        }
    }
}

/// Path demonstrating inclusion in a Merkle tree. The `leaf` is the
/// generic parameter erased through [`RuntimeValue`] so a single
/// record type covers every monomorphization.
#[derive(Clone, uniffi::Record)]
pub struct MerkleTreePath {
    pub leaf: RuntimeValue,
    pub path: Vec<MerkleTreePathEntry>,
}

/// Coin public-key wrapper (32 bytes).
#[derive(Clone, uniffi::Record)]
pub struct CompactZswapCoinPublicKey {
    pub bytes: Vec<u8>,
}

impl From<rt_ct::ZswapCoinPublicKey> for CompactZswapCoinPublicKey {
    fn from(k: rt_ct::ZswapCoinPublicKey) -> Self {
        Self {
            bytes: k.bytes.to_vec(),
        }
    }
}

/// Contract-address wrapper — the descriptor-projection shape; distinct
/// from [`moonproof_ledger::coin_structure::contract::ContractAddress`].
#[derive(Clone, uniffi::Record)]
pub struct CompactContractAddress {
    pub bytes: Vec<u8>,
}

impl From<rt_ct::ContractAddress> for CompactContractAddress {
    fn from(a: rt_ct::ContractAddress) -> Self {
        Self {
            bytes: a.bytes.to_vec(),
        }
    }
}

/// Shielded coin descriptor. `value` is the on-chain `u128` rendered
/// as a decimal string — `UniFFI` bindings have no native 128-bit
/// integer type.
#[derive(Clone, uniffi::Record)]
pub struct CompactShieldedCoinInfo {
    pub nonce: Vec<u8>,
    pub color: Vec<u8>,
    pub value: String,
}

impl From<rt_ct::ShieldedCoinInfo> for CompactShieldedCoinInfo {
    fn from(c: rt_ct::ShieldedCoinInfo) -> Self {
        Self {
            nonce: c.nonce.to_vec(),
            color: c.color.to_vec(),
            value: c.value.to_string(),
        }
    }
}

/// Recipient of a coin produced by a circuit.
#[derive(Clone, uniffi::Record)]
pub struct CompactRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

impl From<rt_ct::Recipient> for CompactRecipient {
    fn from(r: rt_ct::Recipient) -> Self {
        Self {
            is_left: r.is_left,
            left: r.left.into(),
            right: r.right.into(),
        }
    }
}

/// Shielded-coin recipient.
#[derive(Clone, uniffi::Record)]
pub struct CompactShieldedCoinRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

impl From<rt_ct::ShieldedCoinRecipient> for CompactShieldedCoinRecipient {
    fn from(r: rt_ct::ShieldedCoinRecipient) -> Self {
        Self {
            is_left: r.is_left,
            left: r.left.into(),
            right: r.right.into(),
        }
    }
}
