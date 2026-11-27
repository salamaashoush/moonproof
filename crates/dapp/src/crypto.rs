//! Compact off-chain cryptography and Merkle tree helpers.
//!
//! Matches Compact's built-in `transientHash`, `degradeToTransient`, and
//! `merkleTreePathRoot<DEPTH, Bytes<32>>` semantics so Rust dapps never have
//! to import `moonproof-ledger` or re-implement BLS12-381 Poseidon trees.

use std::collections::BTreeMap;

use moonproof_ledger::onchain_runtime::state::{ContractState, StateValue};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
use moonproof_ledger::transient_crypto::hash::{
    degrade_to_transient as ledger_degrade_to_transient, transient_hash as ledger_transient_hash,
    HashOutput,
};
use moonproof_ledger::transient_crypto::merkle_tree::leaf_hash as ledger_leaf_hash;
use moonproof_runtime::{ledger as rt_ledger, walker};
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue;
use sha2::{Digest, Sha256};

use crate::error::{SdkError, SdkResult};

/// Maximum supported depth for dense off-chain Merkle tree construction
/// (`2^16 = 65_536` leaves).
pub const MAX_MERKLE_DEPTH: usize = 16;

/// Compact runtime leaf-hash domain separator (`"mdn:lh"`).
const LEAF_DOMAIN_SEP: &[u8; 6] = b"mdn:lh";

/// One step in a Compact `MerkleTreePath<DEPTH, Bytes<32>>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactMerkleEntry {
    /// Sibling node digest encoded as 32 little-endian field bytes.
    pub sibling: [u8; 32],
    /// `true` when the current node is the left child (sibling sits on the right).
    pub goes_left: bool,
}

/// Inclusion proof matching Compact's `MerkleTreePath<DEPTH, Bytes<32>>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactMerklePath {
    /// The 32-byte leaf value being proven.
    pub leaf: [u8; 32],
    /// Sibling hashes from bottom (leaf layer) to top (just below root).
    pub path: Vec<CompactMerkleEntry>,
    /// Reconstructed Merkle root field element as 32 little-endian bytes.
    pub root: [u8; 32],
}

impl CompactMerklePath {
    /// Convert into the [`RuntimeValue`] object shape expected by Moonproof's
    /// IR interpreter for Compact `MerkleTreePath<DEPTH, Bytes<32>>` witnesses.
    #[must_use]
    pub fn to_runtime_value(&self) -> RuntimeValue {
        let entries = self
            .path
            .iter()
            .map(|entry| {
                RuntimeValue::Object(BTreeMap::from([
                    (
                        "sibling".to_owned(),
                        RuntimeValue::Object(BTreeMap::from([(
                            "field".to_owned(),
                            RuntimeValue::Bytes(entry.sibling.to_vec()),
                        )])),
                    ),
                    ("goes_left".to_owned(), RuntimeValue::Bool(entry.goes_left)),
                ]))
            })
            .collect();

        RuntimeValue::Object(BTreeMap::from([
            ("leaf".to_owned(), RuntimeValue::Bytes(self.leaf.to_vec())),
            ("path".to_owned(), RuntimeValue::Array(entries)),
        ]))
    }
}

fn fr_to_le_bytes32(f: Fr) -> [u8; 32] {
    let bytes = f.as_le_bytes();
    let mut out = [0u8; 32];
    let n = bytes.len().min(32);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

fn fr_from_le_bytes32(bytes: &[u8; 32]) -> SdkResult<Fr> {
    Fr::from_le_bytes(bytes).ok_or_else(|| {
        SdkError::InvalidInput("input is not a canonical BLS12-381 scalar field element".to_owned())
    })
}

/// Convert a 32-byte persistent digest into a BLS12-381 scalar field element,
/// matching Compact's `degradeToTransient(Bytes<32>) -> Field`.
#[must_use]
pub fn degrade_to_transient(bytes32: &[u8; 32]) -> [u8; 32] {
    fr_to_le_bytes32(ledger_degrade_to_transient(HashOutput(*bytes32)))
}

/// Right-pad a UTF-8 string with zero bytes to 32 bytes, matching Compact's
/// `pad(32, s)`. Bytes past 32 are truncated.
#[must_use]
pub fn pad32(label: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    let bytes = label.as_bytes();
    let n = bytes.len().min(32);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

/// Encode a 64-bit unsigned integer as a 32-byte little-endian Compact `Field`
/// representation, matching Compact's `v as Field as Bytes<32>`.
#[must_use]
pub fn field_bytes32(value: u64) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..8].copy_from_slice(&value.to_le_bytes());
    out
}

