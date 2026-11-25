//! Host-side error types.
//!
//! Mirror of the runtime's [`moonproof_runtime::ContractRuntimeError`]
//! plus the heavy variants (wallet / proving / indexer / contracts)
//! that the lifecycle layer needs to surface.

use std::fmt;

use thiserror::Error;

use crate::types::{CircuitId, FinalizedTxData, PrivateStateId, SegmentStatus};

/// Format a [`FinalizedTxData::segment_status_map`] for inclusion in
/// the error Display output.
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

/// Host-side error — the wasm-friendly runtime returns
/// [`moonproof_runtime::ContractRuntimeError`]; we mirror its shape
/// and add the heavy variants the lifecycle layer needs (wallet,
/// proving, indexer, the structured TS-port [`ContractsError`]).
#[derive(Debug, Error)]
pub enum ContractRuntimeError {
    #[error("hex decode failed: {0}")]
    HexDecode(#[from] hex::FromHexError),

    #[error("deserialize failed ({context}): {source}")]
    Deserialize {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    #[error("serialize failed ({context}): {source}")]
    Serialize {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    #[error("contract action address {got} does not match expected {expected}")]
    AddressMismatch { expected: String, got: String },

    #[error("no contract deployed at address {0}")]
    NotFound(String),

    #[error("indexer query failed: {0}")]
    Indexer(String),

    #[error("wallet error: {0}")]
    Wallet(#[from] moonproof_wallet::WalletError),

    /// A circuit's `assert` did not hold; carries its message.
    #[error("assert failed: {0}")]
    AssertionFailed(String),

    #[error("circuit execution failed: {0}")]
    CircuitExecution(String),

    #[error("proof generation failed: {0}")]
    Proving(String),

    #[error("ZK artifact integrity: {0}")]
    ZkArtifactIntegrity(String),

    #[error("provider error ({provider}): {message}")]
    Provider {
        provider: &'static str,
        message: String,
    },

    #[error("i/o error ({context}): {source}")]
    Io {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },

    #[error("well-formedness check failed: {0}")]
    WellFormed(String),

    #[error(transparent)]
    Contracts(#[from] ContractsError),
}

pub type Result<T> = std::result::Result<T, ContractRuntimeError>;

/// Bridge errors bubbled from the runtime crate up into the host's
/// error type. Maps each runtime variant onto its host counterpart.
impl From<moonproof_runtime::ContractRuntimeError> for ContractRuntimeError {
    fn from(e: moonproof_runtime::ContractRuntimeError) -> Self {
        use moonproof_runtime::ContractRuntimeError as RE;
        match e {
            RE::HexDecode(e) => Self::HexDecode(e),
            RE::Deserialize { context, source } => Self::Deserialize { context, source },
            RE::Serialize { context, source } => Self::Serialize { context, source },
            RE::AddressMismatch { expected, got } => Self::AddressMismatch { expected, got },
            RE::NotFound(s) => Self::NotFound(s),
            RE::AssertionFailed(s) => Self::AssertionFailed(s),
            RE::CircuitExecution(s) => Self::CircuitExecution(s),
            RE::Provider { provider, message } => Self::Provider { provider, message },
            RE::Io { context, source } => Self::Io { context, source },
            RE::WellFormed(s) => Self::WellFormed(s),
        }
    }
}

// =====================================================================
// TS-layer errors — 1:1 port of errors.ts
// =====================================================================

/// Union of every error class exported from
/// `@midnight-ntwrk/midnight-js-contracts/src/errors.ts`.
#[derive(Debug, Error)]
pub enum ContractsError {
    #[error(
        "Transaction failed (status={status:?}, tx_id={tx_id}, circuit_ids={circuit_ids:?}, segments={segments})",
        status = finalized_tx_data.status,
        tx_id = finalized_tx_data.tx_id,
        circuit_ids = circuit_ids,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    TxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
        circuit_ids: Option<Vec<CircuitId>>,
    },

    #[error(
        "DeployTxFailedError: deploy tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    DeployTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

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

    #[error(
        "ReplaceMaintenanceAuthorityTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    ReplaceMaintenanceAuthorityTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    #[error(
        "RemoveVerifierKeyTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    RemoveVerifierKeyTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    #[error(
        "InsertVerifierKeyTxFailedError: tx {tx_id} did not succeed (status={status:?}, segments={segments})",
        tx_id = finalized_tx_data.tx_id,
        status = finalized_tx_data.status,
        segments = format_segment_status_map(&finalized_tx_data.segment_status_map),
    )]
    InsertVerifierKeyTxFailed {
        finalized_tx_data: Box<FinalizedTxData>,
    },

    #[error("ContractTypeError: the following circuits are undefined or have mismatched verifier keys: {mismatched_circuit_ids:?}")]
    ContractType {
        contract_state_bytes: Vec<u8>,
        mismatched_circuit_ids: Vec<CircuitId>,
    },

    #[error(
        "IncompleteCallTxPrivateStateConfig: 'privateStateId' was defined for call transaction \
         while 'privateStateProvider' was undefined"
    )]
    IncompleteCallTxPrivateStateConfig,

    #[error(
        "IncompleteFindContractPrivateStateConfig: 'initialPrivateState' was defined for contract \
         find while 'privateStateId' was undefined"
    )]
    IncompleteFindContractPrivateStateConfig,

    #[error(
        "ScopedTransactionIdentityMismatchError: {}",
        describe_identity_mismatch(cached, requested)
    )]
    ScopedTransactionIdentityMismatch {
        cached: ScopedTxIdentity,
        requested: ScopedTxIdentity,
    },
}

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
    #[must_use]
    pub fn tx_failed(finalized_tx_data: FinalizedTxData) -> Self {
        Self::TxFailed {
            finalized_tx_data: Box::new(finalized_tx_data),
            circuit_ids: None,
        }
    }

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

    #[test]
    fn tx_failed_display_handles_absent_segment_status_map() {
        let mut data = fixture_finalized();
        data.segment_status_map = None;
        let err = ContractsError::tx_failed(data);
        let s = format!("{err}");
        assert!(s.contains("segments=None"), "{s}");
    }

    #[test]
    fn tx_failed_display_handles_empty_segment_status_map() {
        let err = ContractsError::tx_failed(fixture_finalized_with_segments(
            TxStatus::FailFallible,
            BTreeMap::new(),
        ));
        let s = format!("{err}");
        assert!(s.contains("segments={}"), "{s}");
    }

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
