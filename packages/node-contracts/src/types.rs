//! Runtime value types.
//!
//! Mirrors the records + enums in
//! `crates/ffi-uniffi/src/runtime.rs`. Most of the runtime's typed
//! values are simple newtype wrappers around primitives — they
//! surface here as `#[napi(object)]` records.

use moonproof_contracts::types::{
    BlockHash as RustBlockHash, CircuitId as RustCircuitId, PrivateStateId as RustPrivateStateId,
    ProverKey as RustProverKey, SegmentStatus as RustSegmentStatus,
    TransactionHash as RustTransactionHash, TransactionId as RustTransactionId,
    TxStatus as RustTxStatus, VerifierKey as RustVerifierKey, ZkConfig as RustZkConfig,
    Zkir as RustZkir,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// Newtype wrappers
// ============================================================================

#[napi(object)]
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

#[napi(object)]
pub struct BlockHash {
    pub value: String,
}

impl From<RustBlockHash> for BlockHash {
    fn from(v: RustBlockHash) -> Self {
        Self { value: v.0 }
    }
}

#[napi(object)]
pub struct TransactionId {
    pub value: String,
}

impl From<RustTransactionId> for TransactionId {
    fn from(v: RustTransactionId) -> Self {
        Self { value: v.0 }
    }
}

#[napi(object)]
pub struct TransactionHash {
    pub value: String,
}

impl From<RustTransactionHash> for TransactionHash {
    fn from(v: RustTransactionHash) -> Self {
        Self { value: v.0 }
    }
}

#[napi(object)]
pub struct CircuitId {
    pub value: String,
}

impl From<RustCircuitId> for CircuitId {
    fn from(v: RustCircuitId) -> Self {
        Self { value: v.0 }
    }
}

impl From<CircuitId> for RustCircuitId {
    fn from(v: CircuitId) -> Self {
        RustCircuitId::new(v.value)
    }
}

// ============================================================================
// Key material — opaque byte buffers
// ============================================================================

#[napi(object)]
pub struct Zkir {
    pub bytes: Buffer,
}

impl From<RustZkir> for Zkir {
    fn from(v: RustZkir) -> Self {
        Self {
            bytes: Buffer::from(v.0),
        }
    }
}

impl From<Zkir> for RustZkir {
    fn from(v: Zkir) -> Self {
        RustZkir(v.bytes.to_vec())
    }
}

#[napi(object)]
pub struct ProverKey {
    pub bytes: Buffer,
}

impl From<RustProverKey> for ProverKey {
    fn from(v: RustProverKey) -> Self {
        Self {
            bytes: Buffer::from(v.0),
        }
    }
}

impl From<ProverKey> for RustProverKey {
    fn from(v: ProverKey) -> Self {
        RustProverKey(v.bytes.to_vec())
    }
}

#[napi(object)]
pub struct VerifierKey {
    pub bytes: Buffer,
}

impl From<RustVerifierKey> for VerifierKey {
    fn from(v: RustVerifierKey) -> Self {
        Self {
            bytes: Buffer::from(v.0),
        }
    }
}

impl From<VerifierKey> for RustVerifierKey {
    fn from(v: VerifierKey) -> Self {
        RustVerifierKey(v.bytes.to_vec())
    }
}

#[napi(object)]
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

// ============================================================================
// Status enums
// ============================================================================

#[napi]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxStatus {
    /// Transaction was invalid — no phase applied.
    FailEntirely,
    /// Guaranteed phase succeeded; fallible phase failed.
    FailFallible,
    /// Both phases succeeded.
    SucceedEntirely,
}

impl From<RustTxStatus> for TxStatus {
    fn from(v: RustTxStatus) -> Self {
        match v {
            RustTxStatus::FailEntirely => TxStatus::FailEntirely,
            RustTxStatus::FailFallible => TxStatus::FailFallible,
            RustTxStatus::SucceedEntirely => TxStatus::SucceedEntirely,
        }
    }
}

#[napi]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentStatus {
    Success,
    Fail,
}

impl From<RustSegmentStatus> for SegmentStatus {
    fn from(v: RustSegmentStatus) -> Self {
        match v {
            RustSegmentStatus::Success => SegmentStatus::Success,
            RustSegmentStatus::Fail => SegmentStatus::Fail,
        }
    }
}

/// Helper: did the transaction succeed entirely?
#[napi]
#[must_use]
pub fn tx_status_is_success(status: TxStatus) -> bool {
    matches!(status, TxStatus::SucceedEntirely)
}
