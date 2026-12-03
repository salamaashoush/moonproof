//! Structured NAPI types and stateful invariant session over
//! `moonproof-testkit`.

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_testkit::{
    ActionRecord as CoreActionRecord, ChainInvariantFailure, ChainInvariantReport,
    ChainInvariantSession, CircuitProfile as CoreCircuitProfile, ContractAuditReport,
    ContractStateDiff as CoreContractStateDiff, FieldChange as CoreFieldChange, HostInvariantStep,
    InvariantConfig as CoreInvariantConfig, Severity, StaticFinding as CoreStaticFinding,
    WitnessCall as CoreWitnessCall, ZkirCheckReport as CoreZkirCheckReport,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use tokio::sync::Mutex;

use crate::runtime_value::RuntimeValue;

fn reason(error: impl std::fmt::Display) -> Error {
    Error::from_reason(error.to_string())
}

fn usize_to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn u64_to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Live ZKIR v3.2 verification report for one executed circuit frame.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct ZkirCheckReport {
    pub circuit: String,
    pub passed: bool,
    pub k: u32,
    pub instruction_count: u32,
    pub public_input_count: u32,
    pub verified_public_ops: u32,
    pub guarded_skipped_ops: u32,
    pub private_transcript_atoms: u32,
    pub error: Option<String>,
}

impl From<&CoreZkirCheckReport> for ZkirCheckReport {
    fn from(report: &CoreZkirCheckReport) -> Self {
        let verified_public_ops = usize_to_u32(report.verified_public_ops);
        Self {
            circuit: report.circuit.clone(),
            passed: true,
            k: report.halo2_k,
            instruction_count: usize_to_u32(report.instruction_count),
            public_input_count: verified_public_ops,
            verified_public_ops,
            guarded_skipped_ops: usize_to_u32(report.guarded_skipped_ops),
            private_transcript_atoms: usize_to_u32(report.private_transcript_atoms),
            error: None,
        }
    }
}

/// One recorded witness invocation captured during contract execution.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct WitnessCallRecord {
    pub name: String,
    pub args: RuntimeValue,
    pub observed: RuntimeValue,
    pub next_private_state: RuntimeValue,
}

impl From<CoreWitnessCall> for WitnessCallRecord {
    fn from(call: CoreWitnessCall) -> Self {
        Self {
            name: call.name,
            args: RuntimeValue(call.args),
            observed: RuntimeValue(call.observed),
            next_private_state: RuntimeValue(call.next_private_state),
        }
    }
}

/// One ledger field delta between two contract states.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct FieldChange {
    pub field: String,
    /// `"added"`, `"removed"`, or `"modified"`.
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl FieldChange {
    fn from_entry(field: &str, change: &CoreFieldChange) -> Self {
        match change {
            CoreFieldChange::Added(val) => Self {
                field: field.to_owned(),
                kind: "added".to_owned(),
                before: None,
                after: Some(val.pretty()),
            },
            CoreFieldChange::Removed(val) => Self {
                field: field.to_owned(),
                kind: "removed".to_owned(),
                before: Some(val.pretty()),
                after: None,
            },
            CoreFieldChange::Modified { before, after } => Self {
                field: field.to_owned(),
                kind: "modified".to_owned(),
                before: Some(before.pretty()),
                after: Some(after.pretty()),
            },
        }
    }
}

/// Structured per-contract ledger state diff.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct ContractStateDiff {
    pub contract_name: String,
    pub contract_address: String,
    pub changes: Vec<FieldChange>,
    pub pretty: String,
    pub is_empty: bool,
}

impl From<&CoreContractStateDiff> for ContractStateDiff {
    fn from(diff: &CoreContractStateDiff) -> Self {
        let changes = diff
            .diff
            .changes
            .iter()
            .map(|(field, change)| FieldChange::from_entry(field, change))
            .collect();
        Self {
            contract_name: diff.contract_name.clone(),
            contract_address: diff.contract_address.clone(),
            changes,
            pretty: diff.pretty(),
            is_empty: diff.is_empty(),
        }
    }
}

