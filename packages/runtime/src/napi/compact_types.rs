//! Bindings for [`moonproof_runtime::compact_types`] — typed
//! wrappers + named shapes returned by codegen-emitted contract
//! bindings (Compact{Map,Set,List,MerkleTreeView,HistoricMerkleTreeView}
//! plus the named scalar / tuple shapes).
//!
//! Generic types (`CompactMap<K, V>`, `CompactSet<T>`, `CompactList<T>`,
//! `MerkleTreePath<A>`) bind as `RuntimeValue`-carrying records — the
//! generic parameter is erased through the runtime value enum so a
//! single record type covers every monomorphization.

use moonproof_runtime::compact_types as rt_ct;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::contract_state::MapEntry;
use crate::napi::runtime_value::RuntimeValue;

// =====================================================================
// Multi-element storage views
// =====================================================================

/// Typed wrapper over a `Map<K, V>` ledger snapshot. Entries carry
/// `RuntimeValue`-typed keys and values.
#[napi(object)]
pub struct CompactMap {
    pub entries: Vec<MapEntry>,
}

impl CompactMap {
    pub(crate) fn from_entries(entries: Vec<MapEntry>) -> Self {
        Self { entries }
    }
}

/// Typed wrapper over a `Set<T>` snapshot.
#[napi(object)]
pub struct CompactSet {
    pub elements: Vec<RuntimeValue>,
}

/// Typed wrapper over a `List<T>` snapshot.
#[napi(object)]
pub struct CompactList {
    pub elements: Vec<RuntimeValue>,
}

// =====================================================================
// Merkle tree views (live + history)
// =====================================================================

/// Summary view of a `MerkleTree<depth, T>` field.
#[napi(object)]
pub struct CompactMerkleTreeView {
    /// 32 bytes when populated; empty buffer when the tree has no
    /// leaves (matches the Rust source's `Vec<u8>` byte-honest shape).
    pub root: Uint8Array,
    pub height: u32,
}

impl CompactMerkleTreeView {
    pub(crate) fn from_rust(v: rt_ct::CompactMerkleTreeView) -> Self {
        Self {
            root: Uint8Array::from(v.root),
            height: u32::from(v.height),
        }
    }
}

/// Summary view of a `HistoricMerkleTree<depth, T>` field.
#[napi(object)]
pub struct CompactHistoricMerkleTreeView {
    pub live: CompactMerkleTreeView,
    pub history: Vec<CompactMerkleTreeView>,
}

impl CompactHistoricMerkleTreeView {
    pub(crate) fn from_rust(v: rt_ct::CompactHistoricMerkleTreeView) -> Self {
        Self {
            live: CompactMerkleTreeView::from_rust(v.live),
            history: v
                .history
                .into_iter()
                .map(CompactMerkleTreeView::from_rust)
                .collect(),
        }
    }
}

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
/// from [`midnight_coin_structure::contract::ContractAddress`].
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
