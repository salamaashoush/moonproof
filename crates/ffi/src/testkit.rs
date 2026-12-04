//! Unified contract testing and scripting environment for every host
//! language (`Python`, `Go`, `Kotlin`/`Java`, `Swift`, `C#`, `Ruby`).
//!
//! Mirrors `@moonproof/node`'s `Chain` / `Contract` / `Artifact` /
//! `Receipt` / `Account` / `DeployOptions` surface over
//! [`moonproof_testkit`], exposing both:
//!
//! - **Async methods** (`#[uniffi::export(async_runtime = "tokio")]`) so
//!   async-first ecosystems (Swift, Kotlin, C#, Python `AsyncChain`) never
//!   block UI or event-loop threads on network calls.
//! - **Sync counterparts (`*_sync`)** backed by the single shared Tokio
//!   runtime in [`crate::rt`] so synchronous ecosystems (Go, Ruby, sync
//!   Python `Chain` / `pytest`) work with zero async boilerplate.
//!
//! Performance notes:
//! - Immutable contract metadata (`name`, `address`, `holder`, `account`)
//!   is cached on [`Contract`] for zero-lock O(1) reads.
//! - Circuit coverage (`MOONPROOF_COVERAGE_OUT`) is flushed on `Chain::drop`
//!   and explicit [`flush_coverage`] rather than per-call, keeping hot
//!   simulator loops allocation- and syscall-light.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use moonproof_contracts::audit::format_human;
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_testkit::expect::{EventMatch, Secret};
use moonproof_testkit::{
    Account as TkAccount, ActionRecord as TkActionRecord, Artifact as TkArtifact,
    BalanceChange as TkBalanceChange, Batch as TkBatch, CallEffects as TkCallEffects, CallOutcome,
    CalleeOutcome, ChainInvariantFailure, ChainInvariantReport, ChainInvariantSession,
    CircuitProfile as TkCircuitProfile, ClaimedCall as TkClaimedCall, ContractAuditReport,
    ContractChain, ContractId, ContractStateDiff, Coverage, Error as TkError, Event as TkEvent,
    FieldChange as TkFieldChange, Holder as TkHolder, HostInvariantStep,
    InvariantConfig as TkInvariantConfig, PrivacyAudit, Project, Severity, Snapshot as TkSnapshot,
    StaticFinding as TkStaticFinding, Submitted, Token as TkToken, WitnessCall as TkWitnessCall,
    WitnessSnapshot, ZkirCheckReport as TkZkirCheckReport,
};

use crate::rt::block_on;
use crate::runtime_value::{into_ir_value, RuntimeValue};
use crate::witnesses::{rejecting_witnesses, Witnesses, WitnessesAdapter};

// =====================================================================
// Process-wide circuit coverage (flushed on Drop / explicit flush)
// =====================================================================

fn process_coverage() -> &'static Arc<Coverage> {
    static COV: OnceLock<Arc<Coverage>> = OnceLock::new();
    COV.get_or_init(|| Arc::new(Coverage::default()))
}

fn coverage_dir_from_env() -> Option<PathBuf> {
    std::env::var("MOONPROOF_COVERAGE_OUT")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn maybe_flush_env_coverage() {
    if let Some(dir) = coverage_dir_from_env() {
        let _ = process_coverage().write_to(&dir);
    }
}

// =====================================================================
// Process-wide privacy audit (flushed on Drop / explicit flush)
// =====================================================================

fn process_audit() -> &'static Arc<PrivacyAudit> {
    static AUDIT: OnceLock<Arc<PrivacyAudit>> = OnceLock::new();
    AUDIT.get_or_init(|| Arc::new(PrivacyAudit::from_env_allowlist()))
}

fn audit_dir_from_env() -> Option<PathBuf> {
    std::env::var("MOONPROOF_AUDIT_OUT")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn maybe_flush_env_audit() {
    if let Some(dir) = audit_dir_from_env() {
        let _ = process_audit().write_to(&dir);
    }
}

// =====================================================================
// Error enum — preserves moonproof_testkit::Error variants cleanly.
// Uses `details` instead of `message` to avoid Kotlin Throwable clashes.
// =====================================================================

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum TestkitError {
    #[error("no contract named `{name}` in this project (declared: {declared})")]
    UnknownContract { name: String, declared: String },
    #[error("contract artifact not found at {path}: run `moonproof build` first")]
    MissingArtifact { path: String },
    #[error("loading contract `{name}`: {details}")]
    Load { name: String, details: String },
    #[error("account `{name}`: {details}")]
    Account { name: String, details: String },
    #[error("`{contract}` has no circuit `{circuit}` (circuits: {available})")]
    UnknownCircuit {
        contract: String,
        circuit: String,
        available: String,
    },
    #[error("`{contract}` has no ledger field `{field}` (fields: {available})")]
    UnknownField {
        contract: String,
        field: String,
        available: String,
    },
    #[error("deploying `{contract}`: {details}")]
    Deploy { contract: String, details: String },
    #[error("verifying `{contract}`: {details}")]
    Verify { contract: String, details: String },
    #[error("maintaining `{contract}`: {details}")]
    Maintenance { contract: String, details: String },
    #[error("joining `{contract}` at {address}: {details}")]
    Join {
        contract: String,
        address: String,
        details: String,
    },
    #[error("{contract}.{circuit} reverted: {reason}")]
    Reverted {
        contract: String,
        circuit: String,
        reason: String,
    },
    #[error("{contract}.{circuit} failed: {details}")]
    Call {
        contract: String,
        circuit: String,
        details: String,
    },
    #[error("reading `{contract}.{field}`: {details}")]
    Ledger {
        contract: String,
        field: String,
        details: String,
    },
    #[error("no contract {id} on this chain")]
    UnknownContractId { id: String },
    #[error("no batch {id} is open on this chain")]
    UnknownBatch { id: u64 },
    #[error("committing the batch: {details}")]
    Batch { details: String },
    #[error("no snapshot {id} on this chain")]
    UnknownSnapshot { id: u64 },
    #[error("{operation} is only available on the simulator; this chain is {chain_kind}")]
    Unsupported {
        operation: String,
        chain_kind: String,
    },
    #[error("configuration: {details}")]
    Config { details: String },
    #[error("network {network}: {details}")]
    Network { network: String, details: String },
    #[error("invalid argument: {details}")]
    InvalidArgument { details: String },
}

impl From<TkError> for TestkitError {
    fn from(err: TkError) -> Self {
        match err {
            TkError::UnknownContract { name, declared } => Self::UnknownContract { name, declared },
            TkError::MissingArtifact(path) => Self::MissingArtifact {
                path: path.display().to_string(),
            },
            TkError::Load { name, message } => Self::Load {
                name,
                details: message,
            },
            TkError::Account { name, message } => Self::Account {
                name,
                details: message,
            },
            TkError::UnknownCircuit {
                contract,
                circuit,
                available,
            } => Self::UnknownCircuit {
                contract,
                circuit,
                available,
            },
            TkError::UnknownField {
                contract,
                field,
                available,
            } => Self::UnknownField {
                contract,
                field,
                available,
            },
            TkError::Deploy { contract, message } => Self::Deploy {
                contract,
                details: message,
            },
            TkError::Verify { contract, message } => Self::Verify {
                contract,
                details: message,
            },
            TkError::Maintenance { contract, message } => Self::Maintenance {
                contract,
                details: message,
            },
            TkError::Join {
                contract,
                address,
                message,
            } => Self::Join {
                contract,
                address,
                details: message,
            },
            TkError::Reverted {
                contract,
                circuit,
                reason,
            } => Self::Reverted {
                contract,
                circuit,
                reason,
            },
            TkError::Call {
                contract,
                circuit,
                message,
            } => Self::Call {
                contract,
                circuit,
                details: message,
            },
            TkError::Ledger {
                contract,
                field,
                message,
            } => Self::Ledger {
                contract,
                field,
                details: message,
            },
            TkError::UnknownContractId(id) => Self::UnknownContractId { id },
            TkError::UnknownBatch(id) => Self::UnknownBatch { id },
            TkError::Batch(details) => Self::Batch { details },
            TkError::UnknownSnapshot(id) => Self::UnknownSnapshot { id },
            TkError::Unsupported { operation, chain } => Self::Unsupported {
                operation: operation.to_owned(),
                chain_kind: chain,
            },
            TkError::Config(details) => Self::Config { details },
            TkError::Network { network, message } => Self::Network {
                network,
                details: message,
            },
        }
    }
}

fn invalid_arg(details: impl Into<String>) -> TestkitError {
    TestkitError::InvalidArgument {
        details: details.into(),
    }
}

// =====================================================================
// Records and enums — canonical names matching @moonproof/node
// =====================================================================

/// A named party on a chain: public keys and bech32m address.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Account {
    pub name: String,
    pub address: String,
    pub coin_public_key_hex: String,
    pub user_address_hex: String,
}

impl From<&TkAccount> for Account {
    fn from(account: &TkAccount) -> Self {
        Self {
            name: account.name().to_owned(),
            address: account.address().to_owned(),
            coin_public_key_hex: hex::encode(account.coin_public_key().0),
            user_address_hex: hex::encode(account.user_address()),
        }
    }
}

impl TryFrom<Account> for TkAccount {
    type Error = TestkitError;

    fn try_from(account: Account) -> Result<Self, Self::Error> {
        let user_address = moonproof_testkit::bytes32(&account.user_address_hex).map_err(|e| {
            invalid_arg(format!("account `{}` user_address_hex: {e}", account.name))
        })?;
        let coin_public_key =
            moonproof_testkit::bytes32(&account.coin_public_key_hex).map_err(|e| {
                invalid_arg(format!(
                    "account `{}` coin_public_key_hex: {e}",
                    account.name
                ))
            })?;
        Ok(Self::from_public(
            &account.name,
            account.address,
            user_address,
            CoinPublicKey(coin_public_key),
        ))
    }
}

/// Who holds a balance: a user or a contract, identified by 64-char hex address.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HolderRef {
    User { address: String },
    Contract { address: String },
}

impl From<TkHolder> for HolderRef {
    fn from(h: TkHolder) -> Self {
        match h {
            TkHolder::User(a) => Self::User {
                address: hex::encode(a),
            },
            TkHolder::Contract(a) => Self::Contract {
                address: hex::encode(a),
            },
        }
    }
}

impl TryFrom<HolderRef> for TkHolder {
    type Error = TestkitError;

    fn try_from(value: HolderRef) -> Result<Self, Self::Error> {
        match value {
            HolderRef::User { address } => {
                let bytes = moonproof_testkit::bytes32(&address).map_err(invalid_arg)?;
                Ok(Self::User(bytes))
            }
            HolderRef::Contract { address } => {
                let bytes = moonproof_testkit::bytes32(&address).map_err(invalid_arg)?;
                Ok(Self::Contract(bytes))
            }
        }
    }
}

