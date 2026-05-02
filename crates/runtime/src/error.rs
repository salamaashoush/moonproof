//! Error types for the contract runtime.
//!
//! Port of `@midnight-ntwrk/midnight-js-contracts/src/errors.ts` plus a
//! low-level [`ContractRuntimeError`] for infrastructure / serialization
//! / indexer errors that have no TS counterpart (the TS SDK surfaces
//! those as generic `Error`s).
//!
//! All TS error classes that the contracts package exports get a Rust
//! equivalent — none are dropped.

use std::fmt;

use thiserror::Error;

use crate::types::{CircuitId, FinalizedTxData, PrivateStateId, SegmentStatus};

/// Format a [`FinalizedTxData::segment_status_map`] for inclusion in
/// the error Display output.
///
/// Port of the TS `errors.ts` JSON serializer that emits
/// `Object.fromEntries(map)` so callers can read which segments
/// succeeded vs failed straight from the error message. The Rust
/// equivalent is a `key=value` joined list because Rust idioms favour
/// `Display` over JSON for errors.
fn format_segment_status_map(
    map: &Option<std::collections::BTreeMap<u16, SegmentStatus>>,
) -> String {
    match map {
        None => "None".to_owned(),
        Some(m) if m.is_empty() => "{}".to_owned(),
        Some(m) => {
            let mut out = String::from("{");
            let mut first = true;
            for (seg, status) in m {
                if !first {
                    out.push_str(", ");
                }
                first = false;
                out.push_str(&format!("{seg}={status:?}"));
            }
            out.push('}');
            out
        }
    }
}

// =====================================================================
// Low-level infra errors
// =====================================================================