/// One static `MP001`–`MP005` privacy or soundness finding.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct StaticFinding {
    pub rule: String,
    pub rule_id: String,
    pub rule_slug: String,
    /// `"high"`, `"medium"`, or `"low"`.
    pub severity: String,
    pub contract: String,
    pub circuit: String,
    pub source: String,
    pub sink: String,
    pub detail: String,
    pub message: String,
    pub remediation: String,
    pub source_file: Option<String>,
}

impl From<&CoreStaticFinding> for StaticFinding {
    fn from(finding: &CoreStaticFinding) -> Self {
        let severity = match finding.severity {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        };
        Self {
            rule: finding.rule_id.clone(),
            rule_id: finding.rule_id.clone(),
            rule_slug: finding.rule.slug().to_owned(),
            severity: severity.to_owned(),
            contract: finding.contract.clone(),
            circuit: finding.circuit.clone(),
            source: finding.source.clone(),
            sink: finding.sink.describe(),
            detail: finding.message.clone(),
            message: finding.message.clone(),
            remediation: finding.remediation.clone(),
            source_file: finding.source_file.clone(),
        }
    }
}

/// Complete static `MP001`–`MP005` privacy audit report for one contract.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct StaticAuditReport {
    pub contract_name: String,
    pub circuits_analyzed: u32,
    pub witnesses_found: Vec<String>,
    pub clean: bool,
    pub findings: Vec<StaticFinding>,
    pub pretty: String,
}

impl From<&ContractAuditReport> for StaticAuditReport {
    fn from(report: &ContractAuditReport) -> Self {
        let pretty = moonproof_contracts::audit::format_human(std::slice::from_ref(report));
        Self {
            contract_name: report.contract.clone(),
            circuits_analyzed: usize_to_u32(report.circuits_analyzed),
            witnesses_found: report.witnesses_found.clone(),
            clean: report.count_at_least(Severity::Medium) == 0,
            findings: report.findings.iter().map(StaticFinding::from).collect(),
            pretty,
        }
    }
}

/// Aggregated 5D execution profile statistics for one `(contract, circuit)` pair.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct CircuitProfile {
    pub contract: String,
    pub circuit: String,
    pub calls: u32,
    pub failures: u32,
    pub min_us: i64,
    pub avg_us: i64,
    pub p95_us: i64,
    pub max_us: i64,
    pub avg_public_ops: u32,
    pub avg_popeq_reads: u32,
    pub avg_private_outputs: u32,
    pub avg_emitted_events: u32,
    pub avg_compute_time: BigInt,
    pub avg_read_time: BigInt,
    pub avg_bytes_written: BigInt,
    pub avg_bytes_deleted: BigInt,
    pub zkir_instructions: Option<u32>,
    pub halo2_k: Option<u32>,
}

impl From<CoreCircuitProfile> for CircuitProfile {
    fn from(profile: CoreCircuitProfile) -> Self {
        Self {
            contract: profile.contract,
            circuit: profile.circuit,
            calls: usize_to_u32(profile.calls),
            failures: usize_to_u32(profile.failures),
            min_us: u64_to_i64(profile.min_us),
            avg_us: u64_to_i64(profile.avg_us),
            p95_us: u64_to_i64(profile.p95_us),
            max_us: u64_to_i64(profile.max_us),
            avg_public_ops: usize_to_u32(profile.avg_public_ops),
            avg_popeq_reads: usize_to_u32(profile.avg_popeq_reads),
            avg_private_outputs: usize_to_u32(profile.avg_private_outputs),
            avg_emitted_events: usize_to_u32(profile.avg_emitted_events),
            avg_compute_time: BigInt::from(profile.avg_compute_time),
            avg_read_time: BigInt::from(profile.avg_read_time),
            avg_bytes_written: BigInt::from(profile.avg_bytes_written),
            avg_bytes_deleted: BigInt::from(profile.avg_bytes_deleted),
            zkir_instructions: profile.zkir_instructions.map(usize_to_u32),
            halo2_k: profile.halo2_k,
        }
    }
}