/// A cross-contract call claimed in a circuit's effects.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimedCall {
    pub sequence: u64,
    pub address: String,
    pub entry_point: String,
}

/// Shielded or unshielded tokens minted under a domain separator.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MintedAmount {
    pub domain_sep: String,
    pub amount: u64,
}

/// An unshielded input or output amount (decimal `u128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TokenAmount {
    pub token: String,
    pub amount: String,
}

/// An unshielded payout to a user or contract (decimal `u128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClaimedSpend {
    pub token: String,
    pub recipient: HolderRef,
    pub amount: String,
}

/// What a call claimed and moved, as the ledger checks it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CallEffects {
    pub claimed_nullifiers: Vec<String>,
    pub claimed_shielded_receives: Vec<String>,
    pub claimed_shielded_spends: Vec<String>,
    pub claimed_contract_calls: Vec<ClaimedCall>,
    pub shielded_mints: Vec<MintedAmount>,
    pub unshielded_mints: Vec<MintedAmount>,
    pub unshielded_inputs: Vec<TokenAmount>,
    pub unshielded_outputs: Vec<TokenAmount>,
    pub claimed_unshielded_spends: Vec<ClaimedSpend>,
}

impl From<&TkCallEffects> for CallEffects {
    fn from(e: &TkCallEffects) -> Self {
        Self {
            claimed_nullifiers: e.claimed_nullifiers.iter().map(hex::encode).collect(),
            claimed_shielded_receives: e
                .claimed_shielded_receives
                .iter()
                .map(hex::encode)
                .collect(),
            claimed_shielded_spends: e.claimed_shielded_spends.iter().map(hex::encode).collect(),
            claimed_contract_calls: e
                .claimed_contract_calls
                .iter()
                .map(|c: &TkClaimedCall| ClaimedCall {
                    sequence: c.sequence,
                    address: hex::encode(c.address),
                    entry_point: hex::encode(c.entry_point),
                })
                .collect(),
            shielded_mints: e
                .shielded_mints
                .iter()
                .map(|(sep, amount)| MintedAmount {
                    domain_sep: hex::encode(sep),
                    amount: *amount,
                })
                .collect(),
            unshielded_mints: e
                .unshielded_mints
                .iter()
                .map(|(sep, amount)| MintedAmount {
                    domain_sep: hex::encode(sep),
                    amount: *amount,
                })
                .collect(),
            unshielded_inputs: e
                .unshielded_inputs
                .iter()
                .map(|(token, amount)| TokenAmount {
                    token: token.to_string(),
                    amount: amount.to_string(),
                })
                .collect(),
            unshielded_outputs: e
                .unshielded_outputs
                .iter()
                .map(|(token, amount)| TokenAmount {
                    token: token.to_string(),
                    amount: amount.to_string(),
                })
                .collect(),
            claimed_unshielded_spends: e
                .claimed_unshielded_spends
                .iter()
                .map(|(token, holder, amount)| ClaimedSpend {
                    token: token.to_string(),
                    recipient: (*holder).into(),
                    amount: amount.to_string(),
                })
                .collect(),
        }
    }
}

/// One holder's balance delta for a token (signed decimal `i128` string).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BalanceChange {
    pub holder: HolderRef,
    pub token: String,
    pub delta: String,
}

impl From<&TkBalanceChange> for BalanceChange {
    fn from(c: &TkBalanceChange) -> Self {
        Self {
            holder: c.holder.into(),
            token: c.token.to_string(),
            delta: c.delta.to_string(),
        }
    }
}

/// One event emitted by a circuit.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ContractEvent {
    pub contract: String,
    pub version: u32,
    pub tag: u32,
    pub kind: Option<String>,
    pub data: Vec<Vec<u8>>,
}

impl From<&TkEvent> for ContractEvent {
    fn from(e: &TkEvent) -> Self {
        Self {
            contract: hex::encode(e.contract),
            version: e.version,
            tag: e.tag,
            kind: e.kind().map(str::to_owned),
            data: e.data.clone(),
        }
    }
}

/// One cross-contract call recorded in a receipt.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CalleeCall {
    pub contract: String,
    pub circuit: String,
    pub effects: CallEffects,
}

impl From<&CalleeOutcome> for CalleeCall {
    fn from(c: &CalleeOutcome) -> Self {
        Self {
            contract: hex::encode(c.contract),
            circuit: c.circuit.clone(),
            effects: (&c.effects).into(),
        }
    }
}

/// Where a network transaction landed.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LandedTx {
    pub tx_hash: String,
    pub block_height: u64,
}

impl From<Submitted> for LandedTx {
    fn from(s: Submitted) -> Self {
        Self {
            tx_hash: s.tx_hash,
            block_height: s.block_height,
        }
    }
}

/// Optional parameters when deploying a contract on a [`Chain`].
#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct DeployOptions {
    /// Named account to deploy as; defaults to `alice` on the simulator
    /// or the signing wallet on a network.
    pub account: Option<String>,
    /// Constructor arguments (`Null` when omitted).
    pub args: Option<RuntimeValue>,
    /// Initial private state for witnesses (`Null` when omitted).
    pub private_state: Option<RuntimeValue>,
}

/// Summary returned by a live ZKIR v3.2 verification pass on a circuit call.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ZkirCheckReportRecord {
    pub circuit: String,
    pub instruction_count: u64,
    pub halo2_k: u32,
    pub verified_public_ops: u64,
    pub guarded_skipped_ops: u64,
    pub private_transcript_atoms: u64,
}

impl From<&TkZkirCheckReport> for ZkirCheckReportRecord {
    fn from(r: &TkZkirCheckReport) -> Self {
        Self {
            circuit: r.circuit.clone(),
            instruction_count: usize_to_u64(r.instruction_count),
            halo2_k: r.halo2_k,
            verified_public_ops: usize_to_u64(r.verified_public_ops),
            guarded_skipped_ops: usize_to_u64(r.guarded_skipped_ops),
            private_transcript_atoms: usize_to_u64(r.private_transcript_atoms),
        }
    }
}

/// One recorded witness invocation captured during simulated execution.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct WitnessCallRecord {
    pub name: String,
    pub args: RuntimeValue,
    pub observed: RuntimeValue,
    pub next_private_state: RuntimeValue,
}

impl From<TkWitnessCall> for WitnessCallRecord {
    fn from(c: TkWitnessCall) -> Self {
        Self {
            name: c.name,
            args: c.args.into(),
            observed: c.observed.into(),
            next_private_state: c.next_private_state.into(),
        }
    }
}

/// Per-field ledger delta between two snapshots (`kind` is `"added"`, `"removed"`, or `"modified"`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FieldChangeRecord {
    pub field: String,
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Per-contract structured ledger state diff.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ContractStateDiffRecord {
    pub contract_name: String,
    pub contract_address: String,
    pub changes: Vec<FieldChangeRecord>,
    pub pretty: String,
    pub is_empty: bool,
}

impl From<&ContractStateDiff> for ContractStateDiffRecord {
    fn from(d: &ContractStateDiff) -> Self {
        let changes = d
            .diff
            .changes
            .iter()
            .map(|(field, change)| match change {
                TkFieldChange::Added(val) => FieldChangeRecord {
                    field: field.clone(),
                    kind: "added".to_owned(),
                    before: None,
                    after: Some(val.pretty()),
                },
                TkFieldChange::Removed(val) => FieldChangeRecord {
                    field: field.clone(),
                    kind: "removed".to_owned(),
                    before: Some(val.pretty()),
                    after: None,
                },
                TkFieldChange::Modified { before, after } => FieldChangeRecord {
                    field: field.clone(),
                    kind: "modified".to_owned(),
                    before: Some(before.pretty()),
                    after: Some(after.pretty()),
                },
            })
            .collect();
        Self {
            contract_name: d.contract_name.clone(),
            contract_address: d.contract_address.clone(),
            changes,
            pretty: d.pretty(),
            is_empty: d.is_empty(),
        }
    }
}

/// One static `MP001`–`MP005` privacy or soundness finding.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StaticFindingRecord {
    pub rule: String,
    pub rule_id: String,
    pub severity: String,
    pub contract: String,
    pub circuit: String,
    pub source: String,
    pub sink: String,
    pub detail: String,
    pub remediation: String,
    pub source_file: Option<String>,
}

impl From<&TkStaticFinding> for StaticFindingRecord {
    fn from(f: &TkStaticFinding) -> Self {
        Self {
            rule: f.rule.slug().to_owned(),
            rule_id: f.rule_id.clone(),
            severity: f.severity.as_str().to_owned(),
            contract: f.contract.clone(),
            circuit: f.circuit.clone(),
            source: f.source.clone(),
            sink: f.sink.describe(),
            detail: f.message.clone(),
            remediation: f.remediation.clone(),
            source_file: f.source_file.clone(),
        }
    }
}

/// Complete static `MP001`–`MP005` privacy audit report for one contract.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StaticAuditReportRecord {
    pub contract_name: String,
    pub circuits_analyzed: u32,
    pub witnesses_found: Vec<String>,
    pub clean: bool,
    pub findings: Vec<StaticFindingRecord>,
    pub pretty: String,
}

impl From<&ContractAuditReport> for StaticAuditReportRecord {
    fn from(report: &ContractAuditReport) -> Self {
        Self {
            contract_name: report.contract.clone(),
            circuits_analyzed: usize_to_u32(report.circuits_analyzed),
            witnesses_found: report.witnesses_found.clone(),
            clean: report.count_at_least(Severity::Medium) == 0,
            findings: report.findings.iter().map(Into::into).collect(),
            pretty: format_human(std::slice::from_ref(report)),
        }
    }
}

/// Aggregated 5D circuit execution profile statistics for one `(contract, circuit)` pair.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CircuitProfileRecord {
    pub contract: String,
    pub circuit: String,
    pub calls: u64,
    pub failures: u64,
    pub min_us: u64,
    pub avg_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    pub avg_public_ops: u64,
    pub avg_popeq_reads: u64,
    pub avg_private_outputs: u64,
    pub avg_emitted_events: u64,
    /// Ledger modeled single-threaded compute time in picoseconds (decimal `u128` string).
    pub avg_compute_time: String,
    /// Ledger modeled storage read time in picoseconds (decimal `u128` string).
    pub avg_read_time: String,
    /// Ledger modeled absolute bytes written (decimal `u128` string).
    pub avg_bytes_written: String,
    /// Ledger modeled bytes deleted (decimal `u128` string).
    pub avg_bytes_deleted: String,
    pub zkir_instructions: Option<u64>,
    pub halo2_k: Option<u32>,
}

