//! Port of `@midnight-ntwrk/midnight-js-types/src/midnight-types.ts` +
//! related ambient types used by the contracts package
//! (`CallResult`, `ContractStateObservableConfig`, etc.).
//!
//! Pure data only — no async, no ledger-crate dependencies beyond the
//! concrete cryptographic types moonproof already uses everywhere.

use std::collections::BTreeMap;

use midnight_base_crypto::fab::AlignedValue;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;
use serde::{Deserialize, Serialize};

// Re-exported so generated codegen output can `use ::moonproof_runtime::types::ContractAddress`
// without pulling in `midnight_coin_structure` as a direct dep.
pub use midnight_coin_structure::contract::ContractAddress;

// =====================================================================
// Primitive / newtype wrappers
// =====================================================================

/// Opaque identifier for a stored private state blob. Port of TS
/// `PrivateStateId = string`. Kept as a `String` newtype so the type
/// system distinguishes it from arbitrary strings.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrivateStateId(pub String);

impl PrivateStateId {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PrivateStateId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<&str> for PrivateStateId {
    fn from(s: &str) -> Self {
        PrivateStateId(s.to_owned())
    }
}

impl From<String> for PrivateStateId {
    fn from(s: String) -> Self {
        PrivateStateId(s)
    }
}

/// A block hash — indexer-hex convention. Port of TS `BlockHash = string`.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BlockHash(pub String);

impl BlockHash {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Transaction identifier as the indexer reports it — hex string.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TransactionId(pub String);

impl TransactionId {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TransactionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Transaction hash as the indexer reports it — hex string.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TransactionHash(pub String);

impl TransactionHash {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A provable circuit identifier — the exported name from the Compact
/// source (e.g. `"increment"`, `"depositShielded"`). Matches
/// TS `AnyProvableCircuitId = string`.
#[derive(Debug, Default, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CircuitId(pub String);

impl CircuitId {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CircuitId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<&str> for CircuitId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for CircuitId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

/// The Zswap coin public key used as the sender/owner identity for the
/// current user. 32 bytes. Port of TS `CoinPublicKey`.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct CoinPublicKey(pub [u8; 32]);

impl CoinPublicKey {
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

/// The Zswap encryption public key used to seal coins addressed to the
/// current user. 32 bytes. Port of TS `EncPublicKey`.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct EncPublicKey(pub [u8; 32]);

impl EncPublicKey {
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

// =====================================================================
// ZK artifacts — ZKIR / ProverKey / VerifierKey as branded byte types
// =====================================================================

/// Raw ZKIR bytes produced by `compactc`'s `zkir/<circuit>.bzkir`
/// output. Mirrors TS branded `ZKIR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zkir(pub Vec<u8>);

impl Zkir {
    #[must_use]
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Raw prover-key bytes produced by `compactc`'s
/// `keys/<circuit>.prover` output. Mirrors TS branded `ProverKey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProverKey(pub Vec<u8>);

impl ProverKey {
    #[must_use]
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Raw verifier-key bytes produced by `compactc`'s
/// `keys/<circuit>.verifier` output. Mirrors TS branded `VerifierKey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifierKey(pub Vec<u8>);

impl VerifierKey {
    #[must_use]
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Bundle of all ZK artifacts for a single circuit. Port of TS
/// `ZKConfig<K>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZkConfig {
    pub circuit_id: CircuitId,
    pub prover_key: ProverKey,
    pub verifier_key: VerifierKey,
    pub zkir: Zkir,
}

// =====================================================================
// Transaction status
// =====================================================================

/// The status of a transaction as returned by the node after execution.
/// Port of TS `TxStatus`: `FailEntirely | FailFallible | SucceedEntirely`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TxStatus {
    /// The transaction was invalid — neither phase applied, the
    /// transaction is not included in the chain.
    FailEntirely,
    /// The transaction's guaranteed phase succeeded; the fallible phase
    /// failed. Guaranteed effects kept, fallible effects discarded.
    FailFallible,
    /// Both phases succeeded; all effects are applied.
    SucceedEntirely,
}

impl TxStatus {
    /// `true` iff the status is [`TxStatus::SucceedEntirely`]. TS callers
    /// check this explicitly in every `submit*` path.
    #[inline]
    #[must_use]
    pub fn is_success(&self) -> bool {
        matches!(self, TxStatus::SucceedEntirely)
    }
}

/// Per-segment application status inside a transaction. Port of TS
/// `SegmentStatus`: `SegmentSuccess | SegmentFail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SegmentStatus {
    Success,
    Fail,
}

// =====================================================================
// Fees / unshielded balances
// =====================================================================

/// Port of TS `Fees`. String-encoded `u128` so the type survives
/// round-tripping through JSON without overflow on large fees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fees {
    pub paid_fees: String,
    pub estimated_fees: String,
}

/// Port of TS `UnshieldedBalance`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnshieldedBalance {
    /// Balance in smallest token unit.
    pub balance: u128,
    /// Raw token type bytes (32 bytes, hex-encodable). For native NIGHT
    /// this is all zeros.
    pub token_type: [u8; 32],
}

/// Port of TS `UnshieldedBalances = UnshieldedBalance[]`.
pub type UnshieldedBalances = Vec<UnshieldedBalance>;

/// Port of TS `UnshieldedUtxo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnshieldedUtxo {
    pub owner: ContractAddress,
    /// 32-byte intent hash.
    pub intent_hash: [u8; 32],
    /// Raw token-type bytes (32 bytes).
    pub token_type: [u8; 32],
    pub value: u128,
}

/// Port of TS `UnshieldedUtxos = { created, spent }`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnshieldedUtxos {
    pub created: Vec<UnshieldedUtxo>,
    pub spent: Vec<UnshieldedUtxo>,
}

// =====================================================================
// Finalized transaction data
// =====================================================================

/// Port of TS `FinalizedTxData`. The full record of a transaction that
/// has been applied by the node and observed via the indexer. Returned
/// from `submitTx`, `watchForTxData`, etc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalizedTxData {
    /// Primary transaction identifier (first id the indexer assigned).
    pub tx_id: TransactionId,
    /// All transaction identifiers for the submission. A single
    /// `send_mn_transaction` call can assign multiple ids when the
    /// inner `Transaction::Standard` has multiple intent segments.
    pub identifiers: Vec<TransactionId>,
    /// Transaction hash.
    pub tx_hash: TransactionHash,
    /// Block hash + height + timestamp + author.
    pub block_hash: BlockHash,
    pub block_height: u64,
    pub block_timestamp_ms: i64,
    pub block_author: Option<String>,
    /// The indexer's internal row id.
    pub indexer_id: i64,
    /// On-chain protocol version when the tx applied. Wrapped via
    /// [`moonproof_wallet::ProtocolVersion`] for forward-compat
    /// branding (serializes as a bare number — no on-disk JSON
    /// shape change from the prior `u64`).
    pub protocol_version: moonproof_wallet::ProtocolVersion,
    /// Application-time status.
    pub status: TxStatus,
    /// Per-segment application status, if the indexer broke the tx
    /// down into segments.
    pub segment_status_map: Option<BTreeMap<u16, SegmentStatus>>,
    /// Paid + estimated fees.
    pub fees: Fees,
    /// Unshielded UTXO deltas for the transaction.
    pub unshielded: UnshieldedUtxos,
    /// Serialized bytes of the finalized transaction (tagged wire form).
    ///
    /// TS exposes the deserialized `Transaction` object directly; Rust
    /// callers typically re-deserialize via `tagged_deserialize` only
    /// when they need it, so we keep the wire bytes for fidelity and
    /// let callers pay the decoding cost on demand.
    pub tx_bytes: Vec<u8>,
}

// =====================================================================
// Contract-state observable configuration
// =====================================================================

/// Where a contract-state stream should begin. Port of TS
/// `ContractStateObservableConfig`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractStateStreamStart {
    /// Stream every state the indexer has.
    All,
    /// Stream starting from the latest state (and keep up with tail).
    Latest,
    /// Stream starting at the given transaction id.
    TxId {
        tx_id: TransactionId,
        /// If true, the state after the referenced tx is the first
        /// value emitted. If false, the first emit is the state after
        /// the NEXT state update. TS `inclusive` default is `true`.
        inclusive: bool,
    },
    /// Stream starting at the given block height.
    BlockHeight { height: u64, inclusive: bool },
    /// Stream starting at the given block hash.
    BlockHash { hash: BlockHash, inclusive: bool },
}

impl ContractStateStreamStart {
    /// Default to inclusive — matches TS `inclusive` default of
    /// `true`.
    #[must_use]
    pub fn tx_id(tx_id: TransactionId) -> Self {
        Self::TxId {
            tx_id,
            inclusive: true,
        }
    }
    #[must_use]
    pub fn block_height(height: u64) -> Self {
        Self::BlockHeight {
            height,
            inclusive: true,
        }
    }
    #[must_use]
    pub fn block_hash(hash: BlockHash) -> Self {
        Self::BlockHash {
            hash,
            inclusive: true,
        }
    }
}

/// Single-point config — what a one-shot
/// `PublicDataProvider::query_contract_state` call supports. Matches TS
/// `BlockHeightConfig | BlockHashConfig`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractStateQueryAt {
    BlockHeight(u64),
    BlockHash(BlockHash),
}