/// Inspected ledger snapshot for one deployed contract.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct InspectedContractLedger {
    pub contract_name: String,
    pub contract_address: String,
    pub fields: HashMap<String, String>,
}

/// Weighted action specification passed to `chain.beginInvariants(...)`.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct InvariantActionSpec {
    pub name: String,
    pub weight: u32,
}

/// Configuration for a stateful invariant fuzzing campaign.
#[napi(object)]
pub struct InvariantConfig {
    pub runs: Option<u32>,
    pub depth: Option<u32>,
    pub seed: Option<Either<BigInt, f64>>,
    pub shrink_budget: Option<u32>,
    pub max_shrink_steps: Option<u32>,
    pub fail_fast: Option<bool>,
}

impl InvariantConfig {
    pub(crate) fn into_core(self) -> Result<CoreInvariantConfig> {
        let mut cfg = CoreInvariantConfig::default();
        if let Some(runs) = self.runs {
            cfg = cfg.runs(runs as usize);
        }
        if let Some(depth) = self.depth {
            cfg = cfg.depth(depth as usize);
        }
        if let Some(seed) = self.seed {
            let value = match seed {
                Either::A(big) => {
                    let (negative, val, lossless) = big.get_u64();
                    if negative || !lossless {
                        return Err(Error::from_reason(
                            "invariant `seed` must be a non-negative 64-bit integer",
                        ));
                    }
                    val
                }
                Either::B(num) => {
                    let whole = crate::shared::whole(num).map_err(Error::from_reason)?;
                    u64::try_from(whole).map_err(|_| {
                        Error::from_reason("invariant `seed` must be a non-negative 64-bit integer")
                    })?
                }
            };
            cfg = cfg.seed(value);
        }
        if let Some(budget) = self.shrink_budget.or(self.max_shrink_steps) {
            cfg = cfg.max_shrink_steps(budget as usize);
        }
        let _ = self.fail_fast;
        Ok(cfg)
    }
}

/// One executed action recorded inside an invariant run or shrunk counterexample.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct ActionRecord {
    pub step_index: u32,
    pub action_name: String,
    pub detail: String,
    pub reverted: bool,
}

impl From<&CoreActionRecord> for ActionRecord {
    fn from(record: &CoreActionRecord) -> Self {
        Self {
            step_index: usize_to_u32(record.step_index),
            action_name: record.action_name.clone(),
            detail: record.detail.clone(),
            reverted: record.reverted,
        }
    }
}

/// Detailed failure report from a stateful invariant fuzzing campaign.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct InvariantFailure {
    pub seed: BigInt,
    pub run_index: u32,
    pub invariant_name: String,
    pub message: String,
    pub original_sequence: Vec<ActionRecord>,
    pub minimal_sequence: Vec<ActionRecord>,
    pub state_diffs: Vec<ContractStateDiff>,
}

impl From<&ChainInvariantFailure> for InvariantFailure {
    fn from(failure: &ChainInvariantFailure) -> Self {
        Self {
            seed: BigInt::from(failure.seed),
            run_index: usize_to_u32(failure.run_index),
            invariant_name: failure.invariant_name.clone(),
            message: failure.message.clone(),
            original_sequence: failure
                .original_sequence
                .iter()
                .map(ActionRecord::from)
                .collect(),
            minimal_sequence: failure
                .minimal_sequence
                .iter()
                .map(ActionRecord::from)
                .collect(),
            state_diffs: failure
                .state_diffs
                .iter()
                .map(ContractStateDiff::from)
                .collect(),
        }
    }
}