impl From<&TkCircuitProfile> for CircuitProfileRecord {
    fn from(p: &TkCircuitProfile) -> Self {
        Self {
            contract: p.contract.clone(),
            circuit: p.circuit.clone(),
            calls: usize_to_u64(p.calls),
            failures: usize_to_u64(p.failures),
            min_us: p.min_us,
            avg_us: p.avg_us,
            p95_us: p.p95_us,
            max_us: p.max_us,
            avg_public_ops: usize_to_u64(p.avg_public_ops),
            avg_popeq_reads: usize_to_u64(p.avg_popeq_reads),
            avg_private_outputs: usize_to_u64(p.avg_private_outputs),
            avg_emitted_events: usize_to_u64(p.avg_emitted_events),
            avg_compute_time: p.avg_compute_time.to_string(),
            avg_read_time: p.avg_read_time.to_string(),
            avg_bytes_written: p.avg_bytes_written.to_string(),
            avg_bytes_deleted: p.avg_bytes_deleted.to_string(),
            zkir_instructions: p.zkir_instructions.map(usize_to_u64),
            halo2_k: p.halo2_k,
        }
    }
}

/// Receipt and structured per-contract state diffs returned by [`Contract::call_with_diff`].
#[derive(Clone, uniffi::Record)]
pub struct CallWithDiffResult {
    pub receipt: Arc<Receipt>,
    pub diffs: Vec<ContractStateDiffRecord>,
}

/// Inspected ledger fields for one deployed contract (`fields` maps field name to pretty value).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LedgerContractSnapshotRecord {
    pub contract_name: String,
    pub contract_address: String,
    pub fields: HashMap<String, String>,
}

/// Weighted action specification passed to [`Chain::begin_invariants`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InvariantActionSpec {
    pub name: String,
    pub weight: u32,
}

/// Configuration for a stateful invariant fuzzing campaign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InvariantConfigRecord {
    pub runs: u32,
    pub depth: u32,
    pub seed: u64,
    pub max_shrink_steps: u32,
}

/// One recorded action executed during an invariant run or shrunk counterexample.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ActionRecordDto {
    pub step_index: u32,
    pub action_name: String,
    pub detail: String,
    pub reverted: bool,
}

impl From<&TkActionRecord> for ActionRecordDto {
    fn from(r: &TkActionRecord) -> Self {
        Self {
            step_index: usize_to_u32(r.step_index),
            action_name: r.action_name.clone(),
            detail: r.detail.clone(),
            reverted: r.reverted,
        }
    }
}

/// Detailed failure report from a stateful invariant fuzzing campaign.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InvariantFailureDto {
    pub seed: u64,
    pub run_index: u32,
    pub invariant_name: String,
    pub detail: String,
    pub original_sequence: Vec<ActionRecordDto>,
    pub minimal_sequence: Vec<ActionRecordDto>,
    pub state_diffs: Vec<ContractStateDiffRecord>,
}

impl From<&ChainInvariantFailure> for InvariantFailureDto {
    fn from(f: &ChainInvariantFailure) -> Self {
        Self {
            seed: f.seed,
            run_index: usize_to_u32(f.run_index),
            invariant_name: f.invariant_name.clone(),
            detail: f.message.clone(),
            original_sequence: f.original_sequence.iter().map(Into::into).collect(),
            minimal_sequence: f.minimal_sequence.iter().map(Into::into).collect(),
            state_diffs: f.state_diffs.iter().map(Into::into).collect(),
        }
    }
}

/// Summary report returned when an [`InvariantSession`] finishes.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InvariantReportDto {
    pub runs_executed: u32,
    pub steps_executed: u32,
    pub reverts_ignored: u32,
    pub passed: bool,
    pub pretty: String,
    pub failure: Option<InvariantFailureDto>,
}

impl From<&ChainInvariantReport> for InvariantReportDto {
    fn from(r: &ChainInvariantReport) -> Self {
        Self {
            runs_executed: usize_to_u32(r.runs_executed),
            steps_executed: usize_to_u32(r.steps_executed),
            reverts_ignored: usize_to_u32(r.reverts_ignored),
            passed: r.is_ok(),
            pretty: r.pretty(),
            failure: r.failure.as_ref().map(Into::into),
        }
    }
}

/// Next step returned by [`InvariantSession::next_step`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum InvariantStep {
    RunAction {
        action_index: u32,
        action_name: String,
        step_seed: u64,
        step_index: u32,
    },
    CheckInvariant {
        invariant_index: u32,
        invariant_name: String,
    },
    Finished {
        report: InvariantReportDto,
    },
}

impl From<HostInvariantStep> for InvariantStep {
    fn from(step: HostInvariantStep) -> Self {
        match step {
            HostInvariantStep::RunAction {
                action_index,
                action_name,
                step_seed,
                step_index,
            } => Self::RunAction {
                action_index: usize_to_u32(action_index),
                action_name,
                step_seed,
                step_index: usize_to_u32(step_index),
            },
            HostInvariantStep::CheckInvariant {
                invariant_index,
                invariant_name,
            } => Self::CheckInvariant {
                invariant_index: usize_to_u32(invariant_index),
                invariant_name,
            },
            HostInvariantStep::Finished(report) => Self::Finished {
                report: (&report).into(),
            },
        }
    }
}

// =====================================================================
// Artifact object
// =====================================================================

/// A compiled contract loaded from disk or raw bytes.
#[derive(uniffi::Object)]
pub struct Artifact {
    inner: TkArtifact,
}

#[uniffi::export]
impl Artifact {
    pub fn name(&self) -> String {
        self.inner.name().to_owned()
    }

    pub fn contract_dir(&self) -> String {
        self.inner.dir().display().to_string()
    }

    /// Exported circuit names.
    pub fn circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Exported, proof-bearing circuit names.
    pub fn provable_circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Ledger field names in declaration order.
    pub fn ledger_fields(&self) -> Vec<String> {
        self.inner
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    /// Witness names declared by the contract.
    pub fn witnesses(&self) -> Vec<String> {
        self.inner
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this artifact's runtime IR.
    pub fn static_audit(&self) -> StaticAuditReportRecord {
        (&self.inner.static_audit()).into()
    }

    /// Run the static `MP001`–`MP005` privacy auditor and fail with formatted
    /// diagnostics if any warning (`medium`) or error (`high`) finding is present.
    pub fn assert_privacy_clean(&self) -> Result<StaticAuditReportRecord, TestkitError> {
        let report = self.inner.assert_privacy_clean()?;
        Ok((&report).into())
    }
}

// =====================================================================
// Receipt object
// =====================================================================

/// What a circuit call returned and did.
#[derive(uniffi::Object)]
pub struct Receipt {
    inner: CallOutcome,
}

#[uniffi::export]
impl Receipt {
    pub fn result(&self) -> RuntimeValue {
        self.inner.result.clone().into()
    }

    pub fn effects(&self) -> CallEffects {
        (&self.inner.effects).into()
    }

    pub fn events(&self) -> Vec<ContractEvent> {
        self.inner.events.iter().map(Into::into).collect()
    }

    pub fn balance_changes(&self) -> Vec<BalanceChange> {
        self.inner.balance_changes.iter().map(Into::into).collect()
    }

    pub fn calls(&self) -> Vec<CalleeCall> {
        self.inner.calls.iter().map(Into::into).collect()
    }

    pub fn public_data(&self) -> Vec<u8> {
        self.inner.public_data.clone()
    }

    pub fn tx_hash(&self) -> Option<String> {
        self.inner.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    pub fn block_height(&self) -> Option<u64> {
        self.inner.submitted.as_ref().map(|s| s.block_height)
    }

    /// Live ZKIR v3.2 verification reports collected for the root and callee
    /// frames when ZKIR checking is enabled on the chain.
    pub fn zkir_reports(&self) -> Vec<ZkirCheckReportRecord> {
        self.inner.zkir_reports.iter().map(Into::into).collect()
    }

    /// Per-contract structured ledger state diffs produced by this call.
    pub fn state_diffs(&self) -> Vec<ContractStateDiffRecord> {
        self.inner.state_diffs.iter().map(Into::into).collect()
    }

    /// Signed balance delta (decimal `i128` string) for `holder` and
    /// `token` (NIGHT when `None`).
    pub fn balance_change(
        &self,
        holder: HolderRef,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let token = parse_token(token.as_deref())?;
        Ok(self.inner.balance_change(holder, token).to_string())
    }

    /// Whether the call emitted an event with this standard-library kind.
    pub fn emitted_kind(&self, kind: String) -> bool {
        self.inner.emitted(&EventMatch::Kind(kind))
    }

    /// Whether the call emitted an event with this numeric tag.
    pub fn emitted_tag(&self, tag: u32) -> bool {
        self.inner.emitted(&EventMatch::Tag(tag))
    }

    /// Whether `secret` bytes appear in the call's public transcript.
    pub fn exposes_bytes(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        self.inner
            .exposes(&Secret::Bytes(secret))
            .map_err(invalid_arg)
    }

    /// Whether `secret` UTF-8 text appears in the call's public transcript.
    pub fn exposes_string(&self, secret: String) -> Result<bool, TestkitError> {
        self.inner
            .exposes(&Secret::Text(secret))
            .map_err(invalid_arg)
    }

    /// Whether `secret` (decimal `u128`) appears in the call's public transcript.
    pub fn exposes_int(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret: String,
    ) -> Result<bool, TestkitError> {
        let n = parse_u128(&secret, "secret")?;
        self.inner.exposes(&Secret::Integer(n)).map_err(invalid_arg)
    }
}

// =====================================================================
// InvariantSession object — pull-stepper stateful invariant fuzzer
// =====================================================================

/// Pull-stepper stateful invariant fuzzing session over a [`Chain`].
///
/// Snapshot, revert, and failure-diff operations execute internally inside
/// [`Self::next_step`], leaving callers to dispatch [`InvariantStep::RunAction`],
/// [`InvariantStep::CheckInvariant`], and [`InvariantStep::Finished`].
#[derive(uniffi::Object)]
pub struct InvariantSession {
    inner: tokio::sync::Mutex<ChainInvariantSession>,
}

#[uniffi::export(async_runtime = "tokio")]
impl InvariantSession {
    /// Advance the session until the host needs to run an action, check an
    /// invariant, or read the final report.
    pub async fn next_step(&self) -> Result<InvariantStep, TestkitError> {
        let step = self.inner.lock().await.next_step().await?;
        Ok(step.into())
    }

    /// Report the outcome of the most recent [`InvariantStep::RunAction`].
    pub async fn submit_action(&self, ok: bool, detail: String) {
        self.inner.lock().await.submit_action(ok, detail);
    }

    /// Report the outcome of the most recent [`InvariantStep::CheckInvariant`].
    pub async fn submit_invariant(&self, violation: Option<String>) {
        self.inner.lock().await.submit_invariant(violation);
    }

    // ---- Synchronous counterparts (Go, Ruby, sync Python) ----

    pub fn next_step_sync(&self) -> Result<InvariantStep, TestkitError> {
        block_on(self.next_step())
    }

    pub fn submit_action_sync(&self, ok: bool, detail: String) {
        block_on(self.submit_action(ok, detail));
    }

    pub fn submit_invariant_sync(&self, violation: Option<String>) {
        block_on(self.submit_invariant(violation));
    }
}

// =====================================================================
// Chain object — async-first with sync `*_sync` counterparts
// =====================================================================

#[derive(Default)]
struct WitnessSnapshotStore {
    next_id: u64,
    snapshots: HashMap<u64, (ContractId, WitnessSnapshot)>,
}

impl WitnessSnapshotStore {
    fn insert(&mut self, id: ContractId, snap: WitnessSnapshot) -> u64 {
        self.next_id += 1;
        let handle = self.next_id;
        self.snapshots.insert(handle, (id, snap));
        handle
    }

    fn get(&self, id: ContractId, handle: u64) -> Option<WitnessSnapshot> {
        self.snapshots
            .get(&handle)
            .filter(|(owner, _)| *owner == id)
            .map(|(_, snap)| snap.clone())
    }
}

/// An in-process simulator or live network chain.
#[derive(uniffi::Object)]
pub struct Chain {
    project: Arc<Project>,
    inner: Arc<dyn ContractChain>,
    witness_snapshots: Arc<StdMutex<WitnessSnapshotStore>>,
}

fn new_chain(project: Arc<Project>, inner: Arc<dyn ContractChain>) -> Arc<Chain> {
    Arc::new(Chain {
        project,
        inner,
        witness_snapshots: Arc::new(StdMutex::new(WitnessSnapshotStore::default())),
    })
}

impl Drop for Chain {
    fn drop(&mut self) {
        maybe_flush_env_coverage();
        maybe_flush_env_audit();
    }
}

impl Chain {
    async fn deploy_impl(
        &self,
        artifact: TkArtifact,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let account = match options.account.as_deref() {
            Some(name) => self.project.account_on(self.inner.as_ref(), name)?,
            None => self.project.default_account(self.inner.as_ref())?,
        };
        let args = match options.args {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let private_state = match options.private_state {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let witnesses = make_witnesses(witnesses);
        let id = self
            .inner
            .deploy(&artifact, args, witnesses, private_state, &account)
            .await?;
        let address = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address,
            holder,
            account,
            witness_snapshots: Arc::clone(&self.witness_snapshots),
        }))
    }

    async fn join_impl(
        &self,
        artifact: TkArtifact,
        address_hex: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let address = moonproof_testkit::bytes32(&address_hex).map_err(invalid_arg)?;
        let private_state = match private_state {
            Some(v) => into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?,
            None => IrValue::Null,
        };
        let witnesses = make_witnesses(witnesses);
        let id = self
            .inner
            .join(&artifact, address, witnesses, private_state)
            .await?;
        let addr_str = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        let account = self.project.default_account(self.inner.as_ref())?;
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address: addr_str,
            holder,
            account,
            witness_snapshots: Arc::clone(&self.witness_snapshots),
        }))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Chain {
    /// `"simulator"`, or the connected network's name.
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    /// Resolve a named account on this chain.
    pub fn account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Account, TestkitError> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok((&acc).into())
    }

