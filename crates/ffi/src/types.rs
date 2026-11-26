//! Contract runtime — value types, status enums, and inspection
//! helpers.
//!
//! This module mirrors the runtime crate's
//! [`moonproof_contracts::types`] surface as `UniFFI` Records and Enums.
//! Hosts use these to inspect chain-observed transactions
//! ([`FinalizedTxData`]), describe contract-state subscription
//! starts ([`ContractStateStreamStart`]), and pass ZK artifacts
//! ([`ZkConfig`], [`Zkir`], [`ProverKey`], [`VerifierKey`]) into the
//! deploy / call pipelines.
//!
//! The deeper runtime API surface — the 17 provider traits
//! ([`ZkConfigProviderDelegate`](moonproof_runtime::ZkConfigProvider),
//! [`ProofProviderDelegate`](moonproof_runtime::ProofProvider),
//! [`PrivateStateProviderDelegate`](moonproof_runtime::PrivateStateProvider),
//! `WalletProviderDelegate`, `MidnightProviderDelegate`, `LoggerProviderDelegate` etc.) — and
//! the contract-execution entry points (`deploy_contract`,
//! `find_deployed_contract`, `submit_call_tx`, `submit_deploy_tx`,
//! the unproven-tx builders, `ContractExecutable`) all require
//! callback-interface threading + opaque-bytes wrapping for
//! storage-bound midnight types (`ContractState<InMemoryDB>`,
//! `Transaction<S, P, B, Db>`, `AlignedValue`, etc). Those land in a
//! follow-up: the value-type surface in this module is sufficient
//! for hosts to inspect chain state, build ZK config bundles, and
//! describe stream starts independently of the
//! callback-provider plumbing.

use std::collections::HashMap;

use moonproof_contracts::{
    ContractStateQueryAt as RustContractStateQueryAt,
    ContractStateStreamStart as RustContractStateStreamStart, Fees as RustFees,
    FinalizedTxData as RustFinalizedTxData, SegmentStatus as RustSegmentStatus,
    TxStatus as RustTxStatus, UnshieldedBalance as RustUnshieldedBalance,
    UnshieldedUtxo as RustUnshieldedUtxo, UnshieldedUtxos as RustUnshieldedUtxos,
};
use moonproof_runtime::{
    BlockHash as RustBlockHash, CircuitId as RustCircuitId, PrivateStateId as RustPrivateStateId,
    ProverKey as RustProverKey, TransactionHash as RustTransactionHash,
    TransactionId as RustTransactionId, VerifierKey as RustVerifierKey, ZkConfig as RustZkConfig,
    Zkir as RustZkir,
};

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
        Self(v.value)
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
        Self(v.value)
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
        Self(v.value)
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
        Self(v.value)
    }
}

#[derive(Clone, uniffi::Record)]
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
        Self(v.value)
    }
}

// =============================================================================
// ZK artifacts.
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
        Self(v.bytes)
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
        Self(v.bytes)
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
        Self(v.bytes)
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
        Self {
            circuit_id: v.circuit_id.into(),
            prover_key: v.prover_key.into(),
            verifier_key: v.verifier_key.into(),
            zkir: v.zkir.into(),
        }
    }
}

// =============================================================================
// Status enums.
// =============================================================================

#[derive(Clone, Copy, uniffi::Enum)]
pub enum TxStatus {
    /// The transaction was invalid — neither phase applied; the
    /// transaction is not included in the chain.
    FailEntirely,
    /// The transaction's guaranteed phase succeeded; the fallible
    /// phase failed. Guaranteed effects kept, fallible effects
    /// discarded.
    FailFallible,
    /// Both phases succeeded; all effects are applied.
    SucceedEntirely,
}

impl From<RustTxStatus> for TxStatus {
    fn from(v: RustTxStatus) -> Self {
        match v {
            RustTxStatus::FailEntirely => Self::FailEntirely,
            RustTxStatus::FailFallible => Self::FailFallible,
            RustTxStatus::SucceedEntirely => Self::SucceedEntirely,
        }
    }
}

#[derive(Clone, Copy, uniffi::Enum)]
pub enum SegmentStatus {
    Success,
    Fail,
}

impl From<RustSegmentStatus> for SegmentStatus {
    fn from(v: RustSegmentStatus) -> Self {
        match v {
            RustSegmentStatus::Success => Self::Success,
            RustSegmentStatus::Fail => Self::Fail,
        }
    }
}