/// Runtime/infrastructure errors. These surface below the TS error
/// layer — in TS these are generic `Error`s thrown from the provider
/// implementations, GraphQL client, etc. The Rust port keeps them as a
/// dedicated enum so callers can pattern-match on the concrete failure.
#[derive(Debug, Error)]
pub enum ContractRuntimeError {
    /// A hex-encoded indexer payload failed to decode.
    #[error("hex decode failed: {0}")]
    HexDecode(#[from] hex::FromHexError),

    /// A tagged-serialized blob (e.g. `ContractState`) failed to parse.
    #[error("deserialize failed ({context}): {source}")]
    Deserialize {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// A tagged-serialize call failed — shouldn't happen in practice
    /// because we only serialize well-formed ledger types, but
    /// surfaces the underlying `io::Error` for diagnostics if it does.
    #[error("serialize failed ({context}): {source}")]
    Serialize {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// The indexer returned a contract action for an address that
    /// doesn't match the runtime state's address. Should never happen
    /// when the caller wires the subscription's `address` filter
    /// correctly, but we guard against it because the fold helper is
    /// otherwise blind to the mismatch.
    #[error("contract action address {got} does not match expected {expected}")]
    AddressMismatch { expected: String, got: String },

    /// The indexer's `contractAction` query returned `null` for the
    /// requested address — port of the TS `assertDefined(..., 'No contract
    /// deployed at contract address ...')` pattern.
    #[error("no contract deployed at address {0}")]
    NotFound(String),

    /// Wrapped error from the indexer GraphQL client.
    #[error("indexer query failed: {0}")]
    Indexer(String),

    /// Wrapped error from the wallet / facade layer.
    #[error("wallet error: {0}")]
    Wallet(#[from] moonproof_wallet::WalletError),

    /// Wrapped error from a circuit execution — the concrete
    /// `CompactError`-equivalent thrown by the Rust-side contract
    /// runtime. Port of the TS `ContractRuntimeError` / `CompactError`
    /// surface.
    #[error("circuit execution failed: {0}")]
    CircuitExecution(String),

    /// Wrapped error from proof generation (ZK proving step).
    #[error("proof generation failed: {0}")]
    Proving(String),

    /// A provider call (private-state / public-data / zk-config /
    /// wallet / midnight / proof) returned an error.
    #[error("provider error ({provider}): {message}")]
    Provider {
        provider: &'static str,
        message: String,
    },

    /// I/O error reading a ZK artifact file.
    #[error("i/o error ({context}): {source}")]
    Io {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// A well-formedness check failed before submission — e.g.
    /// `Transaction::well_formed` rejected a locally-built tx.
    #[error("well-formedness check failed: {0}")]
    WellFormed(String),

    /// A structured contract-layer error — port of one of the TS
    /// error classes (see [`ContractsError`]).
    #[error(transparent)]
    Contracts(#[from] ContractsError),
}

pub type Result<T> = std::result::Result<T, ContractRuntimeError>;

// =====================================================================
// TS-layer errors — 1:1 port of errors.ts
// =====================================================================

/// Union of every error class exported from
/// `@midnight-ntwrk/midnight-js-contracts/src/errors.ts`. Nested inside
/// [`ContractRuntimeError::Contracts`] so callers can either handle
/// them unstructured (via `Display`) or pattern-match on the variant.
#[derive(Debug, Error)]
pub enum ContractsError {
    /// A transaction submitted to a consensus node failed. Base class
    /// for the four `*TxFailedError` variants below; kept here as a
    /// catch-all for callers that only need "did it fail".
    ///
    /// Port of TS `TxFailedError`.
    #[error(
        "Transaction failed (status={status:?}, tx_id={tx_id}, circuit_ids={circuit_ids:?}, segments={segments})",
        status = finalized_tx_data.status,
        tx_id = finalized_tx_data.tx_id,
        circuit_ids = circuit_ids,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    TxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
        /// One or more circuit ids if this failure came from a call
        /// tx. `None` for deploy / maintenance txs.
        circuit_ids: Option<Vec<CircuitId>>,
    },

    /// A deploy transaction was not successfully applied. Port of TS
    /// `DeployTxFailedError`.
    #[error(
        "DeployTxFailedError: deploy tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    DeployTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    /// A call transaction was not successfully applied. Port of TS
    /// `CallTxFailedError`.
    #[error(
        "CallTxFailedError: call tx {tx_id} (circuits={circuit_ids:?}) did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    CallTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
        circuit_ids: Vec<CircuitId>,
    },

    /// A contract-maintenance-authority replacement transaction
    /// failed. Port of TS `ReplaceMaintenanceAuthorityTxFailedError`.
    #[error(
        "ReplaceMaintenanceAuthorityTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    ReplaceMaintenanceAuthorityTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    /// A verifier-key removal transaction failed. Port of TS
    /// `RemoveVerifierKeyTxFailedError`.
    #[error(
        "RemoveVerifierKeyTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    RemoveVerifierKeyTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    /// A verifier-key insertion transaction failed. Port of TS
    /// `InsertVerifierKeyTxFailedError`.
    #[error(
        "InsertVerifierKeyTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    InsertVerifierKeyTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    /// Contract-type mismatch between local circuit set and the
    /// verifier keys installed at a deployed contract address. Port of
    /// TS `ContractTypeError`.
    ///
    /// Carries the deployed `ContractState` bytes (for diagnostics)
    /// and the list of circuit ids that were either missing or had a
    /// mismatched verifier key.
    #[error("ContractTypeError: the following circuits are undefined or have mismatched verifier keys: {mismatched_circuit_ids:?}")]
    ContractType {
        /// Tagged-serialized bytes of the on-chain `ContractState`
        /// that failed the verification.
        contract_state_bytes: Vec<u8>,
        mismatched_circuit_ids: Vec<CircuitId>,
    },

    /// Caller passed `privateStateId` to a call tx while omitting a
    /// `privateStateProvider` — the private state update would have
    /// been silently dropped. Port of TS
    /// `IncompleteCallTxPrivateStateConfig`.
    #[error(
        "IncompleteCallTxPrivateStateConfig: 'privateStateId' was defined for call transaction \
         while 'privateStateProvider' was undefined"
    )]
    IncompleteCallTxPrivateStateConfig,

    /// Caller passed `initialPrivateState` to a find-contract call
    /// while omitting `privateStateId` — nowhere to store it. Port of
    /// TS `IncompleteFindContractPrivateStateConfig`.
    #[error(
        "IncompleteFindContractPrivateStateConfig: 'initialPrivateState' was defined for contract \
         find while 'privateStateId' was undefined"
    )]
    IncompleteFindContractPrivateStateConfig,