    /// Convenience helper returning [`HolderRef::User`] for a named account.
    pub fn holder_for_account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<HolderRef, TestkitError> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok(HolderRef::User {
            address: hex::encode(acc.user_address()),
        })
    }

    /// Enable or disable live ZKIR v3.2 verification on subsequent calls. Simulator only.
    pub fn set_zkir_check(&self, enabled: bool) -> Result<(), TestkitError> {
        self.inner.set_zkir_check(enabled)?;
        Ok(())
    }

    /// Whether live ZKIR v3.2 verification is currently enabled on this chain.
    pub fn zkir_check_enabled(&self) -> bool {
        self.inner.zkir_check_enabled()
    }

    /// Start a pull-stepper stateful invariant fuzzing session over this chain.
    pub fn begin_invariants(
        &self,
        actions: Vec<InvariantActionSpec>,
        invariant_names: Vec<String>,
        config: InvariantConfigRecord,
    ) -> Arc<InvariantSession> {
        let action_pairs: Vec<(String, u32)> =
            actions.into_iter().map(|a| (a.name, a.weight)).collect();
        let cfg = TkInvariantConfig {
            runs: u32_to_usize(config.runs),
            depth: u32_to_usize(config.depth),
            seed: config.seed,
            max_shrink_steps: u32_to_usize(config.max_shrink_steps),
        };
        let session =
            ChainInvariantSession::new(Arc::clone(&self.inner), action_pairs, invariant_names, cfg);
        Arc::new(InvariantSession {
            inner: tokio::sync::Mutex::new(session),
        })
    }

    // ---- Async API (Swift, Kotlin, C#, Python AsyncChain) ----

    /// Deploy a project contract declared in `moonproof.toml`.
    pub async fn deploy(&self, contract: String) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, DeployOptions::default(), None)
            .await
    }

    /// Deploy a project contract with custom options and/or witnesses.
    pub async fn deploy_with(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, witnesses).await
    }

    /// Deploy a loaded [`Artifact`] with default options.
    pub async fn deploy_artifact(
        &self,
        artifact: Arc<Artifact>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.deploy_impl(artifact.inner.clone(), DeployOptions::default(), None)
            .await
    }

    /// Deploy a loaded [`Artifact`] with custom options and/or witnesses.
    pub async fn deploy_artifact_with(
        &self,
        artifact: Arc<Artifact>,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.deploy_impl(artifact.inner.clone(), options, witnesses)
            .await
    }

    /// Join a deployed project contract at `address` (64-char hex).
    pub async fn join(
        &self,
        contract: String,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, address, None, None).await
    }

    /// Join a deployed project contract at `address` with private state and witnesses.
    pub async fn join_with(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, address, private_state, witnesses)
            .await
    }

    /// Join a deployed contract described by `artifact` at `address`.
    pub async fn join_artifact(
        &self,
        artifact: Arc<Artifact>,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.join_impl(artifact.inner.clone(), address, None, None)
            .await
    }

    /// Join a deployed contract described by `artifact` with private state and witnesses.
    pub async fn join_artifact_with(
        &self,
        artifact: Arc<Artifact>,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        self.join_impl(artifact.inner.clone(), address, private_state, witnesses)
            .await
    }

    /// Add `amount` (decimal `u128`) of `token` (NIGHT when `None`) to `holder`. Simulator only.
    pub async fn fund(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let amount = parse_u128(&amount, "amount")?;
        let token = parse_token(token.as_deref())?;
        self.inner.fund(holder, token, amount).await?;
        Ok(())
    }

    /// Current balance (decimal `u128`) of `holder` for `token` (NIGHT when `None`). Simulator only.
    pub async fn balance(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let token = parse_token(token.as_deref())?;
        let value = self.inner.balance(holder, token).await?;
        Ok(value.to_string())
    }

    /// Block time in seconds since the Unix epoch. Simulator only.
    pub async fn now(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.now().await?)
    }

    /// Advance the chain clock by `seconds`. Simulator only.
    pub async fn advance(&self, seconds: u64) -> Result<(), TestkitError> {
        self.inner.advance(seconds).await?;
        Ok(())
    }

    /// Save a snapshot of the entire chain state. Simulator only.
    pub async fn snapshot(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.snapshot().await?.id())
    }

    /// Revert the chain back to `snapshot_id`. Simulator only.
    pub async fn revert(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        self.inner.revert(TkSnapshot::from_id(snapshot_id)).await?;
        Ok(())
    }

    /// Start an atomic batch of calls.
    pub async fn begin_batch(&self) -> Result<u64, TestkitError> {
        Ok(self.inner.begin_batch().await?.id())
    }

    /// Commit an open batch.
    pub async fn commit_batch(&self, batch_id: u64) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self.inner.commit_batch(TkBatch::from_id(batch_id)).await?;
        Ok(landed.map(Into::into))
    }

    /// Abort an open batch; none of its calls land.
    pub async fn abort_batch(&self, batch_id: u64) -> Result<(), TestkitError> {
        self.inner.abort_batch(TkBatch::from_id(batch_id)).await?;
        Ok(())
    }

    /// Set the chain's block timestamp to `timestamp_secs` seconds since the Unix epoch. Simulator only.
    pub async fn warp(&self, timestamp_secs: u64) -> Result<(), TestkitError> {
        self.inner.warp(timestamp_secs).await?;
        Ok(())
    }

    /// Set `holder`'s exact balance of `token` (NIGHT when `None`) to `amount` (decimal `u128`). Simulator only.
    pub async fn deal(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        let holder: TkHolder = holder.try_into()?;
        let amount = parse_u128(&amount, "amount")?;
        let token = parse_token(token.as_deref())?;
        self.inner.deal(holder, token, amount).await?;
        Ok(())
    }

    /// Override the caller account for the next call only. Simulator only.
    pub async fn prank(&self, account: Account) -> Result<(), TestkitError> {
        let account: TkAccount = account.try_into()?;
        self.inner.prank(account).await?;
        Ok(())
    }

    /// Override the caller account for all subsequent calls until [`Self::stop_prank`]. Simulator only.
    pub async fn start_prank(&self, account: Account) -> Result<(), TestkitError> {
        let account: TkAccount = account.try_into()?;
        self.inner.start_prank(account).await?;
        Ok(())
    }

    /// Clear any active one-shot or persistent caller prank. Simulator only.
    pub async fn stop_prank(&self) -> Result<(), TestkitError> {
        self.inner.stop_prank().await?;
        Ok(())
    }

    /// Compute structured per-contract ledger state diffs since `snapshot_id`. Simulator only.
    pub async fn diff_since(
        &self,
        snapshot_id: u64,
    ) -> Result<Vec<ContractStateDiffRecord>, TestkitError> {
        let diffs = self
            .inner
            .diff_since(TkSnapshot::from_id(snapshot_id))
            .await?;
        Ok(diffs.iter().map(Into::into).collect())
    }

    /// Aggregated 5D circuit execution profile rows across all recorded calls. Simulator only.
    pub async fn profiler_summary(&self) -> Result<Vec<CircuitProfileRecord>, TestkitError> {
        let rows = self.inner.profiler_summary().await?;
        Ok(rows.iter().map(Into::into).collect())
    }

    /// Render the 5D circuit execution profile as a Markdown/ASCII table. Simulator only.
    pub async fn profiler_table(&self) -> Result<String, TestkitError> {
        Ok(self.inner.profiler_table().await?)
    }

    /// Render the 5D circuit execution profile as JSON. Simulator only.
    pub async fn profiler_json(&self) -> Result<String, TestkitError> {
        Ok(self.inner.profiler_json().await?)
    }

    /// Clear all recorded profiler samples. Simulator only.
    pub async fn reset_profiler(&self) -> Result<(), TestkitError> {
        self.inner.reset_profiler().await?;
        Ok(())
    }

    /// Inspect every declared ledger field across every deployed contract on this chain. Simulator only.
    pub async fn inspect_all_ledgers(
        &self,
    ) -> Result<Vec<LedgerContractSnapshotRecord>, TestkitError> {
        let rows = self.inner.inspect_all_ledgers().await?;
        Ok(rows
            .into_iter()
            .map(
                |(contract_name, contract_address, fields)| LedgerContractSnapshotRecord {
                    contract_name,
                    contract_address,
                    fields: fields.into_iter().map(|(k, v)| (k, v.pretty())).collect(),
                },
            )
            .collect())
    }

    // ---- Synchronous counterparts (Go, Ruby, sync Python) ----

    pub fn deploy_sync(&self, contract: String) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy(contract))
    }

    pub fn deploy_with_sync(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_with(contract, options, witnesses))
    }

    pub fn deploy_artifact_sync(
        &self,
        artifact: Arc<Artifact>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_artifact(artifact))
    }

    pub fn deploy_artifact_with_sync(
        &self,
        artifact: Arc<Artifact>,
        options: DeployOptions,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.deploy_artifact_with(artifact, options, witnesses))
    }

    pub fn join_sync(
        &self,
        contract: String,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join(contract, address))
    }

    pub fn join_with_sync(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_with(contract, address, private_state, witnesses))
    }

    pub fn join_artifact_sync(
        &self,
        artifact: Arc<Artifact>,
        address: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_artifact(artifact, address))
    }

    pub fn join_artifact_with_sync(
        &self,
        artifact: Arc<Artifact>,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: Option<Arc<dyn Witnesses>>,
    ) -> Result<Arc<Contract>, TestkitError> {
        block_on(self.join_artifact_with(artifact, address, private_state, witnesses))
    }

    pub fn fund_sync(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        block_on(self.fund(holder, amount, token))
    }

    pub fn balance_sync(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> Result<String, TestkitError> {
        block_on(self.balance(holder, token))
    }

    pub fn now_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.now())
    }

    pub fn advance_sync(&self, seconds: u64) -> Result<(), TestkitError> {
        block_on(self.advance(seconds))
    }

    pub fn snapshot_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.snapshot())
    }

    pub fn revert_sync(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        block_on(self.revert(snapshot_id))
    }

    pub fn begin_batch_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.begin_batch())
    }

    pub fn commit_batch_sync(&self, batch_id: u64) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.commit_batch(batch_id))
    }

    pub fn abort_batch_sync(&self, batch_id: u64) -> Result<(), TestkitError> {
        block_on(self.abort_batch(batch_id))
    }

    pub fn warp_sync(&self, timestamp_secs: u64) -> Result<(), TestkitError> {
        block_on(self.warp(timestamp_secs))
    }

    pub fn deal_sync(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> Result<(), TestkitError> {
        block_on(self.deal(holder, amount, token))
    }

    pub fn prank_sync(&self, account: Account) -> Result<(), TestkitError> {
        block_on(self.prank(account))
    }

    pub fn start_prank_sync(&self, account: Account) -> Result<(), TestkitError> {
        block_on(self.start_prank(account))
    }

    pub fn stop_prank_sync(&self) -> Result<(), TestkitError> {
        block_on(self.stop_prank())
    }

    pub fn diff_since_sync(
        &self,
        snapshot_id: u64,
    ) -> Result<Vec<ContractStateDiffRecord>, TestkitError> {
        block_on(self.diff_since(snapshot_id))
    }

    pub fn profiler_summary_sync(&self) -> Result<Vec<CircuitProfileRecord>, TestkitError> {
        block_on(self.profiler_summary())
    }

    pub fn profiler_table_sync(&self) -> Result<String, TestkitError> {
        block_on(self.profiler_table())
    }

    pub fn profiler_json_sync(&self) -> Result<String, TestkitError> {
        block_on(self.profiler_json())
    }

    pub fn reset_profiler_sync(&self) -> Result<(), TestkitError> {
        block_on(self.reset_profiler())
    }

    pub fn inspect_all_ledgers_sync(
        &self,
    ) -> Result<Vec<LedgerContractSnapshotRecord>, TestkitError> {
        block_on(self.inspect_all_ledgers())
    }
}

