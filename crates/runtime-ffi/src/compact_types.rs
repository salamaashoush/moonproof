//! UniFFI Records for the Compact storage views (Map / Set / List /
//! Merkle tree projections + named scalar/tuple shapes).
//!
//! Generic types (`CompactMap<K, V>`, `CompactSet<T>`, `CompactList<T>`,
//! `MerkleTreePath<A>`) bind as [`FfiRuntimeValue`]-carrying records —
//! the generic parameter is erased through the runtime value enum so a
//! single record type covers every monomorphization. Same trick the
//! napi side uses (see `packages/runtime/src/napi/compact_types.rs`).

use moonproof_runtime::compact_types as rt_ct;

use crate::contract_state::MapEntry;
use crate::runtime_value::FfiRuntimeValue;

// =====================================================================
// Multi-element storage views
// =====================================================================

/// Typed wrapper over a `Map<K, V>` ledger snapshot.
#[derive(Clone, uniffi::Record)]
pub struct CompactMap {
    pub entries: Vec<MapEntry>,
}

/// Typed wrapper over a `Set<T>` snapshot.
#[derive(Clone, uniffi::Record)]
pub struct CompactSet {
    pub elements: Vec<FfiRuntimeValue>,
}

/// Typed wrapper over a `List<T>` snapshot.
#[derive(Clone, uniffi::Record)]
pub struct CompactList {
    pub elements: Vec<FfiRuntimeValue>,
}

// =====================================================================
// Merkle tree views (live + history)
// =====================================================================

/// Summary view of a `MerkleTree<depth, T>` field.
#[derive(Clone, uniffi::Record)]
pub struct CompactMerkleTreeView {
    /// 32 bytes when populated; empty buffer when the tree has no
    /// leaves.
    pub root: Vec<u8>,
    pub height: u32,
}

impl From<rt_ct::CompactMerkleTreeView> for CompactMerkleTreeView {
    fn from(v: rt_ct::CompactMerkleTreeView) -> Self {
        Self {
            root: v.root,
            height: u32::from(v.height),
        }
    }
}

/// Summary view of a `HistoricMerkleTree<depth, T>` field.
#[derive(Clone, uniffi::Record)]
pub struct CompactHistoricMerkleTreeView {
    pub live: CompactMerkleTreeView,
    pub history: Vec<CompactMerkleTreeView>,
}

impl From<rt_ct::CompactHistoricMerkleTreeView> for CompactHistoricMerkleTreeView {
    fn from(v: rt_ct::CompactHistoricMerkleTreeView) -> Self {
        Self {
            live: v.live.into(),
            history: v.history.into_iter().map(Into::into).collect(),
        }
    }
}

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

/// Hash value of a Merkle tree (32-byte digest).
#[derive(Clone, uniffi::Record)]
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
#[derive(Clone, uniffi::Record)]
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
/// generic parameter erased through [`FfiRuntimeValue`] so a single
/// record type covers every monomorphization.
#[derive(Clone, uniffi::Record)]
pub struct MerkleTreePath {
    pub leaf: FfiRuntimeValue,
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
/// from [`midnight_coin_structure::contract::ContractAddress`].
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
/// as a decimal string — UniFFI bindings have no native 128-bit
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
