//! Compact off-chain crypto, Merkle path construction, and proven transaction
//! inspection for Flutter / Dart apps.

use flutter_rust_bridge::frb;
use moonproof_dapp::{crypto as dapp_crypto, tx as dapp_tx};

/// One sibling step in a Compact `MerkleTreePath<DEPTH, Bytes<32>>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactMerkleEntryDto {
    pub sibling_field: Vec<u8>,
    pub goes_left: bool,
}

/// Complete off-chain Compact `MerkleTreePath<DEPTH, Bytes<32>>` proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactMerklePathDto {
    pub leaf: Vec<u8>,
    pub path: Vec<CompactMerkleEntryDto>,
    pub root: Vec<u8>,
    /// JSON encoding of the proof matching Moonproof's `RuntimeValue` witness format.
    pub witness_json: String,
}

/// Structural summary of one contract action in a `ProvenTx` intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TxActionDto {
    Call {
        address_hex: String,
        entry_point: Option<String>,
    },
    Deploy,
    Maintain,
}

/// Structural summary of one intent in a `ProvenTx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxIntentDto {
    pub has_unshielded_offer: bool,
    pub has_dust_actions: bool,
    pub actions: Vec<TxActionDto>,
}

/// Structural inspection view of a decoded `ProvenTx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxInspectionDto {
    pub is_claim_rewards: bool,
    pub has_shielded_offers: bool,
    pub intents: Vec<TxIntentDto>,
}

fn to_bytes32(label: &str, bytes: &[u8]) -> Result<[u8; 32], String> {
    bytes
        .try_into()
        .map_err(|_| format!("{label} must be 32 bytes, got {}", bytes.len()))
}

/// Right-pad a UTF-8 string with zero bytes to 32 bytes, matching Compact's `pad(32, s)`.
#[frb(sync)]
pub fn compact_pad32(label: String) -> Vec<u8> {
    dapp_crypto::pad32(&label).to_vec()
}

/// Encode a 64-bit unsigned integer as a 32-byte little-endian Compact `Field`
/// (`v as Field as Bytes<32>`).
#[frb(sync)]
pub fn compact_field_bytes32(value: u64) -> Vec<u8> {
    dapp_crypto::field_bytes32(value).to_vec()
}

/// Compute SHA-256 over concatenated byte chunks, matching Compact's
/// `persistentHash<Vector<N, Bytes<32>>>`.
#[frb(sync)]
pub fn compact_persistent_hash(chunks: Vec<Vec<u8>>) -> Vec<u8> {
    let slices: Vec<&[u8]> = chunks.iter().map(Vec::as_slice).collect();
    dapp_crypto::persistent_hash(&slices).to_vec()
}

/// Convert a 32-byte persistent digest into a 32-byte little-endian BLS12-381
/// field element matching Compact's `degradeToTransient(Bytes<32>)`.
#[frb(sync)]
pub fn compact_degrade_to_transient(bytes32: Vec<u8>) -> Result<Vec<u8>, String> {
    let arr = to_bytes32("bytes32", &bytes32)?;
    Ok(dapp_crypto::degrade_to_transient(&arr).to_vec())
}

/// Hash 32-byte little-endian BLS12-381 field elements with Compact's Poseidon
/// `transientHash`.
#[frb(sync)]
pub fn compact_transient_hash(fields: Vec<Vec<u8>>) -> Result<Vec<u8>, String> {
    let parsed: Vec<[u8; 32]> = fields
        .iter()
        .enumerate()
        .map(|(i, f)| to_bytes32(&format!("fields[{i}]"), f))
        .collect::<Result<_, _>>()?;
    dapp_crypto::transient_hash(&parsed)
        .map(|r| r.to_vec())
        .map_err(|e| e.to_string())
}

/// Compute Compact's `merkleTreePathRoot<DEPTH, Bytes<32>>` leaf hash.
#[frb(sync)]
pub fn compact_leaf_hash_bytes32(leaf: Vec<u8>) -> Result<Vec<u8>, String> {
    let arr = to_bytes32("leaf", &leaf)?;
    Ok(dapp_crypto::leaf_hash_bytes32(&arr).to_vec())
}

/// Build an off-chain Merkle inclusion proof matching Compact's
/// `merkleTreePathRoot<depth, Bytes<32>>` builtin.
#[frb(sync)]
pub fn compact_merkle_tree_path_bytes32(
    depth: u8,
    leaves: Vec<Vec<u8>>,
    leaf_index: u32,
) -> Result<CompactMerklePathDto, String> {
    let parsed: Vec<[u8; 32]> = leaves
        .iter()
        .enumerate()
        .map(|(i, l)| to_bytes32(&format!("leaves[{i}]"), l))
        .collect::<Result<_, _>>()?;
    let proof = dapp_crypto::build_merkle_path(usize::from(depth), &parsed, leaf_index as usize)
        .map_err(|e| e.to_string())?;
    let witness_json = serde_json::to_string(&serde_json::json!({
        "leaf": hex::encode(proof.leaf),
        "path": proof.path.iter().map(|e| serde_json::json!({
            "sibling": { "field": hex::encode(e.sibling) },
            "goes_left": e.goes_left,
        })).collect::<Vec<_>>(),
    }))
    .map_err(|e| e.to_string())?;
    let path = proof
        .path
        .into_iter()
        .map(|e| CompactMerkleEntryDto {
            sibling_field: e.sibling.to_vec(),
            goes_left: e.goes_left,
        })
        .collect();
    Ok(CompactMerklePathDto {
        leaf: proof.leaf.to_vec(),
        path,
        root: proof.root.to_vec(),
        witness_json,
    })
}

/// Decode and structurally inspect a hex-encoded `ProvenTx`.
#[frb(sync)]
pub fn inspect_proven_tx_hex(hex_str: String) -> Result<TxInspectionDto, String> {
    let proven = dapp_tx::decode_proven_tx_hex(&hex_str).map_err(|e| e.to_string())?;
    let view = dapp_tx::inspect_proven_tx(&proven);
    Ok(TxInspectionDto {
        is_claim_rewards: view.is_claim_rewards,
        has_shielded_offers: view.has_shielded_offers,
        intents: view
            .intents
            .into_iter()
            .map(|intent| TxIntentDto {
                has_unshielded_offer: intent.has_unshielded_offer,
                has_dust_actions: intent.has_dust_actions,
                actions: intent
                    .actions
                    .into_iter()
                    .map(|a| match a {
                        dapp_tx::TxActionSummary::Call {
                            address,
                            entry_point,
                        } => TxActionDto::Call {
                            address_hex: hex::encode(address),
                            entry_point,
                        },
                        dapp_tx::TxActionSummary::Deploy => TxActionDto::Deploy,
                        dapp_tx::TxActionSummary::Maintain => TxActionDto::Maintain,
                    })
                    .collect(),
            })
            .collect(),
    })
}