// =====================================================================
// Contract object — zero-lock metadata + async/sync circuit operations
// =====================================================================

/// A contract deployed or joined on a [`Chain`], calling its circuits as
/// one [`Account`].
#[derive(uniffi::Object)]
pub struct Contract {
    project: Arc<Project>,
    chain: Arc<dyn ContractChain>,
    id: ContractId,
    name: String,
    address: String,
    holder: HolderRef,
    account: TkAccount,
    witness_snapshots: Arc<StdMutex<WitnessSnapshotStore>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl Contract {
    /// Contract name (zero-lock O(1)).
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Hex-encoded 32-byte contract address (zero-lock O(1)).
    pub fn address(&self) -> String {
        self.address.clone()
    }

    /// This contract as a [`HolderRef::Contract`] (zero-lock O(1)).
    pub fn holder(&self) -> HolderRef {
        self.holder.clone()
    }

    /// The account circuits are currently called as (zero-lock O(1)).
    pub fn account(&self) -> Account {
        (&self.account).into()
    }

    /// Return a handle to the same deployed contract that calls as `name`.
    pub fn as_account(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Arc<Contract>, TestkitError> {
        let account = self.project.account_on(self.chain.as_ref(), &name)?;
        Ok(Arc::new(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.chain),
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            holder: self.holder.clone(),
            account,
            witness_snapshots: Arc::clone(&self.witness_snapshots),
        }))
    }

    // ---- Async API ----