/// Summary report returned when a stateful invariant campaign finishes.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct InvariantReport {
    pub runs_executed: u32,
    pub steps_executed: u32,
    pub reverts_ignored: u32,
    pub passed: bool,
    pub pretty: String,
    pub failure: Option<InvariantFailure>,
}

impl From<&ChainInvariantReport> for InvariantReport {
    fn from(report: &ChainInvariantReport) -> Self {
        Self {
            runs_executed: usize_to_u32(report.runs_executed),
            steps_executed: usize_to_u32(report.steps_executed),
            reverts_ignored: usize_to_u32(report.reverts_ignored),
            passed: report.is_ok(),
            pretty: report.pretty(),
            failure: report.failure.as_ref().map(InvariantFailure::from),
        }
    }
}

/// Next step returned by `InvariantSession.nextStep()`.
#[napi(object)]
#[derive(Debug, Clone)]
pub struct InvariantStep {
    /// `"runAction"`, `"checkInvariant"`, or `"finished"`.
    pub kind: String,
    pub action_index: Option<u32>,
    pub action_name: Option<String>,
    pub step_seed: Option<BigInt>,
    pub step_index: Option<u32>,
    pub invariant_index: Option<u32>,
    pub invariant_name: Option<String>,
    pub report: Option<InvariantReport>,
}

impl From<HostInvariantStep> for InvariantStep {
    fn from(step: HostInvariantStep) -> Self {
        match step {
            HostInvariantStep::RunAction {
                action_index,
                action_name,
                step_seed,
                step_index,
            } => Self {
                kind: "runAction".to_owned(),
                action_index: Some(usize_to_u32(action_index)),
                action_name: Some(action_name),
                step_seed: Some(BigInt::from(step_seed)),
                step_index: Some(usize_to_u32(step_index)),
                invariant_index: None,
                invariant_name: None,
                report: None,
            },
            HostInvariantStep::CheckInvariant {
                invariant_index,
                invariant_name,
            } => Self {
                kind: "checkInvariant".to_owned(),
                action_index: None,
                action_name: None,
                step_seed: None,
                step_index: None,
                invariant_index: Some(usize_to_u32(invariant_index)),
                invariant_name: Some(invariant_name),
                report: None,
            },
            HostInvariantStep::Finished(report) => Self {
                kind: "finished".to_owned(),
                action_index: None,
                action_name: None,
                step_seed: None,
                step_index: None,
                invariant_index: None,
                invariant_name: None,
                report: Some(InvariantReport::from(&report)),
            },
        }
    }
}

/// Pull-stepper session driving a stateful invariant fuzzing campaign over a
/// `Chain`.
#[napi]
pub struct InvariantSession {
    inner: Arc<Mutex<ChainInvariantSession>>,
}

impl InvariantSession {
    pub(crate) fn new(session: ChainInvariantSession) -> Self {
        Self {
            inner: Arc::new(Mutex::new(session)),
        }
    }
}

#[napi]
impl InvariantSession {
    /// Advance the campaign to the next action, invariant check, or final
    /// report.
    #[napi]
    pub async fn next_step(&self) -> Result<InvariantStep> {
        let mut guard = self.inner.lock().await;
        let step = guard.next_step().await.map_err(reason)?;
        Ok(InvariantStep::from(step))
    }

    /// Report the outcome of the most recent `"runAction"` step.
    #[napi]
    pub async fn submit_action(&self, ok: bool, detail: String) -> Result<()> {
        let mut guard = self.inner.lock().await;
        guard.submit_action(ok, detail);
        Ok(())
    }

    /// Report the outcome of the most recent `"checkInvariant"` step.
    #[napi]
    pub async fn submit_invariant(&self, violation: Option<String>) -> Result<()> {
        let mut guard = self.inner.lock().await;
        guard.submit_invariant(violation);
        Ok(())
    }
}
