//! Typed view wrappers around the JSON snapshots produced by
//! `runtime::ledger` for the multi-element storage shapes
//! (Map / Set / List / MerkleTree / HistoricMerkleTree).
//!
//! These mirror the per-shape op-class methods that compactc's TS
//! ledger emission exposes
//! (`compact/compiler/typescript-passes.ss:935-1028`) — `lookup`,
//! `member`, `size`, `is_empty`, `head`, `length`, `root`,
//! `check_root`, etc. — translated to idiomatic Rust.
//!
//! The wrappers are dumb owned snapshots: there's no on-chain
//! re-query inside the view methods. Codegen-rust emits one async
//! ledger-reader fn per field that fetches a fresh snapshot, so each
//! call to `c.ledger.balances()` returns a `CompactMap` reflecting
//! the chain head at fetch time. Mirrors what midnight-js's
//! contract-state JS proxy does after fetching the typed ledger
//! state.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::decode::{as_object, as_string, as_vec, object_field, DecodeError, DecodeResult};

/// Typed wrapper over a `Map<K, V>` ledger snapshot, mirroring the
/// midnight-js shape: `lookup(k) -> Option<&V>`, `member(k) -> bool`,
/// `size()`, `is_empty()`, plus iteration. Generated code returns
/// this from every map-shaped ledger reader.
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

/// Typed wrapper over a `List<T>` snapshot. Compact lists are bounded
/// (≤ 16 entries on the wire) but consumers don't need to know that;
/// the methods mirror midnight-js's interface — `head`, `is_empty`,
/// `length`, plus `iter`.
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

/// Summary view of a `MerkleTree<depth, T>` ledger field. The full
/// tree is rarely useful at the read boundary (potentially huge); the
/// runtime helper returns `{ root, height }` and we surface it as a
/// typed struct so generated code reads `m.root()` / `m.height()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactMerkleTreeView {
    /// Hex root digest. Empty when the tree has no leaves.
    pub root: String,
    /// Tree depth at the time of the read.
    pub height: u8,
}

impl CompactMerkleTreeView {
    #[must_use]
    pub fn root(&self) -> &str {
        &self.root
    }
    #[must_use]
    pub fn height(&self) -> u8 {
        self.height
    }
    /// Mirrors midnight-js's `MerkleTree.isFull()` — without the full
    /// tree state we can't tell, so this surfaces as `false`.
    /// Consumers that need a definitive answer pull the full ledger
    /// state and inspect it directly.
    #[must_use]
    pub fn is_full(&self) -> bool {
        false
    }
}

/// Summary view of a `HistoricMerkleTree<depth, T>` field — the live
/// tree plus a bounded history window of prior roots.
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
    /// Mirrors `HistoricMerkleTree.checkRoot(r)` — true when `root`
    /// equals the live root or appears anywhere in the history
    /// window.
    pub fn check_root(&self, root: &str) -> bool {
        if self.live.root == root {
            return true;
        }
        self.history.iter().any(|h| h.root == root)
    }
}

/// Decode the runtime's `read_merkle_tree_field` JSON output into
/// the typed view.
pub fn decode_merkle_tree_view(v: &Value) -> DecodeResult<CompactMerkleTreeView> {
    let obj = as_object(v)?;
    let root = as_string(object_field(obj, "root")?)?;
    let height_raw = object_field(obj, "height")?;
    let height = height_raw
        .as_u64()
        .ok_or_else(|| DecodeError::new("MerkleTree height was not a number".to_owned()))?;
    let height = u8::try_from(height).map_err(|e| {
        DecodeError::new(format!("MerkleTree height {height} doesn't fit u8: {e}"))
    })?;
    Ok(CompactMerkleTreeView { root, height })
}

/// Decode the runtime's `read_historic_merkle_tree_field` JSON
/// output into the typed view.
pub fn decode_historic_merkle_tree_view(
    v: &Value,
) -> DecodeResult<CompactHistoricMerkleTreeView> {
    let obj = as_object(v)?;
    let live = decode_merkle_tree_view(object_field(obj, "live")?)?;
    let history_raw = object_field(obj, "history")?;
    let history = as_vec(history_raw, decode_merkle_tree_view)?;
    Ok(CompactHistoricMerkleTreeView { live, history })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn merkle_view_decodes() {
        let v = json!({"root": "deadbeef", "height": 3});
        let mt = decode_merkle_tree_view(&v).unwrap();
        assert_eq!(mt.root(), "deadbeef");
        assert_eq!(mt.height(), 3);
    }

    #[test]
    fn historic_merkle_view_check_root_walks_window() {
        let v = json!({
            "live": {"root": "aaaa", "height": 2},
            "history": [
                {"root": "bbbb", "height": 2},
                {"root": "cccc", "height": 2},
            ],
        });
        let h = decode_historic_merkle_tree_view(&v).unwrap();
        assert!(h.check_root("aaaa"));
        assert!(h.check_root("cccc"));
        assert!(!h.check_root("dead"));
    }
}
