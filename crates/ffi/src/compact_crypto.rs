//! Compact off-chain cryptography, Merkle inclusion proof construction, and
//! proven-transaction inspection over `UniFFI`.
//!
//! Backed by the canonical implementations in `moonproof_dapp::{crypto, tx}` so
//! every host language (Swift, Python, Kotlin, Go, C#, Ruby) shares exact
//! Compact semantics without re-implementing BLS12-381 Poseidon or ledger
//! transaction decoding.

use moonproof_dapp::{crypto as dapp_crypto, tx as dapp_tx};

use crate::compact_types::{MerkleTreeDigest, MerkleTreePathEntry};
use crate::error::RuntimeError;
use crate::runtime_value::RuntimeValue;

/// Off-chain Compact `MerkleTreePath<DEPTH, Bytes<32>>` proof plus its
/// reconstructed root and ready-to-return `RuntimeValue` witness payload.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CompactMerklePathProof {
    pub leaf: Vec<u8>,
    pub path: Vec<MerkleTreePathEntry>,
    pub root: Vec<u8>,
    pub runtime_value: RuntimeValue,
}

/// High-level summary of one contract action inside a `ProvenTx` intent.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TxActionSummary {
    Call {
        address_hex: String,
        entry_point: Option<String>,
    },
    Deploy,
    Maintain,
}

/// Structural summary of one intent inside a `ProvenTx`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TxIntentSummary {
    pub has_unshielded_offer: bool,
    pub has_dust_actions: bool,
    pub actions: Vec<TxActionSummary>,
}

/// Structural inspection view of a decoded `ProvenTx`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TxInspection {
    pub is_claim_rewards: bool,
    pub has_shielded_offers: bool,
    pub intents: Vec<TxIntentSummary>,
}

fn as_bytes32(label: &str, raw: &[u8]) -> Result<[u8; 32], RuntimeError> {
    raw.try_into()
        .map_err(|_| RuntimeError::runtime(format!("{label} must be 32 bytes, got {}", raw.len())))
}

/// Right-pad a UTF-8 string with zero bytes to 32 bytes, matching Compact's `pad(32, s)`.
#[uniffi::export]
#[expect(
    clippy::needless_pass_by_value,
    reason = "UniFFI passes exported arguments by value"
)]
pub fn compact_pad32(label: String) -> Vec<u8> {
    dapp_crypto::pad32(&label).to_vec()
}

/// Encode a 64-bit unsigned integer as a 32-byte little-endian Compact `Field`
/// (`v as Field as Bytes<32>`).
#[uniffi::export]
pub fn compact_field_bytes32(value: u64) -> Vec<u8> {
    dapp_crypto::field_bytes32(value).to_vec()
}

/// Compute SHA-256 over concatenated byte chunks, matching Compact's
/// `persistentHash<Vector<N, Bytes<32>>>`.
#[uniffi::export]
#[expect(
    clippy::needless_pass_by_value,
    reason = "UniFFI passes exported arguments by value"
)]
pub fn compact_persistent_hash(chunks: Vec<Vec<u8>>) -> Vec<u8> {
    let slices: Vec<&[u8]> = chunks.iter().map(Vec::as_slice).collect();
    dapp_crypto::persistent_hash(&slices).to_vec()
}

/// Convert a 32-byte persistent digest into a 32-byte little-endian BLS12-381
/// field element matching Compact's `degradeToTransient(Bytes<32>)`.
#[uniffi::export]
pub fn compact_degrade_to_transient(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    bytes32: Vec<u8>,
) -> Result<Vec<u8>, RuntimeError> {
    let arr = as_bytes32("bytes32", &bytes32)?;
    Ok(dapp_crypto::degrade_to_transient(&arr).to_vec())
}

/// Hash a list of 32-byte little-endian BLS12-381 field elements with Compact's
/// Poseidon `transientHash`.
#[uniffi::export]
pub fn compact_transient_hash(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    fields: Vec<Vec<u8>>,
) -> Result<Vec<u8>, RuntimeError> {
    let parsed: Vec<[u8; 32]> = fields
        .iter()
        .enumerate()
        .map(|(i, f)| as_bytes32(&format!("fields[{i}]"), f))
        .collect::<Result<_, _>>()?;
    dapp_crypto::transient_hash(&parsed)
        .map(|r| r.to_vec())
        .map_err(|e| RuntimeError::runtime(e.to_string()))
}

/// Compute Compact's `merkleTreePathRoot<DEPTH, Bytes<32>>` leaf hash
/// (`degradeToTransient(SHA-256("mdn:lh" || leaf))`).
#[uniffi::export]
pub fn compact_leaf_hash_bytes32(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    leaf: Vec<u8>,
) -> Result<Vec<u8>, RuntimeError> {
    let arr = as_bytes32("leaf", &leaf)?;
    Ok(dapp_crypto::leaf_hash_bytes32(&arr).to_vec())
}