    /// A scoped transaction attempted to use cached states under a
    /// different `(contractAddress, privateStateId?)` identity than
    /// originally cached. Port of TS
    /// `ScopedTransactionIdentityMismatchError`.
    #[error(
        "ScopedTransactionIdentityMismatchError: {}",
        describe_identity_mismatch(cached, requested)
    )]
    ScopedTransactionIdentityMismatch {
        cached: ScopedTxIdentity,
        requested: ScopedTxIdentity,
    },
}

/// (contract-address, optional private-state-id) tuple that identifies
/// a scoped-transaction cache key. Port of the anonymous object type in
/// TS `ScopedTransactionIdentityMismatchError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedTxIdentity {
    pub contract_address: String,
    pub private_state_id: Option<PrivateStateId>,
}

fn describe_identity_mismatch(cached: &ScopedTxIdentity, requested: &ScopedTxIdentity) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Cannot use cached states from contract '{}'",
        cached.contract_address
    ));
    if let Some(ref p) = cached.private_state_id {
        out.push_str(&format!(" (privateStateId: '{p}')"));
    }
    out.push_str(&format!(" for contract '{}'", requested.contract_address));
    if let Some(ref p) = requested.private_state_id {
        out.push_str(&format!(" (privateStateId: '{p}')"));
    }
    out.push_str(". Scoped transactions must target the same contract and private state identity.");
    out
}

impl ContractsError {
    /// Convenience constructor matching TS
    /// `new TxFailedError(finalizedTxData)`.
    #[must_use]
    pub fn tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::TxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
            circuit_ids: None,
        }
    }

    /// Convenience constructor matching TS
    /// `new TxFailedError(finalizedTxData, circuitId)` where
    /// `circuitId` is a single id.
    #[must_use]
    pub fn tx_failed_with_circuit(
        finalized_tx_data: FinalizedTxData,
        circuit_id: CircuitId,
    ) -> Self {
        Self::TxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
            circuit_ids: Some(vec![circuit_id]),
        }
    }

    /// Convenience constructor matching TS
    /// `new TxFailedError(finalizedTxData, circuitIds)`.
    #[must_use]
    pub fn tx_failed_with_circuits(
        finalized_tx_data: FinalizedTxData,
        circuit_ids: Vec<CircuitId>,
    ) -> Self {
        Self::TxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
            circuit_ids: Some(circuit_ids),
        }
    }

    /// Convenience constructor — matches TS
    /// `new DeployTxFailedError(finalizedTxData)`.
    #[must_use]
    pub fn deploy_tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::DeployTxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
        }
    }

    #[must_use]
    pub fn call_tx_failed(
        finalized_tx_data: FinalizedTxData,
        circuit_ids: impl Into<Vec<CircuitId>>,
    ) -> Self {
        Self::CallTxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
            circuit_ids: circuit_ids.into(),
        }
    }

    #[must_use]
    pub fn replace_maintenance_authority_tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::ReplaceMaintenanceAuthorityTxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
        }
    }

    #[must_use]
    pub fn remove_verifier_key_tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::RemoveVerifierKeyTxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
        }
    }

    #[must_use]
    pub fn insert_verifier_key_tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::InsertVerifierKeyTxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
        }
    }

    #[must_use]
    pub fn contract_type(
        contract_state_bytes: Vec<u8>,
        mismatched_circuit_ids: Vec<CircuitId>,
    ) -> Self {
        Self::ContractType {
            contract_state_bytes,
            mismatched_circuit_ids,
        }
    }
}