    /// Call `circuit` with `args` and return the circuit's result value.
    pub async fn call(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, TestkitError> {
        let receipt = self.tx(circuit, args).await?;
        Ok(receipt.result())
    }

    /// Call `circuit` with `args` and return the full [`Receipt`].
    pub async fn tx(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let outcome = self
            .chain
            .call(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Generate an unbalanced, ZK-proven transaction (`ProvenTx` tagged bytes)
    /// for `circuit` without balancing DUST fees or submitting to the node.
    pub async fn prove(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Vec<u8>, TestkitError> {
        let ir_args = pack_args(args)?;
        let bytes = self
            .chain
            .prove_unbalanced(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(bytes)
    }

    /// Call `circuit` within an open batch (`Chain::begin_batch`).
    pub async fn call_in_batch(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        let ir_args = pack_args(args)?;
        let batch = TkBatch::from_id(batch_id);
        let outcome = self
            .chain
            .call_in(&batch, self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Arc::new(Receipt { inner: outcome }))
    }

    /// Read a single ledger field by name.
    pub async fn read(&self, field: String) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.read(self.id, &field).await?;
        Ok(value.into())
    }

    /// Read all ledger fields as a `RuntimeValue::Object`.
    pub async fn state(&self) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.ledger(self.id).await?;
        Ok(value.into())
    }

    /// Read the contract handle's current private state.
    pub async fn private_state(&self) -> Result<RuntimeValue, TestkitError> {
        let value = self.chain.private_state(self.id).await?;
        Ok(value.into())
    }

    /// Serialized public ledger state bytes.
    pub async fn public_state(&self) -> Result<Vec<u8>, TestkitError> {
        Ok(self.chain.public_state(self.id).await?)
    }

    /// Token string minted by this contract under the 32-byte `domain_sep`.
    pub async fn minted_token(&self, domain_sep: Vec<u8>) -> Result<String, TestkitError> {
        let sep: [u8; 32] = domain_sep.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "domain_sep must be 32 bytes, got {}",
                domain_sep.len()
            ))
        })?;
        Ok(self.chain.minted_token(self.id, sep).await?.to_string())
    }

    /// Merkle path to `leaf` in Merkle-tree ledger field `field`.
    pub async fn merkle_path(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>, TestkitError> {
        let ir_leaf = into_ir_value(leaf).map_err(|e| invalid_arg(e.to_string()))?;
        let path = self
            .chain
            .merkle_path(self.id, &field, &ir_leaf, index)
            .await?;
        Ok(path.map(Into::into))
    }

    /// Whether `secret` bytes appear in this contract's serialized public state.
    pub async fn exposes_bytes(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Bytes(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` UTF-8 text appears in this contract's serialized public state.
    pub async fn exposes_string(&self, secret: String) -> Result<bool, TestkitError> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Text(secret)).map_err(invalid_arg)
    }

    /// Whether `secret` (decimal `u128`) appears in this contract's serialized public state.
    pub async fn exposes_int(&self, secret: String) -> Result<bool, TestkitError> {
        let n = parse_u128(&secret, "secret")?;
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Integer(n)).map_err(invalid_arg)
    }

    /// Remove `circuit`'s verifier key as the contract's maintenance authority.
    pub async fn remove_verifier_key(
        &self,
        circuit: String,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self.chain.remove_verifier_key(self.id, &circuit).await?;
        Ok(landed.map(Into::into))
    }

    /// Insert a tagged-serialized verifier key for `circuit`.
    pub async fn insert_verifier_key(
        &self,
        circuit: String,
        verifier_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let landed = self
            .chain
            .insert_verifier_key(self.id, &circuit, &verifier_key)
            .await?;
        Ok(landed.map(Into::into))
    }

    /// Replace the contract's maintenance authority with the 32-byte `signing_key`.
    pub async fn replace_authority(
        &self,
        signing_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        let key: [u8; 32] = signing_key.as_slice().try_into().map_err(|_| {
            invalid_arg(format!(
                "signing_key must be 32 bytes, got {}",
                signing_key.len()
            ))
        })?;
        let landed = self.chain.replace_authority(self.id, key).await?;
        Ok(landed.map(Into::into))
    }

    /// Call `circuit` with `args` and return both the [`Receipt`] and
    /// structured per-contract ledger state diffs. Simulator only.
    pub async fn call_with_diff(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<CallWithDiffResult, TestkitError> {
        let ir_args = pack_args(args)?;
        let (outcome, diffs) = self
            .chain
            .call_with_diff(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(CallWithDiffResult {
            receipt: Arc::new(Receipt { inner: outcome }),
            diffs: diffs.iter().map(Into::into).collect(),
        })
    }

    /// Configure a dynamic constant witness override returning `value` while
    /// preserving private state unchanged. Simulator only.
    pub async fn set_witness(&self, name: String, value: RuntimeValue) -> Result<(), TestkitError> {
        let ir_val = into_ir_value(value).map_err(|e| invalid_arg(e.to_string()))?;
        self.chain.set_witness(self.id, &name, ir_val).await?;
        Ok(())
    }

    /// Configure a dynamic constant witness override returning `value` and
    /// rotating private state to `next_private_state`. Simulator only.
    pub async fn set_witness_with_state(
        &self,
        name: String,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) -> Result<(), TestkitError> {
        let ir_val = into_ir_value(value).map_err(|e| invalid_arg(e.to_string()))?;
        let ir_ps = into_ir_value(next_private_state).map_err(|e| invalid_arg(e.to_string()))?;
        self.chain
            .set_witness_with_state(self.id, &name, ir_val, ir_ps)
            .await?;
        Ok(())
    }

    /// Configure a scripted witness sequence yielding `values` in order across
    /// successive invocations. Simulator only.
    pub async fn set_witness_sequence(
        &self,
        name: String,
        values: Vec<RuntimeValue>,
    ) -> Result<(), TestkitError> {
        let mut ir_vals = Vec::with_capacity(values.len());
        for v in values {
            ir_vals.push(into_ir_value(v).map_err(|e| invalid_arg(e.to_string()))?);
        }
        self.chain
            .set_witness_sequence(self.id, &name, ir_vals)
            .await?;
        Ok(())
    }

    /// Remove any dynamic witness override for `name`. Simulator only.
    pub async fn remove_witness(&self, name: String) -> Result<(), TestkitError> {
        self.chain.remove_witness(self.id, &name).await?;
        Ok(())
    }

    /// Remove all dynamic witness overrides on this contract handle. Simulator only.
    pub async fn clear_witnesses(&self) -> Result<(), TestkitError> {
        self.chain.clear_witnesses(self.id).await?;
        Ok(())
    }

    /// Return all recorded witness invocations on this contract handle in call order. Simulator only.
    pub async fn witness_calls(&self) -> Result<Vec<WitnessCallRecord>, TestkitError> {
        let calls = self.chain.witness_calls(self.id).await?;
        Ok(calls.into_iter().map(Into::into).collect())
    }

    /// Clear the recorded witness invocation log on this contract handle. Simulator only.
    pub async fn clear_witness_log(&self) -> Result<(), TestkitError> {
        self.chain.clear_witness_log(self.id).await?;
        Ok(())
    }

    /// Snapshot dynamic witness overrides, sequence cursors, and call log on
    /// this contract handle, returning an opaque snapshot id. Simulator only.
    pub async fn snapshot_witnesses(&self) -> Result<u64, TestkitError> {
        let snap = self.chain.snapshot_witnesses(self.id).await?;
        let mut store = self
            .witness_snapshots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.insert(self.id, snap))
    }

    /// Restore dynamic witness overrides, sequence cursors, and call log on
    /// this contract handle from `snapshot_id`. Simulator only.
    pub async fn revert_witnesses(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        let snap = {
            let store = self
                .witness_snapshots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store
                .get(self.id, snapshot_id)
                .ok_or(TestkitError::UnknownSnapshot { id: snapshot_id })?
        };
        self.chain.revert_witnesses(self.id, snap).await?;
        Ok(())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract's artifact.
    pub async fn static_audit(&self) -> Result<StaticAuditReportRecord, TestkitError> {
        let report = self.chain.static_audit(self.id).await?;
        Ok((&report).into())
    }

    /// Run the static `MP001`–`MP005` privacy auditor over this contract and fail
    /// if any warning (`medium`) or error (`high`) finding is present.
    pub async fn assert_privacy_clean(&self) -> Result<StaticAuditReportRecord, TestkitError> {
        let report = self.chain.assert_privacy_clean(self.id).await?;
        Ok((&report).into())
    }

    // ---- Synchronous counterparts (Go, Ruby, sync Python) ----

    pub fn call_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<RuntimeValue, TestkitError> {
        block_on(self.call(circuit, args))
    }

    pub fn tx_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        block_on(self.tx(circuit, args))
    }

    pub fn prove_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Vec<u8>, TestkitError> {
        block_on(self.prove(circuit, args))
    }

    pub fn call_in_batch_sync(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<Arc<Receipt>, TestkitError> {
        block_on(self.call_in_batch(batch_id, circuit, args))
    }

    pub fn read_sync(&self, field: String) -> Result<RuntimeValue, TestkitError> {
        block_on(self.read(field))
    }

    pub fn state_sync(&self) -> Result<RuntimeValue, TestkitError> {
        block_on(self.state())
    }

    pub fn private_state_sync(&self) -> Result<RuntimeValue, TestkitError> {
        block_on(self.private_state())
    }

    pub fn public_state_sync(&self) -> Result<Vec<u8>, TestkitError> {
        block_on(self.public_state())
    }

    pub fn minted_token_sync(&self, domain_sep: Vec<u8>) -> Result<String, TestkitError> {
        block_on(self.minted_token(domain_sep))
    }

    pub fn merkle_path_sync(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> Result<Option<RuntimeValue>, TestkitError> {
        block_on(self.merkle_path(field, leaf, index))
    }

    pub fn exposes_bytes_sync(&self, secret: Vec<u8>) -> Result<bool, TestkitError> {
        block_on(self.exposes_bytes(secret))
    }

    pub fn exposes_string_sync(&self, secret: String) -> Result<bool, TestkitError> {
        block_on(self.exposes_string(secret))
    }

    pub fn exposes_int_sync(&self, secret: String) -> Result<bool, TestkitError> {
        block_on(self.exposes_int(secret))
    }

    pub fn remove_verifier_key_sync(
        &self,
        circuit: String,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.remove_verifier_key(circuit))
    }

    pub fn insert_verifier_key_sync(
        &self,
        circuit: String,
        verifier_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.insert_verifier_key(circuit, verifier_key))
    }

    pub fn replace_authority_sync(
        &self,
        signing_key: Vec<u8>,
    ) -> Result<Option<LandedTx>, TestkitError> {
        block_on(self.replace_authority(signing_key))
    }

    pub fn call_with_diff_sync(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> Result<CallWithDiffResult, TestkitError> {
        block_on(self.call_with_diff(circuit, args))
    }

    pub fn set_witness_sync(&self, name: String, value: RuntimeValue) -> Result<(), TestkitError> {
        block_on(self.set_witness(name, value))
    }

    pub fn set_witness_with_state_sync(
        &self,
        name: String,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) -> Result<(), TestkitError> {
        block_on(self.set_witness_with_state(name, value, next_private_state))
    }

    pub fn set_witness_sequence_sync(
        &self,
        name: String,
        values: Vec<RuntimeValue>,
    ) -> Result<(), TestkitError> {
        block_on(self.set_witness_sequence(name, values))
    }

    pub fn remove_witness_sync(&self, name: String) -> Result<(), TestkitError> {
        block_on(self.remove_witness(name))
    }

    pub fn clear_witnesses_sync(&self) -> Result<(), TestkitError> {
        block_on(self.clear_witnesses())
    }

    pub fn witness_calls_sync(&self) -> Result<Vec<WitnessCallRecord>, TestkitError> {
        block_on(self.witness_calls())
    }

    pub fn clear_witness_log_sync(&self) -> Result<(), TestkitError> {
        block_on(self.clear_witness_log())
    }

    pub fn snapshot_witnesses_sync(&self) -> Result<u64, TestkitError> {
        block_on(self.snapshot_witnesses())
    }

    pub fn revert_witnesses_sync(&self, snapshot_id: u64) -> Result<(), TestkitError> {
        block_on(self.revert_witnesses(snapshot_id))
    }

    pub fn static_audit_sync(&self) -> Result<StaticAuditReportRecord, TestkitError> {
        block_on(self.static_audit())
    }

    pub fn assert_privacy_clean_sync(&self) -> Result<StaticAuditReportRecord, TestkitError> {
        block_on(self.assert_privacy_clean())
    }
}

// =====================================================================
// Free functions
// =====================================================================

fn build_project(dir: Option<&Path>) -> Result<Arc<Project>, TestkitError> {
    let project = match dir {
        Some(path) => Project::from_dir(path)?,
        None => Project::from_working_directory()?,
    };
    let project = if coverage_dir_from_env().is_some() {
        project.with_coverage(Arc::clone(process_coverage()))
    } else {
        project
    };
    let project = if audit_dir_from_env().is_some() {
        project.with_audit(Arc::clone(process_audit()))
    } else {
        project
    };
    Ok(Arc::new(project))
}

/// A fresh in-process simulator resolved from the working directory (or
/// `MOONPROOF_PROJECT_ROOT`).
#[uniffi::export]
pub fn simulator() -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(new_chain(project, inner))
}

/// A fresh in-process simulator rooted at `project_root`.
#[uniffi::export]
pub fn simulator_at(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    project_root: String,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(new_chain(project, inner))
}

/// Connect asynchronously to a configured network (`MOONPROOF_NETWORK` /
/// `default_network` when `None`), signing with `wallet`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect(
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(new_chain(project, inner))
}

/// Connect asynchronously using the project at `project_root`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect_at(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(new_chain(project, inner))
}

/// Explicit Midnight network endpoints for programmatic connection without a
/// `moonproof.toml` or on-disk CLI keystore (for mobile, desktop, and server apps).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NetworkEndpointConfig {
    /// GraphQL indexer HTTP URL (e.g. `http://127.0.0.1:8088/api/v4/graphql`).
    pub indexer_uri: String,
    /// Midnight node WebSocket URL (e.g. `ws://127.0.0.1:9944`).
    pub node_ws_url: String,
    /// Midnight network id (`undeployed`, `localdev`, `preview`, `preprod`, ...).
    pub network_id: String,
    /// Optional HTTP proof server URL (`None` proves in-process).
    pub proof_server_url: Option<String>,
    /// BIP39 wallet mnemonic phrase (mutually exclusive with `wallet_seed_hex`).
    pub wallet_mnemonic: Option<String>,
    /// Hex-encoded wallet seed (mutually exclusive with `wallet_mnemonic`).
    pub wallet_seed_hex: Option<String>,
}

impl std::fmt::Debug for NetworkEndpointConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkEndpointConfig")
            .field("indexer_uri", &self.indexer_uri)
            .field("node_ws_url", &self.node_ws_url)
            .field("network_id", &self.network_id)
            .field("proof_server_url", &self.proof_server_url)
            .field(
                "has_wallet",
                &(self.wallet_mnemonic.is_some() || self.wallet_seed_hex.is_some()),
            )
            .finish()
    }
}

