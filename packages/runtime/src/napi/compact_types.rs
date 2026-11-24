//! napi bindings for the named scalar/tuple shapes that descriptor
//! walking can return (`JubjubPoint` / `MerkleTreeDigest` /
//! `Recipient` / `ShieldedCoinInfo` / etc.). Generic-erased Compact
//! storage views (`Map<K,V>` / `Set<T>` / `List<T>`) come back as
//! `Array<MapEntry>` / `Array<RuntimeValue>` from
//! `ContractStateHandle` readers — no separate erased Record needed.
//! Merkle tree views ride through `MerkleTreeSnapshot` /
//! `HistoricMerkleTreeSnapshot` (defined in `super::contract_state`)
//! which mirror [`moonproof_runtime::ledger::MerkleTreeSnapshot`] /
//! [`moonproof_runtime::ledger::HistoricMerkleTreeSnapshot`] one-to-one.

use moonproof_runtime::compact_types as rt_ct;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::runtime_value::RuntimeValue;

// =====================================================================
// Named scalar / tuple shapes (descriptor projections)
// =====================================================================

/// Point in the embedded elliptic curve. Field elements are
/// little-endian 32-byte BLS-scalar repr.
#[napi(object)]
pub struct JubjubPoint {
    pub x: Uint8Array,
    pub y: Uint8Array,
}

impl JubjubPoint {
    pub(crate) fn from_rust(p: rt_ct::JubjubPoint) -> Self {
        Self {
            x: Uint8Array::from(p.x.to_vec()),
            y: Uint8Array::from(p.y.to_vec()),
        }
    }
}

/// Point on secp256k1. `x` and `y` are little-endian 32-byte values in
/// the secp256k1 base field; `identity` flags the point at infinity.
// napi-rs would export this as `Secp256K1Point`; the generated bindings
// codegen's TypeScript emit imports it by the name compact-runtime and
// `moonproof_runtime` use.
#[napi(object, js_name = "Secp256k1Point")]
pub struct Secp256k1Point {
    pub x: Uint8Array,
    pub y: Uint8Array,
    pub identity: bool,
}

/// Point on secp256r1 (P-256), laid out as [`Secp256k1Point`] over the
/// secp256r1 base field.
// napi-rs would export this as `Secp256R1Point`; the generated bindings
// codegen's TypeScript emit imports it by the name compact-runtime and
// `moonproof_runtime` use.
#[napi(object, js_name = "Secp256r1Point")]
pub struct Secp256r1Point {
    pub x: Uint8Array,
    pub y: Uint8Array,
    pub identity: bool,
}

/// Point on Curve25519 in twisted-Edwards form. `x` and `y` are
/// little-endian 32-byte values in the Curve25519 base field; the
/// identity is `(0, 1)`, so there is no flag.
#[napi(object)]
pub struct Curve25519Point {
    pub x: Uint8Array,
    pub y: Uint8Array,
}

/// Hash value of a Merkle tree.
#[napi(object)]
pub struct MerkleTreeDigest {
    pub field: Uint8Array,
}

impl MerkleTreeDigest {
    pub(crate) fn from_rust(d: rt_ct::MerkleTreeDigest) -> Self {
        Self {
            field: Uint8Array::from(d.field.to_vec()),
        }
    }
}

/// Entry in a Merkle path.
#[napi(object)]
pub struct MerkleTreePathEntry {
    pub sibling: MerkleTreeDigest,
    pub goes_left: bool,
}

impl MerkleTreePathEntry {
    pub(crate) fn from_rust(e: rt_ct::MerkleTreePathEntry) -> Self {
        Self {
            sibling: MerkleTreeDigest::from_rust(e.sibling),
            goes_left: e.goes_left,
        }
    }
}

/// Path demonstrating inclusion in a Merkle tree. The `leaf` is the
/// generic parameter erased through `RuntimeValue` so a single record
/// type covers every monomorphization.
#[napi(object)]
pub struct MerkleTreePath {
    pub leaf: RuntimeValue,
    pub path: Vec<MerkleTreePathEntry>,
}

/// Coin public-key wrapper.
#[napi(object)]
pub struct CompactZswapCoinPublicKey {
    pub bytes: Uint8Array,
}

impl CompactZswapCoinPublicKey {
    pub(crate) fn from_rust(k: rt_ct::ZswapCoinPublicKey) -> Self {
        Self {
            bytes: Uint8Array::from(k.bytes.to_vec()),
        }
    }
}

/// Contract-address wrapper — the descriptor-projection shape; distinct
/// from [`moonproof_ledger::coin_structure::contract::ContractAddress`].
#[napi(object)]
pub struct CompactContractAddress {
    pub bytes: Uint8Array,
}

impl CompactContractAddress {
    pub(crate) fn from_rust(a: rt_ct::ContractAddress) -> Self {
        Self {
            bytes: Uint8Array::from(a.bytes.to_vec()),
        }
    }
}

/// Shielded coin descriptor.
#[napi(object)]
pub struct CompactShieldedCoinInfo {
    pub nonce: Uint8Array,
    pub color: Uint8Array,
    /// On-chain `value` is `u128`; surfaced as `BigInt` to preserve
    /// full range without truncation.
    pub value: BigInt,
}

impl CompactShieldedCoinInfo {
    pub(crate) fn from_rust(c: rt_ct::ShieldedCoinInfo) -> Self {
        Self {
            nonce: Uint8Array::from(c.nonce.to_vec()),
            color: Uint8Array::from(c.color.to_vec()),
            value: u128_to_bigint(c.value),
        }
    }
}

/// Recipient of a coin produced by a circuit.
#[napi(object)]
pub struct CompactRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

impl CompactRecipient {
    pub(crate) fn from_rust(r: rt_ct::Recipient) -> Self {
        Self {
            is_left: r.is_left,
            left: CompactZswapCoinPublicKey::from_rust(r.left),
            right: CompactContractAddress::from_rust(r.right),
        }
    }
}

/// Shielded-coin recipient.
#[napi(object)]
pub struct CompactShieldedCoinRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

impl CompactShieldedCoinRecipient {
    pub(crate) fn from_rust(r: rt_ct::ShieldedCoinRecipient) -> Self {
        Self {
            is_left: r.is_left,
            left: CompactZswapCoinPublicKey::from_rust(r.left),
            right: CompactContractAddress::from_rust(r.right),
        }
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn u128_to_bigint(v: u128) -> BigInt {
    let lo = v as u64;
    let hi = (v >> 64) as u64;
    BigInt {
        sign_bit: false,
        words: vec![lo, hi],
    }
}