// =====================================================================
// Call result — output of executing a circuit off-chain
// =====================================================================

/// Port of TS `CallResultPublic`. Produced by running a circuit through
/// [`crate::ContractExecutable::execute_circuit`].
#[derive(Debug, Clone)]
pub struct CallResultPublic {
    /// The contract state resulting from circuit execution.
    pub next_contract_state: ContractState<InMemoryDB>,
    /// The public transcript (full, un-partitioned) — the ordered list
    /// of VM ops that the circuit emitted.
    pub public_transcript: PartitionedTranscriptWire,
    /// The same transcript partitioned into guaranteed + fallible
    /// sections (the shape the ledger's `ContractCallPrototype`
    /// consumes).
    pub partitioned_transcript: PartitionedTranscript,
}

/// Port of TS `CallResultPrivate<C, PCK>`. Holds the private side of
/// circuit execution — the witness-level values the caller must keep
/// secret, plus the JS-level return value.
///
/// The Rust port is generic over the contract's private-state type
/// `PS` and the concrete return type `R`. Callers that work with
/// witness-less contracts pass `PS = ()`.
#[derive(Debug, Clone)]
pub struct CallResultPrivate<PS, R> {
    /// Field-element representation of the circuit arguments.
    pub input: AlignedValue,
    /// Field-element representation of the circuit output.
    pub output: AlignedValue,
    /// Private-witness outputs emitted by the circuit, in evaluation
    /// order.
    pub private_transcript_outputs: Vec<AlignedValue>,
    /// The typed JS-level circuit return value.
    pub result: R,
    /// The private state after running the circuit.
    pub next_private_state: PS,
    /// The compact-runtime zswap local state after running the
    /// circuit — outputs / inputs / transient pairs the circuit
    /// produced. The call-tx pipeline translates this into a ledger-
    /// typed `Offer<ProofPreimage>` via
    /// [`crate::utils::zswap_utils::zswap_state_to_offer`].
    pub next_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState,
}