// =============================================================================
// Fees / unshielded balances / utxos.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct Fees {
    /// String-encoded `u128`.
    pub paid_fees: String,
    /// String-encoded `u128`.
    pub estimated_fees: String,
}

impl From<RustFees> for Fees {
    fn from(v: RustFees) -> Self {
        Self {
            paid_fees: v.paid_fees,
            estimated_fees: v.estimated_fees,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedBalance {
    /// Decimal-string `u128`.
    pub balance: String,
    /// 32-byte token-type hash, hex-encoded (lowercase).
    pub token_type_hex: String,
}

impl From<RustUnshieldedBalance> for UnshieldedBalance {
    fn from(v: RustUnshieldedBalance) -> Self {
        Self {
            balance: v.balance.to_string(),
            token_type_hex: hex::encode(v.token_type),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct RuntimeUnshieldedUtxo {
    /// 32-byte contract address (raw bytes).
    pub owner: Vec<u8>,
    /// 32-byte intent hash.
    pub intent_hash: Vec<u8>,
    /// 32-byte token-type hash.
    pub token_type: Vec<u8>,
    /// Decimal-string `u128`.
    pub value: String,
}

impl From<RustUnshieldedUtxo> for RuntimeUnshieldedUtxo {
    fn from(v: RustUnshieldedUtxo) -> Self {
        Self {
            owner: v.owner.0 .0.to_vec(),
            intent_hash: v.intent_hash.to_vec(),
            token_type: v.token_type.to_vec(),
            value: v.value.to_string(),
        }
    }
}

#[derive(Clone, uniffi::Record, Default)]
pub struct UnshieldedUtxos {
    pub created: Vec<RuntimeUnshieldedUtxo>,
    pub spent: Vec<RuntimeUnshieldedUtxo>,
}

impl From<RustUnshieldedUtxos> for UnshieldedUtxos {
    fn from(v: RustUnshieldedUtxos) -> Self {
        Self {
            created: v.created.into_iter().map(Into::into).collect(),
            spent: v.spent.into_iter().map(Into::into).collect(),
        }
    }
}

// =============================================================================
// Finalized transaction data.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct FinalizedTxData {
    pub tx_id: TransactionId,
    pub identifiers: Vec<TransactionId>,
    pub tx_hash: TransactionHash,
    pub block_hash: BlockHash,
    pub block_height: u64,
    pub block_timestamp_ms: i64,
    pub block_author: Option<String>,
    pub indexer_id: i64,
    pub protocol_version: u64,
    pub status: TxStatus,
    /// Per-segment status keyed by segment id (u16 → "Success"|"Fail")
    /// — `UniFFI` does not support `BTreeMap<u16, ...>` directly, so we
    /// surface this as a `HashMap<String, SegmentStatus>` keyed by the
    /// segment id's decimal-string form. Hosts parse with their
    /// language's standard integer parser.
    pub segment_status_map: Option<HashMap<String, SegmentStatus>>,
    pub fees: Fees,
    pub unshielded: UnshieldedUtxos,
    pub tx_bytes: Vec<u8>,
}

impl From<RustFinalizedTxData> for FinalizedTxData {
    fn from(v: RustFinalizedTxData) -> Self {
        Self {
            tx_id: v.tx_id.into(),
            identifiers: v.identifiers.into_iter().map(Into::into).collect(),
            tx_hash: v.tx_hash.into(),
            block_hash: v.block_hash.into(),
            block_height: v.block_height,
            block_timestamp_ms: v.block_timestamp_ms,
            block_author: v.block_author,
            indexer_id: v.indexer_id,
            protocol_version: v.protocol_version.0,
            status: v.status.into(),
            segment_status_map: v.segment_status_map.map(|m| {
                m.into_iter()
                    .map(|(k, v)| (k.to_string(), v.into()))
                    .collect()
            }),
            fees: v.fees.into(),
            unshielded: v.unshielded.into(),
            tx_bytes: v.tx_bytes,
        }
    }
}

// =============================================================================
// Contract-state stream / query starts.
// =============================================================================

#[derive(Clone, uniffi::Enum)]
pub enum ContractStateStreamStart {
    /// Stream every state the indexer has.
    All,
    /// Stream starting from the latest state.
    Latest,
    /// Stream starting at the given transaction id.
    TxId {
        tx_id: TransactionId,
        inclusive: bool,
    },
    /// Stream starting at the given block height.
    BlockHeight { height: u64, inclusive: bool },
    /// Stream starting at the given block hash.
    BlockHashAt { hash: BlockHash, inclusive: bool },
}

impl From<ContractStateStreamStart> for RustContractStateStreamStart {
    fn from(v: ContractStateStreamStart) -> Self {
        match v {
            ContractStateStreamStart::All => Self::All,
            ContractStateStreamStart::Latest => Self::Latest,
            ContractStateStreamStart::TxId { tx_id, inclusive } => Self::TxId {
                tx_id: tx_id.into(),
                inclusive,
            },
            ContractStateStreamStart::BlockHeight { height, inclusive } => {
                Self::BlockHeight { height, inclusive }
            }
            ContractStateStreamStart::BlockHashAt { hash, inclusive } => Self::BlockHash {
                hash: hash.into(),
                inclusive,
            },
        }
    }
}

#[derive(Clone, uniffi::Enum)]
pub enum ContractStateQueryAt {
    BlockHeight { height: u64 },
    BlockHashAt { hash: BlockHash },
}

impl From<ContractStateQueryAt> for RustContractStateQueryAt {
    fn from(v: ContractStateQueryAt) -> Self {
        match v {
            ContractStateQueryAt::BlockHeight { height } => Self::BlockHeight(height),
            ContractStateQueryAt::BlockHashAt { hash } => Self::BlockHash(hash.into()),
        }
    }
}

// =============================================================================
// Helpers.
// =============================================================================

/// Convenience: true iff the status is `SucceedEntirely`.
#[uniffi::export]
#[must_use]
pub fn tx_status_is_success(status: TxStatus) -> bool {
    matches!(status, TxStatus::SucceedEntirely)
}

// =============================================================================
// LoggerProviderDelegate — host-implemented callback interface.
// =============================================================================

/// Log level emitted by [`LoggerProviderDelegate`].
#[derive(Clone, Copy, uniffi::Enum)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl From<moonproof_contracts::providers::logger::LogLevel> for LogLevel {
    fn from(v: moonproof_contracts::providers::logger::LogLevel) -> Self {
        use moonproof_contracts::providers::logger::LogLevel as R;
        match v {
            R::Trace => Self::Trace,
            R::Debug => Self::Debug,
            R::Info => Self::Info,
            R::Warn => Self::Warn,
            R::Error => Self::Error,
        }
    }
}

impl From<LogLevel> for moonproof_contracts::providers::logger::LogLevel {
    fn from(v: LogLevel) -> Self {
        use moonproof_contracts::providers::logger::LogLevel as R;
        match v {
            LogLevel::Trace => R::Trace,
            LogLevel::Debug => R::Debug,
            LogLevel::Info => R::Info,
            LogLevel::Warn => R::Warn,
            LogLevel::Error => R::Error,
        }
    }
}

/// Optional logger attached to the contract runtime's provider
/// bundle. Hosts implement this trait in their host language;
/// moonproof's runtime calls it from the deploy / call / submit
/// flows.
#[uniffi::export(with_foreign)]
pub trait LoggerProviderDelegate: Send + Sync {
    fn log(&self, level: LogLevel, message: String);
}

/// Adapter that lifts an FFI [`LoggerProviderDelegate`] callback into the
/// runtime's `Send + Sync + Debug` Rust trait shape. Used internally
/// by the [`crate::runtime_providers::ContractProviders`] bundle to
/// thread a host-supplied logger through the runtime's pipeline.
pub struct LoggerProviderAdapter {
    inner: std::sync::Arc<dyn LoggerProviderDelegate>,
}

impl std::fmt::Debug for LoggerProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggerProviderAdapter")
            .finish_non_exhaustive()
    }
}

impl moonproof_contracts::providers::logger::LoggerProvider for LoggerProviderAdapter {
    fn log(&self, level: moonproof_contracts::providers::logger::LogLevel, message: &str) {
        self.inner.log(level.into(), message.to_owned());
    }
}

impl LoggerProviderAdapter {
    pub fn new(inner: std::sync::Arc<dyn LoggerProviderDelegate>) -> Self {
        Self { inner }
    }
}