/// Connect directly to an explicit Midnight network endpoint using a mnemonic
/// or hex seed without requiring `moonproof.toml` or a local CLI keystore.
#[uniffi::export(async_runtime = "tokio")]
pub async fn connect_endpoint(config: NetworkEndpointConfig) -> Result<Arc<Chain>, TestkitError> {
    let seed = if let Some(phrase) = config
        .wallet_mnemonic
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_mnemonic(phrase).map_err(|e| TestkitError::Config {
            details: format!("invalid wallet mnemonic: {e}"),
        })?
    } else if let Some(seed_hex) = config
        .wallet_seed_hex
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_hex(seed_hex).map_err(|e| TestkitError::Config {
            details: format!("invalid wallet seed hex: {e}"),
        })?
    } else {
        return Err(TestkitError::Config {
            details: "wallet_mnemonic or wallet_seed_hex is required to connect".to_owned(),
        });
    };
    let project = Arc::new(Project::standalone());
    let inner: Arc<dyn ContractChain> = project
        .connect_endpoint(
            config.indexer_uri,
            config.node_ws_url,
            config.network_id,
            config.proof_server_url,
            &seed,
        )
        .await?;
    Ok(new_chain(project, inner))
}

/// Synchronous [`connect_endpoint`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_endpoint_sync(config: NetworkEndpointConfig) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect_endpoint(config))
}

/// Open the chain configured for the current run asynchronously: honors
/// `MOONPROOF_CHAIN` (`"simulator"` or unset -> [`simulator`]; any
/// network name -> [`connect`]).
#[uniffi::export(async_runtime = "tokio")]
pub async fn chain_from_env() -> Result<Arc<Chain>, TestkitError> {
    let chain = std::env::var("MOONPROOF_CHAIN")
        .ok()
        .filter(|v| !v.is_empty());
    match chain.as_deref() {
        None | Some("simulator") => simulator(),
        Some(network) => connect(Some(network.to_owned()), None).await,
    }
}

/// Synchronous [`connect`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_sync(
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect(network, wallet))
}

/// Synchronous [`connect_at`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn connect_at_sync(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> Result<Arc<Chain>, TestkitError> {
    block_on(connect_at(project_root, network, wallet))
}

/// Synchronous [`chain_from_env`] for Go, Ruby, and sync Python.
#[uniffi::export]
pub fn chain_from_env_sync() -> Result<Arc<Chain>, TestkitError> {
    block_on(chain_from_env())
}

/// Load a compiled contract artifact from a `.compact` source, its
/// output directory (`managed/<name>/`), or `contract.mpir`.
#[uniffi::export]
pub fn load_artifact(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    path: String,
) -> Result<Arc<Artifact>, TestkitError> {
    let inner = TkArtifact::load(Path::new(&path))?;
    Ok(Arc::new(Artifact { inner }))
}

/// Construct an [`Artifact`] directly from raw `contract.mpir` bytes
/// and per-circuit verifier keys.
#[uniffi::export]
#[expect(
    clippy::implicit_hasher,
    reason = "UniFFI cannot export a function generic over the hasher"
)]
pub fn artifact_from_bytes(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    runtime_ir: Vec<u8>,
    verifier_keys: HashMap<String, Vec<u8>>,
) -> Result<Arc<Artifact>, TestkitError> {
    let inner = TkArtifact::from_bytes(&name, &runtime_ir, verifier_keys)?;
    Ok(Arc::new(Artifact { inner }))
}

/// NIGHT, the native unshielded token string (64 zero hex digits).
#[uniffi::export]
pub fn night_token() -> String {
    TkToken::NIGHT.to_string()
}

/// Flush accumulated circuit coverage to `dir` (or `MOONPROOF_COVERAGE_OUT`
/// when `None`). No-op if neither is set.
#[uniffi::export]
pub fn flush_coverage(dir: Option<String>) -> Result<(), TestkitError> {
    let target = dir.map(PathBuf::from).or_else(coverage_dir_from_env);
    if let Some(dir) = target {
        process_coverage()
            .write_to(&dir)
            .map_err(|e| TestkitError::Config {
                details: format!("writing circuit coverage to {}: {e}", dir.display()),
            })?;
    }
    Ok(())
}

/// Flush accumulated privacy audit results to `dir` (or `MOONPROOF_AUDIT_OUT`
/// when `None`). No-op if neither is set.
#[uniffi::export]
pub fn flush_audit(dir: Option<String>) -> Result<(), TestkitError> {
    let target = dir.map(PathBuf::from).or_else(audit_dir_from_env);
    if let Some(dir) = target {
        process_audit()
            .write_to(&dir)
            .map_err(|e| TestkitError::Config {
                details: format!("writing privacy audit to {}: {e}", dir.display()),
            })?;
    }
    Ok(())
}

// =====================================================================
// Internal marshaling helpers
// =====================================================================

fn make_witnesses(witnesses: Option<Arc<dyn Witnesses>>) -> moonproof_testkit::Witnesses {
    let w = witnesses.unwrap_or_else(rejecting_witnesses);
    Arc::new(WitnessesAdapter::new(w))
}

fn pack_args(args: Vec<RuntimeValue>) -> Result<IrValue, TestkitError> {
    match args.len() {
        0 => Ok(IrValue::Null),
        1 => {
            let single = args.into_iter().next().expect("len == 1");
            into_ir_value(single).map_err(|e| invalid_arg(e.to_string()))
        }
        _ => {
            let mut out = Vec::with_capacity(args.len());
            for item in args {
                out.push(into_ir_value(item).map_err(|e| invalid_arg(e.to_string()))?);
            }
            Ok(IrValue::Array(out))
        }
    }
}

fn parse_token(token: Option<&str>) -> Result<TkToken, TestkitError> {
    match token {
        None | Some("") => Ok(TkToken::NIGHT),
        Some(s) => s.parse().map_err(invalid_arg),
    }
}

fn parse_u128(text: &str, label: &str) -> Result<u128, TestkitError> {
    text.parse::<u128>()
        .map_err(|e| invalid_arg(format!("{label} `{text}` is not a valid u128: {e}")))
}

