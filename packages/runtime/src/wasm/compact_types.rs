//! wasm bindings for [`moonproof_runtime::compact_types`] — typed
//! wrappers + named shapes returned by codegen-emitted bindings.
//!
//! Types cross via `serde-wasm-bindgen` (Object → plain JS object,
//! large numbers → BigInt, byte arrays → Uint8Array via
//! `serde_bytes`). Generic parameters are erased through
//! `RuntimeValue` so a single record covers every monomorphization.
//!
//! Merkle tree views ride through `MerkleTreeSnapshot` /
//! `HistoricMerkleTreeSnapshot` (defined in `super::contract_state`)
//! which mirror the runtime crate's snapshot types.

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Serialize, Deserialize)]
pub struct JubjubPoint {
    #[serde(with = "serde_bytes")]
    pub x: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub y: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct Secp256k1Point {
    #[serde(with = "serde_bytes")]
    pub x: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub y: Vec<u8>,
    pub identity: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Secp256r1Point {
    #[serde(with = "serde_bytes")]
    pub x: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub y: Vec<u8>,
    pub identity: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Curve25519Point {
    #[serde(with = "serde_bytes")]
    pub x: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub y: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct MerkleTreeDigest {
    #[serde(with = "serde_bytes")]
    pub field: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct MerkleTreePathEntry {
    pub sibling: MerkleTreeDigest,
    pub goes_left: bool,
}

#[derive(Serialize, Deserialize)]
pub struct CompactZswapCoinPublicKey {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct CompactContractAddress {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct CompactShieldedCoinInfo {
    #[serde(with = "serde_bytes")]
    pub nonce: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub color: Vec<u8>,
    pub value: u128,
}

#[derive(Serialize, Deserialize)]
pub struct CompactRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

#[derive(Serialize, Deserialize)]
pub struct CompactShieldedCoinRecipient {
    pub is_left: bool,
    pub left: CompactZswapCoinPublicKey,
    pub right: CompactContractAddress,
}

/// Free fn so the type is reachable from JS even though wasm-bindgen
/// records (#[derive(Serialize)]-only) don't auto-export. JS callers
/// decode by passing through `serde_wasm_bindgen::from_value`.
#[wasm_bindgen(js_name = "compactTypesPing")]
pub fn compact_types_ping() -> JsValue {
    JsValue::from_str("ok")
}