/// Port of TS `CallResult<C, PCK>`.
#[derive(Debug, Clone)]
pub struct CallResult<PS, R> {
    pub public: CallResultPublic,
    pub private: CallResultPrivate<PS, R>,
}

/// Guaranteed + fallible halves of a contract-call public transcript.
/// The Rust ledger crate represents this as a pair of `Option` tuples
/// from `partition_transcripts`. This is a thin convenience wrapper so
/// callers can talk about them without reaching for the tuple form.
pub type PartitionedTranscript = (
    Option<midnight_onchain_runtime::transcript::Transcript<InMemoryDB>>,
    Option<midnight_onchain_runtime::transcript::Transcript<InMemoryDB>>,
);

/// The raw (pre-partition) public-transcript ops the VM emitted.
/// Mirrors the `Vec<Op<AlignedValue>>` the TS `CallResultPublic`
/// exposes. Concretely: a list of ops in `ResultModeGather` mode — the
/// form that carries inline results alongside each read op.
pub type PartitionedTranscriptWire = Vec<
    midnight_onchain_runtime::ops::Op<
        midnight_onchain_runtime::result_mode::ResultModeGather,
        InMemoryDB,
    >,
>;

// =====================================================================
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_state_id_as_str_roundtrips() {
        let id = PrivateStateId::new("hello");
        assert_eq!(id.as_str(), "hello");
        assert_eq!(format!("{id}"), "hello");
    }

    #[test]
    fn circuit_id_from_str_and_display() {
        let id: CircuitId = "increment".into();
        assert_eq!(id.as_str(), "increment");
        assert_eq!(format!("{id}"), "increment");
    }

    #[test]
    fn tx_status_success_predicate() {
        assert!(TxStatus::SucceedEntirely.is_success());
        assert!(!TxStatus::FailEntirely.is_success());
        assert!(!TxStatus::FailFallible.is_success());
    }

    #[test]
    fn contract_state_stream_start_helpers_default_to_inclusive() {
        match ContractStateStreamStart::tx_id(TransactionId::new("0x1")) {
            ContractStateStreamStart::TxId { inclusive, .. } => assert!(inclusive),
            _ => panic!(),
        }
        match ContractStateStreamStart::block_height(42) {
            ContractStateStreamStart::BlockHeight { inclusive, .. } => assert!(inclusive),
            _ => panic!(),
        }
        match ContractStateStreamStart::block_hash(BlockHash::new("0xabc")) {
            ContractStateStreamStart::BlockHash { inclusive, .. } => assert!(inclusive),
            _ => panic!(),
        }
    }

    #[test]
    fn zk_artifact_byte_accessors() {
        let z = Zkir::new(vec![1u8, 2, 3]);
        assert_eq!(z.as_bytes(), &[1, 2, 3]);
        let pk = ProverKey::new(vec![9u8, 9, 9]);
        assert_eq!(pk.as_bytes(), &[9, 9, 9]);
        let vk = VerifierKey::new(vec![0xff, 0xee]);
        assert_eq!(vk.as_bytes(), &[0xff, 0xee]);
    }

    #[test]
    fn coin_pubkey_hex_is_lowercase_64_chars() {
        let pk = CoinPublicKey([0xabu8; 32]);
        let hex = pk.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(hex, "ab".repeat(32));
    }

    #[test]
    fn unshielded_utxos_default_is_empty() {
        let u = UnshieldedUtxos::default();
        assert!(u.created.is_empty());
        assert!(u.spent.is_empty());
    }
}
