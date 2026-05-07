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

/// Summary view of a `MerkleTree<depth, T>` field — root + height.
/// `root` is byte-honest: an empty `Vec` when the tree has no leaves
/// (matches the `MerkleTreeSnapshot.root` shape), otherwise the
/// 32-byte digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactMerkleTreeView {
    pub root: Vec<u8>,
    pub height: u8,
}

impl CompactMerkleTreeView {
    #[must_use]
    pub fn root(&self) -> &[u8] {
        &self.root
    }
    /// Hex-encoded form of `root` for human-readable display. Builds a
    /// fresh `String`; consumers that just compare digests should use
    /// [`Self::root`] directly to avoid the encode round-trip.
    #[must_use]
    pub fn root_hex(&self) -> String {
        hex::encode(&self.root)
    }
    #[must_use]
    pub fn height(&self) -> u8 {
        self.height
    }
    #[must_use]
    pub fn is_full(&self) -> bool {
        false
    }
}

/// Summary view of a `HistoricMerkleTree<depth, T>` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactHistoricMerkleTreeView {
    pub live: CompactMerkleTreeView,
    pub history: Vec<CompactMerkleTreeView>,
}

impl CompactHistoricMerkleTreeView {
    #[must_use]
    pub fn live(&self) -> &CompactMerkleTreeView {
        &self.live
    }
    #[must_use]
    pub fn history(&self) -> &[CompactMerkleTreeView] {
        &self.history
    }
    /// Byte-wise `root` membership check — live + every entry in the
    /// rolling history window.
    pub fn check_root(&self, root: &[u8]) -> bool {
        if self.live.root.as_slice() == root {
            return true;
        }
        self.history.iter().any(|h| h.root.as_slice() == root)
    }
}

// ---------------------------------------------------------------------------
// Named scalar / tuple shapes (descriptor projections)
// ---------------------------------------------------------------------------

/// Point in the embedded elliptic curve. Field elements are little-
/// endian 32-byte BLS-scalar repr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JubjubPoint {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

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
/// from [`midnight_coin_structure::contract::ContractAddress`]).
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
        let m = CompactMap::new(BTreeMap::from([("a".to_owned(), 1u64), ("b".to_owned(), 2)]));
        assert_eq!(m.size(), 2);
        assert!(!m.is_empty());
        assert_eq!(m.lookup(&"a".to_owned()).copied(), Some(1));
        assert!(m.member(&"b".to_owned()));
        assert!(!m.member(&"missing".to_owned()));
    }

    #[test]
    fn list_view_methods() {
        let l: CompactList<u64> = CompactList::new(vec![10, 20, 30]);
        assert_eq!(l.length(), 3);
        assert_eq!(l.head().copied(), Some(10));
        assert!(!l.is_empty());
    }

    #[test]
    fn historic_check_root_walks_window() {
        let h = CompactHistoricMerkleTreeView {
            live: CompactMerkleTreeView {
                root: vec![0xaa],
                height: 2,
            },
            history: vec![
                CompactMerkleTreeView {
                    root: vec![0xbb],
                    height: 2,
                },
                CompactMerkleTreeView {
                    root: vec![0xcc],
                    height: 2,
                },
            ],
        };
        assert!(h.check_root(&[0xaa]));
        assert!(h.check_root(&[0xcc]));
        assert!(!h.check_root(&[0xde]));
    }
}