/// Compute SHA-256 over concatenated byte chunks, matching Compact's
/// `persistentHash<Vector<N, Bytes<32>>>` for fixed-width byte vectors.
#[must_use]
pub fn persistent_hash(chunks: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for chunk in chunks {
        hasher.update(chunk);
    }
    hasher.finalize().into()
}

/// Hash a slice of 32-byte little-endian BLS12-381 field elements with
/// Compact's Poseidon `transientHash`.
pub fn transient_hash(fields: &[[u8; 32]]) -> SdkResult<[u8; 32]> {
    let parsed: Vec<Fr> = fields
        .iter()
        .map(fr_from_le_bytes32)
        .collect::<SdkResult<_>>()?;
    Ok(fr_to_le_bytes32(ledger_transient_hash(&parsed)))
}

/// Hash a 32-byte leaf using Compact's `merkleTreePathRoot<DEPTH, Bytes<32>>`
/// leaf hash (`degradeToTransient(SHA-256("mdn:lh" || leaf))`).
#[must_use]
pub fn leaf_hash_bytes32(leaf: &[u8; 32]) -> [u8; 32] {
    fr_to_le_bytes32(leaf_fr(leaf))
}

fn leaf_fr(leaf: &[u8; 32]) -> Fr {
    let mut h = Sha256::new();
    h.update(LEAF_DOMAIN_SEP);
    h.update(leaf);
    let digest: [u8; 32] = h.finalize().into();
    ledger_degrade_to_transient(HashOutput(digest))
}

/// Build an off-chain Merkle inclusion proof matching Compact's
/// `merkleTreePathRoot<DEPTH, Bytes<32>>` builtin.
///
/// Unused slots up to `2^depth` are zero-padded (`[0u8; 32]`).
pub fn build_merkle_path(
    depth: usize,
    leaves: &[[u8; 32]],
    leaf_index: usize,
) -> SdkResult<CompactMerklePath> {
    if depth == 0 || depth > MAX_MERKLE_DEPTH {
        return Err(SdkError::InvalidInput(format!(
            "merkle depth must be in 1..={MAX_MERKLE_DEPTH}, got {depth}"
        )));
    }
    let slots = 1usize << depth;
    if leaves.len() > slots {
        return Err(SdkError::InvalidInput(format!(
            "too many leaves ({}) for depth-{depth} tree (max {slots})",
            leaves.len()
        )));
    }
    if leaf_index >= leaves.len() {
        return Err(SdkError::InvalidInput(format!(
            "leaf index {leaf_index} out of range for {} leaves",
            leaves.len()
        )));
    }

    let zero = [0u8; 32];
    let mut layer: Vec<Fr> = (0..slots)
        .map(|i| leaf_fr(leaves.get(i).unwrap_or(&zero)))
        .collect();

    let mut entries = Vec::with_capacity(depth);
    let mut idx = leaf_index;
    for _ in 0..depth {
        let is_left = idx.is_multiple_of(2);
        let sibling_idx = if is_left { idx + 1 } else { idx - 1 };
        entries.push(CompactMerkleEntry {
            sibling: fr_to_le_bytes32(layer[sibling_idx]),
            goes_left: is_left,
        });
        layer = layer
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| ledger_transient_hash(pair))
            .collect();
        idx /= 2;
    }

    Ok(CompactMerklePath {
        leaf: leaves[leaf_index],
        path: entries,
        root: fr_to_le_bytes32(layer[0]),
    })
}

/// Extract a live Merkle inclusion proof for a `Bytes<32>` leaf stored in a
/// `HistoricMerkleTree<DEPTH, Bytes<32>>` ledger field of `state`.
///
/// Returns `Ok(None)` if `leaf` is not present in the tree.
pub fn historic_merkle_path_from_state(
    state: &ContractState<InMemoryDB>,
    field_index: usize,
    leaf: &[u8; 32],
) -> SdkResult<Option<RuntimeValue>> {
    let field = rt_ledger::field_at(state, field_index)
        .map_err(|e| SdkError::Chain(format!("read ledger field {field_index}: {e}")))?;
    let StateValue::Array(ref tuple) = field else {
        return Err(SdkError::Chain(format!(
            "ledger field {field_index} is not a HistoricMerkleTree tuple"
        )));
    };
    let Some(tree_sp) = tuple.get(0) else {
        return Ok(None);
    };
    let StateValue::BoundedMerkleTree(tree) = tree_sp else {
        return Err(SdkError::Chain(format!(
            "ledger field {field_index} slot 0 is not a BoundedMerkleTree"
        )));
    };
    let tree = tree.rehash();
    let encoded = walker::encode_literal(
        &TypeDescriptor::Bytes { length: 32 },
        &RuntimeValue::Bytes(leaf.to_vec()),
    )
    .map_err(|e| SdkError::Chain(format!("encode merkle leaf: {e}")))?;
    let hash = ledger_leaf_hash(&ValueReprAlignedValue(encoded));
    let Some(path) = tree.find_path_for_hashed_leaf_within_range(hash, ..) else {
        return Ok(None);
    };
    let entries = path
        .path
        .iter()
        .map(|entry| {
            let sib = fr_to_le_bytes32(entry.sibling.0);
            RuntimeValue::Object(BTreeMap::from([
                (
                    "sibling".to_owned(),
                    RuntimeValue::Object(BTreeMap::from([(
                        "field".to_owned(),
                        RuntimeValue::Bytes(sib.to_vec()),
                    )])),
                ),
                ("goes_left".to_owned(), RuntimeValue::Bool(entry.goes_left)),
            ]))
        })
        .collect();
    Ok(Some(RuntimeValue::Object(BTreeMap::from([
        ("leaf".to_owned(), RuntimeValue::Bytes(leaf.to_vec())),
        ("path".to_owned(), RuntimeValue::Array(entries)),
    ]))))
}