impl fmt::Display for ScopedTxIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ref p) = self.private_state_id {
            write!(f, "{}:{}", self.contract_address, p)
        } else {
            write!(f, "{}", self.contract_address)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        BlockHash, Fees, SegmentStatus, TransactionHash, TransactionId, TxStatus, UnshieldedUtxos,
    };
    use std::collections::BTreeMap;

    fn fixture_finalized() -> FinalizedTxData {
        let mut seg = BTreeMap::new();
        seg.insert(1u16, SegmentStatus::Success);
        FinalizedTxData {
            tx_id: TransactionId::new("0xfeed"),
            identifiers: vec![TransactionId::new("0xfeed")],
            tx_hash: TransactionHash::new("0xbeef"),
            block_hash: BlockHash::new("0xcafe"),
            block_height: 7,
            block_timestamp_ms: 1_700_000_000_000,
            block_author: Some("alice".to_owned()),
            indexer_id: 42,
            protocol_version: moonproof_wallet::ProtocolVersion(8),
            status: TxStatus::FailEntirely,
            segment_status_map: Some(seg),
            fees: Fees {
                paid_fees: "0".to_owned(),
                estimated_fees: "1".to_owned(),
            },
            unshielded: UnshieldedUtxos::default(),
            tx_bytes: Vec::new(),
        }
    }

    #[test]
    fn tx_failed_with_circuit_keeps_circuit_id() {
        let err = ContractsError::tx_failed_with_circuit(fixture_finalized(), "increment".into());
        let s = format!("{err}");
        assert!(s.contains("0xfeed"), "{s}");
        assert!(s.contains("increment"), "{s}");
    }

    #[test]
    fn deploy_tx_failed_display_mentions_status() {
        let err = ContractsError::deploy_tx_failed(fixture_finalized());
        let s = format!("{err}");
        assert!(s.contains("DeployTxFailedError"), "{s}");
        assert!(s.contains("FailEntirely"), "{s}");
    }

    #[test]
    fn call_tx_failed_lists_all_circuit_ids() {
        let err = ContractsError::call_tx_failed(
            fixture_finalized(),
            vec!["a".into(), "b".into(), "c".into()],
        );
        let s = format!("{err}");
        assert!(s.contains('a') && s.contains('b') && s.contains('c'), "{s}");
    }

    #[test]
    fn incomplete_call_tx_private_state_config_has_expected_message() {
        let err = ContractsError::IncompleteCallTxPrivateStateConfig;
        let s = format!("{err}");
        assert!(
            s.contains("privateStateId") && s.contains("privateStateProvider"),
            "{s}"
        );
    }

    #[test]
    fn incomplete_find_contract_private_state_config_has_expected_message() {
        let err = ContractsError::IncompleteFindContractPrivateStateConfig;
        let s = format!("{err}");
        assert!(
            s.contains("initialPrivateState") && s.contains("privateStateId"),
            "{s}"
        );
    }

    #[test]
    fn scoped_transaction_identity_mismatch_formats_cached_and_requested() {
        let err = ContractsError::ScopedTransactionIdentityMismatch {
            cached: ScopedTxIdentity {
                contract_address: "contract_a".to_owned(),
                private_state_id: Some(PrivateStateId::new("state_a")),
            },
            requested: ScopedTxIdentity {
                contract_address: "contract_b".to_owned(),
                private_state_id: Some(PrivateStateId::new("state_b")),
            },
        };
        let s = format!("{err}");
        assert!(
            s.contains("contract_a")
                && s.contains("contract_b")
                && s.contains("state_a")
                && s.contains("state_b"),
            "{s}"
        );
        assert!(s.contains("Scoped transactions must target the same contract"));
    }

    #[test]
    fn scoped_transaction_identity_mismatch_without_private_state_omits_colon() {
        let err = ContractsError::ScopedTransactionIdentityMismatch {
            cached: ScopedTxIdentity {
                contract_address: "contract_a".to_owned(),
                private_state_id: None,
            },
            requested: ScopedTxIdentity {
                contract_address: "contract_b".to_owned(),
                private_state_id: None,
            },
        };
        let s = format!("{err}");
        assert!(!s.contains("privateStateId"), "{s}");
    }

    #[test]
    fn scoped_tx_identity_display_with_and_without_private_state() {
        let with = ScopedTxIdentity {
            contract_address: "abc".to_owned(),
            private_state_id: Some(PrivateStateId::new("ps")),
        };
        assert_eq!(format!("{with}"), "abc:ps");
        let without = ScopedTxIdentity {
            contract_address: "xyz".to_owned(),
            private_state_id: None,
        };
        assert_eq!(format!("{without}"), "xyz");
    }

    #[test]
    fn contract_runtime_error_wraps_contracts_error_via_from() {
        let infra: ContractRuntimeError =
            ContractsError::deploy_tx_failed(fixture_finalized()).into();
        matches!(infra, ContractRuntimeError::Contracts(_));
    }

    #[test]
    fn contract_type_error_lists_mismatched_circuits() {
        let err = ContractsError::contract_type(
            vec![1u8, 2, 3],
            vec!["missing_circuit".into(), "mismatched_vk".into()],
        );
        let s = format!("{err}");
        assert!(
            s.contains("missing_circuit") && s.contains("mismatched_vk"),
            "{s}"
        );
    }

    // -----------------------------------------------------------------
    // Ports of `errors.test.ts`. The TS suite asserts that
    // `error.message` round-trips through `JSON.parse`; the Rust port
    // adapts to `Display` (the canonical Rust error-message surface)
    // and verifies the same information is observable from the
    // formatted message. The variant fields stay public so structured
    // access is still available to callers that prefer it.
    // -----------------------------------------------------------------

    fn fixture_finalized_with_segments(
        status: TxStatus,
        segments: BTreeMap<u16, SegmentStatus>,
    ) -> FinalizedTxData {
        FinalizedTxData {
            segment_status_map: Some(segments),
            status,
            ..fixture_finalized()
        }
    }

    /// ports: errors.test.ts::TxFailedError::should serialize segmentStatusMap in error message
    #[test]
    fn tx_failed_display_exposes_segment_status_map_entries() {
        let mut segments = BTreeMap::new();
        segments.insert(0u16, SegmentStatus::Success);
        segments.insert(1u16, SegmentStatus::Fail);
        let err = ContractsError::tx_failed(fixture_finalized_with_segments(
            TxStatus::FailFallible,
            segments,
        ));
        let s = format!("{err}");
        assert!(s.contains("0=Success"), "{s}");
        assert!(s.contains("1=Fail"), "{s}");
    }

    /// ports: errors.test.ts::TxFailedError::should handle undefined segmentStatusMap
    #[test]
    fn tx_failed_display_handles_absent_segment_status_map() {
        let mut data = fixture_finalized();
        data.segment_status_map = None;
        let err = ContractsError::tx_failed(data);
        let s = format!("{err}");
        // Display must format cleanly even when no segment map was
        // observed — equivalent to TS's `JSON.parse(...)` not throwing
        // on an `undefined` field.
        assert!(s.contains("segments=None"), "{s}");
    }

    /// ports: errors.test.ts::TxFailedError::should serialize empty segmentStatusMap as empty object
    #[test]
    fn tx_failed_display_handles_empty_segment_status_map() {
        let err = ContractsError::tx_failed(fixture_finalized_with_segments(
            TxStatus::FailFallible,
            BTreeMap::new(),
        ));
        let s = format!("{err}");
        assert!(s.contains("segments={}"), "{s}");
    }

    /// ports: errors.test.ts::CallTxFailedError::should include circuitId and serialized segmentStatusMap
    #[test]
    fn call_tx_failed_display_exposes_circuit_id_and_segment_status_map() {
        let mut segments = BTreeMap::new();
        segments.insert(0u16, SegmentStatus::Success);
        segments.insert(1u16, SegmentStatus::Fail);
        let err = ContractsError::call_tx_failed(
            fixture_finalized_with_segments(TxStatus::FailFallible, segments),
            vec![CircuitId::new("testCircuit")],
        );
        let s = format!("{err}");
        assert!(s.contains("testCircuit"), "{s}");
        assert!(s.contains("0=Success"), "{s}");
        assert!(s.contains("1=Fail"), "{s}");
    }
}