fn usize_to_u64(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

fn usize_to_u32(v: usize) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

fn u32_to_usize(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("runtime-ir")
            .join("tests")
            .join("fixtures")
            .join("counter.mpir")
    }

    #[test]
    fn simulator_deploy_call_snapshot_and_batch_round_trip() {
        let ir = std::fs::read(counter_fixture()).expect("read counter.mpir");
        let artifact = artifact_from_bytes("counter".into(), ir, HashMap::new()).expect("artifact");
        assert_eq!(artifact.name(), "counter");
        assert!(artifact.circuits().contains(&"increment".to_owned()));
        assert!(artifact.ledger_fields().contains(&"round".to_owned()));

        let chain = simulator().expect("simulator");
        assert_eq!(chain.kind(), "simulator");

        let counter = chain.deploy_artifact_sync(artifact).expect("deploy");
        assert_eq!(counter.name(), "counter");
        assert_eq!(counter.address().len(), 64);
        assert!(matches!(counter.holder(), HolderRef::Contract { .. }));
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "0".into() }
        );

        let receipt = counter
            .tx_sync("increment".into(), vec![])
            .expect("increment");
        assert_eq!(receipt.tx_hash(), None);
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let snap = chain.snapshot_sync().expect("snapshot");
        let bob_counter = counter.as_account("bob".into()).expect("as bob");
        assert_eq!(bob_counter.account().name, "bob");
        bob_counter
            .call_sync("increment".into(), vec![])
            .expect("bob");
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "2".into() }
        );

        chain.revert_sync(snap).expect("revert");
        assert_eq!(
            counter.read_sync("round".into()).expect("read"),
            RuntimeValue::Int { value: "1".into() }
        );

        let batch = chain.begin_batch_sync().expect("batch");
        counter
            .call_in_batch_sync(batch, "increment".into(), vec![])
            .expect("call in batch");
        assert_eq!(
            counter.read_sync("round".into()).expect("live unchanged"),
            RuntimeValue::Int { value: "1".into() }
        );
        assert!(chain.commit_batch_sync(batch).expect("commit").is_none());
        assert_eq!(
            counter.read_sync("round".into()).expect("committed"),
            RuntimeValue::Int { value: "2".into() }
        );

        let alice_holder = chain.holder_for_account("alice".into()).expect("holder");
        chain
            .fund_sync(alice_holder.clone(), "500".into(), None)
            .expect("fund");
        assert_eq!(
            chain.balance_sync(alice_holder, None).expect("balance"),
            "500"
        );

        let t0 = chain.now_sync().expect("now");
        chain.advance_sync(60).expect("advance");
        assert_eq!(chain.now_sync().expect("now after"), t0 + 60);
    }

    #[test]
    fn night_token_is_sixty_four_zeros() {
        assert_eq!(night_token(), "0".repeat(64));
    }

    #[test]
    fn simulator_cheatcodes_diffs_profiler_zkir_and_audit() {
        let ir = std::fs::read(counter_fixture()).expect("read counter.mpir");
        let artifact = artifact_from_bytes("counter".into(), ir, HashMap::new()).expect("artifact");

        // Static privacy audit on Artifact.
        let audit = artifact.static_audit();
        assert_eq!(audit.contract_name, "counter");
        assert!(audit.clean);
        assert_eq!(audit.findings.len(), 0);
        assert_ne!(audit.pretty, "");
        let clean = artifact.assert_privacy_clean().expect("counter is clean");
        assert!(clean.clean);

        let chain = simulator().expect("simulator");
        assert!(!chain.zkir_check_enabled());
        chain.set_zkir_check(true).expect("enable zkir check");
        assert!(chain.zkir_check_enabled());

        let counter = chain.deploy_artifact_sync(artifact).expect("deploy");

        // Static audit on Contract.
        let contract_audit = counter.static_audit_sync().expect("contract static audit");
        assert!(contract_audit.clean);
        counter
            .assert_privacy_clean_sync()
            .expect("contract privacy clean");

        // Warp and deal.
        chain.warp_sync(2_000_000_000).expect("warp");
        assert_eq!(chain.now_sync().expect("now"), 2_000_000_000);

        let alice_holder = chain.holder_for_account("alice".into()).expect("holder");
        chain
            .deal_sync(alice_holder.clone(), "12345".into(), None)
            .expect("deal");
        assert_eq!(
            chain
                .balance_sync(alice_holder.clone(), None)
                .expect("balance"),
            "12345"
        );
        chain
            .deal_sync(alice_holder.clone(), "77".into(), None)
            .expect("deal overwrite");
        assert_eq!(
            chain.balance_sync(alice_holder, None).expect("balance"),
            "77"
        );

        // Prank / start_prank / stop_prank.
        let bob = chain.account("bob".into()).expect("bob account");
        chain.prank_sync(bob.clone()).expect("prank");
        chain.start_prank_sync(bob).expect("start_prank");
        chain.stop_prank_sync().expect("stop_prank");

        // Snapshot + call_with_diff + Receipt zkir_reports & state_diffs.
        let snap = chain.snapshot_sync().expect("snapshot");
        let call_res = counter
            .call_with_diff_sync("increment".into(), vec![])
            .expect("call_with_diff");
        assert_eq!(call_res.diffs.len(), 1);
        assert_eq!(call_res.diffs[0].contract_name, "counter");
        assert!(!call_res.diffs[0].is_empty);
        assert_eq!(call_res.diffs[0].changes.len(), 1);
        assert_eq!(call_res.diffs[0].changes[0].field, "round");
        assert_eq!(call_res.diffs[0].changes[0].kind, "modified");
        assert_eq!(call_res.diffs[0].changes[0].before.as_deref(), Some("0"));
        assert_eq!(call_res.diffs[0].changes[0].after.as_deref(), Some("1"));
        assert_eq!(call_res.receipt.state_diffs(), call_res.diffs);
        let zkir = call_res.receipt.zkir_reports();
        assert_eq!(zkir.len(), 1);
        assert_eq!(zkir[0].circuit, "increment");
        assert!(zkir[0].instruction_count > 0);
        assert!(zkir[0].halo2_k > 0);

        // diff_since & inspect_all_ledgers.
        let since = chain.diff_since_sync(snap).expect("diff_since");
        assert_eq!(since, call_res.diffs);

        let inspected = chain
            .inspect_all_ledgers_sync()
            .expect("inspect_all_ledgers");
        assert_eq!(inspected.len(), 1);
        assert_eq!(inspected[0].contract_name, "counter");
        assert_eq!(
            inspected[0].fields.get("round").map(String::as_str),
            Some("1")
        );

        // Profiler summary / table / json / reset.
        let summary = chain.profiler_summary_sync().expect("profiler_summary");
        assert_eq!(summary.len(), 1);
        assert_eq!(summary[0].contract, "counter");
        assert_eq!(summary[0].circuit, "increment");
        assert_eq!(summary[0].calls, 1);
        assert_eq!(summary[0].failures, 0);
        let table = chain.profiler_table_sync().expect("profiler_table");
        assert!(table.contains("increment"));
        let json = chain.profiler_json_sync().expect("profiler_json");
        assert!(json.contains("\"increment\""));

        chain.reset_profiler_sync().expect("reset_profiler");
        assert_eq!(
            chain.profiler_summary_sync().expect("empty summary").len(),
            0
        );
    }

    fn leaky_witness_artifact() -> Arc<Artifact> {
        use moonproof_runtime_ir::ir::{
            CircuitBody, Expression, MoonIr, Statement, TypeDescriptor, Witness,
        };

        let mut ir = MoonIr::new_v3("0.36.1", "0.28.0", "0.14.0");
        ir.constructor
            .register_operations
            .push("read_secret".to_owned());
        ir.witnesses.push(Witness {
            name: "secret".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Uint {
                maxval: moonproof_runtime_ir::ir::IntLit::from_u128(1_000),
                alignment_bytes: None,
            },
        });
        ir.add_circuit(CircuitBody {
            name: "read_secret".to_owned(),
            internal_name: "_read_secret".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: false,
            proof: true,
            arguments: Vec::new(),
            result_type: TypeDescriptor::Uint {
                maxval: moonproof_runtime_ir::ir::IntLit::from_u128(1_000),
                alignment_bytes: None,
            },
            body: Statement::Expr {
                value: Expression::Call {
                    function: "secret".to_owned(),
                    function_uniq: None,
                    arguments: Vec::new(),
                },
            },
        });
        let cbor = moonproof_runtime_ir::to_cbor_vec(&ir);
        artifact_from_bytes("leaky".into(), cbor, HashMap::new()).expect("artifact")
    }

    #[test]
    fn dynamic_witnesses_and_snapshots_round_trip() {
        let artifact = leaky_witness_artifact();

        // Static audit catches MP001 direct witness disclosure.
        let report = artifact.static_audit();
        assert!(!report.clean);
        assert!(report.findings.iter().any(|f| f.rule_id == "MP001"));
        assert!(artifact.assert_privacy_clean().is_err());

        let chain = simulator().expect("simulator");
        let contract = chain.deploy_artifact_sync(artifact).expect("deploy");

        // Constant witness override.
        contract
            .set_witness_sync("secret".into(), RuntimeValue::Int { value: "42".into() })
            .expect("set_witness");
        assert_eq!(
            contract
                .call_sync("read_secret".into(), vec![])
                .expect("call"),
            RuntimeValue::Int { value: "42".into() }
        );
        let calls = contract.witness_calls_sync().expect("witness_calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "secret");
        assert_eq!(calls[0].observed, RuntimeValue::Int { value: "42".into() });

        // Snapshot witnesses, mutate to sequence & rotated private state, then revert.
        let wsnap = contract
            .snapshot_witnesses_sync()
            .expect("snapshot_witnesses");

        contract
            .set_witness_with_state_sync(
                "secret".into(),
                RuntimeValue::Int { value: "99".into() },
                RuntimeValue::Str {
                    value: "rotated".into(),
                },
            )
            .expect("set_witness_with_state");
        assert_eq!(
            contract
                .call_sync("read_secret".into(), vec![])
                .expect("call with state"),
            RuntimeValue::Int { value: "99".into() }
        );
        assert_eq!(
            contract.private_state_sync().expect("private_state"),
            RuntimeValue::Str {
                value: "rotated".into(),
            }
        );

        contract
            .set_witness_sequence_sync(
                "secret".into(),
                vec![
                    RuntimeValue::Int { value: "10".into() },
                    RuntimeValue::Int { value: "20".into() },
                ],
            )
            .expect("set_witness_sequence");
        assert_eq!(
            contract
                .call_sync("read_secret".into(), vec![])
                .expect("seq 0"),
            RuntimeValue::Int { value: "10".into() }
        );

        contract
            .revert_witnesses_sync(wsnap)
            .expect("revert_witnesses");
        assert_eq!(
            contract.witness_calls_sync().expect("restored log").len(),
            1
        );
        assert_eq!(
            contract
                .call_sync("read_secret".into(), vec![])
                .expect("restored const"),
            RuntimeValue::Int { value: "42".into() }
        );

        contract.clear_witness_log_sync().expect("clear log");
        assert_eq!(contract.witness_calls_sync().expect("empty log").len(), 0);

        contract
            .remove_witness_sync("secret".into())
            .expect("remove_witness");
        assert!(contract.call_sync("read_secret".into(), vec![]).is_err());

        contract
            .set_witness_sync("secret".into(), RuntimeValue::Int { value: "7".into() })
            .expect("set_witness again");
        contract.clear_witnesses_sync().expect("clear_witnesses");
        assert!(contract.call_sync("read_secret".into(), vec![]).is_err());
    }

    #[test]
    fn pull_stepper_invariant_session_passes_and_shrinks_failures() {
        let ir = std::fs::read(counter_fixture()).expect("read counter.mpir");
        let artifact = artifact_from_bytes("counter".into(), ir, HashMap::new()).expect("artifact");
        let chain = simulator().expect("simulator");
        let counter = chain.deploy_artifact_sync(artifact).expect("deploy");

        // Failing invariant: round must stay <= 2; shrinks down to 3 increments with diff.
        let session = chain.begin_invariants(
            vec![InvariantActionSpec {
                name: "inc".into(),
                weight: 1,
            }],
            vec!["round_le_2".into()],
            InvariantConfigRecord {
                runs: 4,
                depth: 6,
                seed: 42,
                max_shrink_steps: 32,
            },
        );
        let report = loop {
            match session.next_step_sync().expect("next_step") {
                InvariantStep::RunAction { .. } => {
                    match counter.call_sync("increment".into(), vec![]) {
                        Ok(_) => session.submit_action_sync(true, "increment()".into()),
                        Err(e) => session.submit_action_sync(false, e.to_string()),
                    }
                }
                InvariantStep::CheckInvariant { .. } => {
                    let round = match counter.read_sync("round".into()).expect("read round") {
                        RuntimeValue::Int { value } => value.parse::<u64>().unwrap_or(0),
                        other => panic!("unexpected round value: {other:?}"),
                    };
                    if round <= 2 {
                        session.submit_invariant_sync(None);
                    } else {
                        session.submit_invariant_sync(Some(format!("round={round} exceeded 2")));
                    }
                }
                InvariantStep::Finished { report } => break report,
            }
        };

        assert!(!report.passed);
        let failure = report.failure.expect("failure present");
        assert_eq!(failure.invariant_name, "round_le_2");
        assert_eq!(failure.minimal_sequence.len(), 3);
        assert_eq!(failure.state_diffs.len(), 1);
        assert_eq!(failure.state_diffs[0].contract_name, "counter");

        // Chain is always restored to initial snapshot after campaign finishes.
        assert_eq!(
            counter.read_sync("round".into()).expect("restored"),
            RuntimeValue::Int { value: "0".into() }
        );
    }

    #[test]
    fn chain_drop_flushes_privacy_audit_when_env_set() {
        let base =
            std::env::temp_dir().join(format!("moonproof-ffi-audit-test-{}", std::process::id()));
        let out_dir = base.join("drop");
        let explicit_dir = base.join("explicit");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&out_dir).expect("create drop out_dir");
        std::fs::create_dir_all(&explicit_dir).expect("create explicit_dir");

        let prev = std::env::var_os("MOONPROOF_AUDIT_OUT");
        std::env::set_var("MOONPROOF_AUDIT_OUT", &out_dir);

        let result = std::panic::catch_unwind(|| {
            let ir = std::fs::read(counter_fixture()).expect("read counter.mpir");
            let artifact =
                artifact_from_bytes("counter".into(), ir, HashMap::new()).expect("artifact");
            {
                let chain = simulator().expect("simulator");
                let counter = chain.deploy_artifact_sync(artifact).expect("deploy");
                counter.call_sync("increment".into(), vec![]).expect("call");
                // Dropping `chain` here must flush `privacy-audit-<pid>.json`
                // even while `counter` (which holds an Arc to the inner chain)
                // is still alive!
                drop(chain);
                let expected = out_dir.join(format!("privacy-audit-{}.json", std::process::id()));
                assert!(
                    expected.is_file(),
                    "expected Chain::drop to flush {}",
                    expected.display()
                );
                let raw = std::fs::read_to_string(&expected).expect("read flushed audit");
                assert!(
                    raw.contains("calls_audited"),
                    "unexpected audit JSON contents: {raw}"
                );
                drop(counter);
            }
            // Explicit `flush_audit` also succeeds.
            flush_audit(Some(explicit_dir.to_string_lossy().into_owned())).expect("flush_audit");
            let explicit_file =
                explicit_dir.join(format!("privacy-audit-{}.json", std::process::id()));
            assert!(
                explicit_file.is_file(),
                "expected flush_audit to write {}",
                explicit_file.display()
            );
        });

        match prev {
            Some(v) => std::env::set_var("MOONPROOF_AUDIT_OUT", v),
            None => std::env::remove_var("MOONPROOF_AUDIT_OUT"),
        }
        let _ = std::fs::remove_dir_all(&base);
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    }
}