/// Build an `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>`
/// constructor argument targeting a user's coin public key (`is_left = true`).
#[must_use]
pub fn owner_either_coin_pk(coin_public_key: [u8; 32]) -> RuntimeValue {
    RuntimeValue::Object(BTreeMap::from([
        ("is_left".to_owned(), RuntimeValue::Bool(true)),
        (
            "left".to_owned(),
            RuntimeValue::Object(BTreeMap::from([(
                "bytes".to_owned(),
                RuntimeValue::Bytes(coin_public_key.to_vec()),
            )])),
        ),
        (
            "right".to_owned(),
            RuntimeValue::Object(BTreeMap::from([(
                "bytes".to_owned(),
                RuntimeValue::Bytes(vec![0u8; 32]),
            )])),
        ),
    ]))
}

/// Build an `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>`
/// constructor argument targeting a contract address (`is_left = false`).
#[must_use]
pub fn owner_either_contract(contract_address: [u8; 32]) -> RuntimeValue {
    RuntimeValue::Object(BTreeMap::from([
        ("is_left".to_owned(), RuntimeValue::Bool(false)),
        (
            "left".to_owned(),
            RuntimeValue::Object(BTreeMap::from([(
                "bytes".to_owned(),
                RuntimeValue::Bytes(vec![0u8; 32]),
            )])),
        ),
        (
            "right".to_owned(),
            RuntimeValue::Object(BTreeMap::from([(
                "bytes".to_owned(),
                RuntimeValue::Bytes(contract_address.to_vec()),
            )])),
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merkle_path_matches_eu27_compact_vector() {
        let eu27 = [
            "AT", "BE", "BG", "HR", "CY", "CZ", "DK", "EE", "FI", "FR", "DE", "GR", "HU", "IE",
            "IT", "LV", "LT", "LU", "MT", "NL", "PL", "PT", "RO", "SK", "SI", "ES", "SE",
        ];
        let mut sorted: Vec<&str> = eu27.to_vec();
        sorted.sort_unstable();
        let leaves: Vec<[u8; 32]> = sorted
            .iter()
            .map(|c| {
                let mut b = [0u8; 32];
                b[..c.len()].copy_from_slice(c.as_bytes());
                b
            })
            .collect();
        let nl_idx = sorted.iter().position(|c| *c == "NL").unwrap();
        let proof = build_merkle_path(8, &leaves, nl_idx).unwrap();
        assert_eq!(
            hex::encode(proof.root),
            "c2086000af9e7ba57d1921b52bded3644aa0ce9f58ec65ee2c4c0353d8a48f19"
        );
        assert_eq!(proof.path.len(), 8);
    }

    #[test]
    fn transient_hash_combines_leaf_hashes() {
        let a = leaf_hash_bytes32(&[1u8; 32]);
        let b = leaf_hash_bytes32(&[2u8; 32]);
        let root = transient_hash(&[a, b]).unwrap();
        let proof = build_merkle_path(1, &[[1u8; 32], [2u8; 32]], 0).unwrap();
        assert_eq!(proof.root, root);
    }

    #[test]
    fn pad32_field_bytes32_and_persistent_hash_match_compact_encoding() {
        let tag = pad32("owlid");
        assert_eq!(&tag[..5], b"owlid");
        assert!(tag[5..].iter().all(|&b| b == 0));

        let fld = field_bytes32(0x0102_0304_0506_0708);
        assert_eq!(&fld[..8], &[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
        assert!(fld[8..].iter().all(|&b| b == 0));

        let digest = persistent_hash(&[&tag, &fld]);
        let mut expected = Sha256::new();
        expected.update(tag);
        expected.update(fld);
        assert_eq!(digest, <[u8; 32]>::from(expected.finalize()));
    }
}