/// Build an off-chain Merkle inclusion proof matching Compact's
/// `merkleTreePathRoot<depth, Bytes<32>>` builtin (depth in `1..=16`).
#[uniffi::export]
pub fn compact_merkle_tree_path_bytes32(
    depth: u8,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    leaves: Vec<Vec<u8>>,
    leaf_index: u32,
) -> Result<CompactMerklePathProof, RuntimeError> {
    let parsed: Vec<[u8; 32]> = leaves
        .iter()
        .enumerate()
        .map(|(i, l)| as_bytes32(&format!("leaves[{i}]"), l))
        .collect::<Result<_, _>>()?;
    let proof = dapp_crypto::build_merkle_path(usize::from(depth), &parsed, leaf_index as usize)
        .map_err(|e| RuntimeError::runtime(e.to_string()))?;
    let runtime_value: RuntimeValue = proof.to_runtime_value().into();
    let path = proof
        .path
        .into_iter()
        .map(|e| MerkleTreePathEntry {
            sibling: MerkleTreeDigest {
                field: e.sibling.to_vec(),
            },
            goes_left: e.goes_left,
        })
        .collect();
    Ok(CompactMerklePathProof {
        leaf: proof.leaf.to_vec(),
        path,
        root: proof.root.to_vec(),
        runtime_value,
    })
}

/// Build an `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>`
/// constructor argument targeting a 32-byte user coin public key.
#[uniffi::export]
pub fn compact_owner_either_coin_pk(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    coin_public_key: Vec<u8>,
) -> Result<RuntimeValue, RuntimeError> {
    let arr = as_bytes32("coin_public_key", &coin_public_key)?;
    Ok(dapp_crypto::owner_either_coin_pk(arr).into())
}

/// Build an `OpenZeppelin` `Either<ZswapCoinPublicKey, ContractAddress>`
/// constructor argument targeting a 32-byte contract address.
#[uniffi::export]
pub fn compact_owner_either_contract(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    contract_address: Vec<u8>,
) -> Result<RuntimeValue, RuntimeError> {
    let arr = as_bytes32("contract_address", &contract_address)?;
    Ok(dapp_crypto::owner_either_contract(arr).into())
}

fn convert_inspection(view: dapp_tx::TxInspection) -> TxInspection {
    TxInspection {
        is_claim_rewards: view.is_claim_rewards,
        has_shielded_offers: view.has_shielded_offers,
        intents: view
            .intents
            .into_iter()
            .map(|intent| TxIntentSummary {
                has_unshielded_offer: intent.has_unshielded_offer,
                has_dust_actions: intent.has_dust_actions,
                actions: intent
                    .actions
                    .into_iter()
                    .map(|action| match action {
                        dapp_tx::TxActionSummary::Call {
                            address,
                            entry_point,
                        } => TxActionSummary::Call {
                            address_hex: hex::encode(address),
                            entry_point,
                        },
                        dapp_tx::TxActionSummary::Deploy => TxActionSummary::Deploy,
                        dapp_tx::TxActionSummary::Maintain => TxActionSummary::Maintain,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Decode and structurally inspect a tagged-serialized `ProvenTx` from raw bytes.
#[uniffi::export]
pub fn inspect_proven_tx_bytes(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    bytes: Vec<u8>,
) -> Result<TxInspection, RuntimeError> {
    let proven = dapp_tx::decode_proven_tx_bytes(&bytes)
        .map_err(|e| RuntimeError::runtime(e.to_string()))?;
    Ok(convert_inspection(dapp_tx::inspect_proven_tx(&proven)))
}

/// Decode and structurally inspect a tagged-serialized `ProvenTx` from hex.
#[uniffi::export]
pub fn inspect_proven_tx_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_str: String,
) -> Result<TxInspection, RuntimeError> {
    let proven = dapp_tx::decode_proven_tx_hex(&hex_str)
        .map_err(|e| RuntimeError::runtime(e.to_string()))?;
    Ok(convert_inspection(dapp_tx::inspect_proven_tx(&proven)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_merkle_tree_path_matches_eu27_vector() {
        let mut codes = [
            "AT", "BE", "BG", "HR", "CY", "CZ", "DK", "EE", "FI", "FR", "DE", "GR", "HU", "IE",
            "IT", "LV", "LT", "LU", "MT", "NL", "PL", "PT", "RO", "SK", "SI", "ES", "SE",
        ];
        codes.sort_unstable();
        let leaves: Vec<Vec<u8>> = codes
            .iter()
            .map(|c| {
                let mut b = vec![0u8; 32];
                b[..c.len()].copy_from_slice(c.as_bytes());
                b
            })
            .collect();
        let nl = u32::try_from(codes.iter().position(|c| *c == "NL").unwrap()).unwrap();
        let proof = compact_merkle_tree_path_bytes32(8, leaves, nl).unwrap();
        assert_eq!(
            hex::encode(proof.root),
            "c2086000af9e7ba57d1921b52bded3644aa0ce9f58ec65ee2c4c0353d8a48f19"
        );
        assert_eq!(proof.path.len(), 8);
    }

    #[test]
    fn ffi_compact_encoding_helpers_match_dapp() {
        assert_eq!(compact_pad32("abc".to_owned()), dapp_crypto::pad32("abc"));
        assert_eq!(compact_field_bytes32(42), dapp_crypto::field_bytes32(42));
        assert_eq!(
            compact_persistent_hash(vec![b"hi".to_vec(), b"there".to_vec()]),
            dapp_crypto::persistent_hash(&[b"hi", b"there"])
        );
    }
}
