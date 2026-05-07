//! wasm bindings for [`moonproof_runtime::types`] — typed wrapper
//! records. JS sees them as plain objects via serde-wasm-bindgen.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct PrivateStateId {
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct BlockHash {
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct TransactionId {
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct TransactionHash {
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct CircuitId {
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct CoinPublicKey {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct EncPublicKey {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct Zkir {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct ProverKey {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct VerifierKey {
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub struct ZkConfig {
    pub circuit_id: CircuitId,
    pub prover_key: ProverKey,
    pub verifier_key: VerifierKey,
    pub zkir: Zkir,
}
