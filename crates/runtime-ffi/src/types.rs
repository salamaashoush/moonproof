//! Runtime-side typed records — UniFFI Record analogs of the
//! wasm-friendly subset of [`moonproof_runtime::types`].
//!
//! Lifecycle types (`TxStatus`, `SegmentStatus`, `FinalizedTxData`,
//! ...) live in the SDK-side cdylib (`crates/ffi-uniffi`). These
//! records cover the runtime-only surface — id newtypes plus the ZK
//! artefact bundle.

use moonproof_runtime::types::{
    BlockHash as RustBlockHash, CircuitId as RustCircuitId,
    CoinPublicKey as RustCoinPublicKey, EncPublicKey as RustEncPublicKey,
    PrivateStateId as RustPrivateStateId, ProverKey as RustProverKey,
    TransactionHash as RustTransactionHash, TransactionId as RustTransactionId,
    VerifierKey as RustVerifierKey, ZkConfig as RustZkConfig, Zkir as RustZkir,
};

use crate::error::RuntimeFfiError;

// =============================================================================
// String newtypes.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct PrivateStateId {
    pub value: String,
}

impl From<RustPrivateStateId> for PrivateStateId {
    fn from(v: RustPrivateStateId) -> Self {
        Self { value: v.0 }
    }
}

impl From<PrivateStateId> for RustPrivateStateId {
    fn from(v: PrivateStateId) -> Self {
        RustPrivateStateId(v.value)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct BlockHash {
    pub value: String,
}

impl From<RustBlockHash> for BlockHash {
    fn from(v: RustBlockHash) -> Self {
        Self { value: v.0 }
    }
}

impl From<BlockHash> for RustBlockHash {
    fn from(v: BlockHash) -> Self {
        RustBlockHash(v.value)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct TransactionId {
    pub value: String,
}

impl From<RustTransactionId> for TransactionId {
    fn from(v: RustTransactionId) -> Self {
        Self { value: v.0 }
    }
}

impl From<TransactionId> for RustTransactionId {
    fn from(v: TransactionId) -> Self {
        RustTransactionId(v.value)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct TransactionHash {
    pub value: String,
}

impl From<RustTransactionHash> for TransactionHash {
    fn from(v: RustTransactionHash) -> Self {
        Self { value: v.0 }
    }
}

impl From<TransactionHash> for RustTransactionHash {
    fn from(v: TransactionHash) -> Self {
        RustTransactionHash(v.value)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct CircuitId {
    pub value: String,
}

impl From<RustCircuitId> for CircuitId {
    fn from(v: RustCircuitId) -> Self {
        Self {
            value: v.as_str().to_owned(),
        }
    }
}

impl From<CircuitId> for RustCircuitId {
    fn from(v: CircuitId) -> Self {
        RustCircuitId::new(v.value)
    }
}

// =============================================================================
// Public-key wrappers — 32 raw bytes.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct CoinPublicKey {
    pub bytes: Vec<u8>,
}

impl From<RustCoinPublicKey> for CoinPublicKey {
    fn from(v: RustCoinPublicKey) -> Self {
        Self {
            bytes: v.0.to_vec(),
        }
    }
}

impl TryFrom<CoinPublicKey> for RustCoinPublicKey {
    type Error = RuntimeFfiError;
    fn try_from(v: CoinPublicKey) -> Result<Self, Self::Error> {
        if v.bytes.len() != 32 {
            return Err(RuntimeFfiError::runtime(format!(
                "CoinPublicKey: expected 32 bytes, got {}",
                v.bytes.len()
            )));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&v.bytes);
        Ok(RustCoinPublicKey(arr))
    }
}

#[derive(Clone, uniffi::Record)]
pub struct EncPublicKey {
    pub bytes: Vec<u8>,
}

impl From<RustEncPublicKey> for EncPublicKey {
    fn from(v: RustEncPublicKey) -> Self {
        Self {
            bytes: v.0.to_vec(),
        }
    }
}

impl TryFrom<EncPublicKey> for RustEncPublicKey {
    type Error = RuntimeFfiError;
    fn try_from(v: EncPublicKey) -> Result<Self, Self::Error> {
        if v.bytes.len() != 32 {
            return Err(RuntimeFfiError::runtime(format!(
                "EncPublicKey: expected 32 bytes, got {}",
                v.bytes.len()
            )));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&v.bytes);
        Ok(RustEncPublicKey(arr))
    }
}

// =============================================================================
// ZK artefacts.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct Zkir {
    pub bytes: Vec<u8>,
}

impl From<RustZkir> for Zkir {
    fn from(v: RustZkir) -> Self {
        Self { bytes: v.0 }
    }
}

impl From<Zkir> for RustZkir {
    fn from(v: Zkir) -> Self {
        RustZkir(v.bytes)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ProverKey {
    pub bytes: Vec<u8>,
}

impl From<RustProverKey> for ProverKey {
    fn from(v: RustProverKey) -> Self {
        Self { bytes: v.0 }
    }
}

impl From<ProverKey> for RustProverKey {
    fn from(v: ProverKey) -> Self {
        RustProverKey(v.bytes)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct VerifierKey {
    pub bytes: Vec<u8>,
}

impl From<RustVerifierKey> for VerifierKey {
    fn from(v: RustVerifierKey) -> Self {
        Self { bytes: v.0 }
    }
}

impl From<VerifierKey> for RustVerifierKey {
    fn from(v: VerifierKey) -> Self {
        RustVerifierKey(v.bytes)
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ZkConfig {
    pub circuit_id: CircuitId,
    pub prover_key: ProverKey,
    pub verifier_key: VerifierKey,
    pub zkir: Zkir,
}

impl From<RustZkConfig> for ZkConfig {
    fn from(v: RustZkConfig) -> Self {
        Self {
            circuit_id: v.circuit_id.into(),
            prover_key: v.prover_key.into(),
            verifier_key: v.verifier_key.into(),
            zkir: v.zkir.into(),
        }
    }
}

impl From<ZkConfig> for RustZkConfig {
    fn from(v: ZkConfig) -> Self {
        RustZkConfig {
            circuit_id: v.circuit_id.into(),
            prover_key: v.prover_key.into(),
            verifier_key: v.verifier_key.into(),
            zkir: v.zkir.into(),
        }
    }
}
