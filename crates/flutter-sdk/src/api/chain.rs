#![allow(clippy::needless_pass_by_value)]

//! Unified `Chain` / `Contract` / `Artifact` / `Receipt` / `Account`
//! surface for Flutter & Dart applications and tests.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use flutter_rust_bridge::frb;
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime_ir::RuntimeValue as IrValue;
use moonproof_testkit::expect::Secret;
use moonproof_testkit::{
    Account as TkAccount, ActionRecord as TkActionRecord, Artifact as TkArtifact,
    BalanceChange as TkBalanceChange, Batch as TkBatch, CallEffects as TkCallEffects, CallOutcome,
    ChainInvariantFailure as TkChainInvariantFailure,
    ChainInvariantReport as TkChainInvariantReport, ChainInvariantSession,
    CircuitProfile as TkCircuitProfile, ContractAuditReport as TkContractAuditReport,
    ContractChain, ContractId, ContractStateDiff as TkContractStateDiff, Coverage,
    Event as TkEvent, FieldChange as TkFieldChange, Holder as TkHolder, HostInvariantStep,
    InvariantConfig as TkInvariantConfig, LedgerValue as TkLedgerValue, Project,
    Severity as TkSeverity, Snapshot as TkSnapshot, StaticFinding as TkStaticFinding, Submitted,
    Token as TkToken, WitnessCall as TkWitnessCall, WitnessSnapshot as TkWitnessSnapshot,
    ZkirCheckReport as TkZkirCheckReport,
};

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

fn build_project(dir: Option<&Path>) -> anyhow::Result<Arc<Project>> {
    let project = match dir {
        Some(path) => Project::from_dir(path)?,
        None => Project::from_working_directory()?,
    };
    let project = if coverage_dir_from_env().is_some() {
        project.with_coverage(Arc::clone(process_coverage()))
    } else {
        project
    };
    Ok(Arc::new(project))
}

/// Canonical NIGHT token type string (64 zero hex digits).
#[frb(sync)]
pub fn night_token() -> String {
    TkToken::NIGHT.to_string()
}

/// Flush accumulated circuit coverage to `dir` (or `MOONPROOF_COVERAGE_OUT`).
#[frb(sync)]
pub fn flush_coverage(dir: Option<String>) -> anyhow::Result<()> {
    let target = dir
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(coverage_dir_from_env);
    if let Some(path) = target {
        process_coverage().write_to(&path)?;
    }
    Ok(())
}

// ===========================================================================
// RuntimeValue — Dart-friendly value representation
// ===========================================================================

/// Runtime value crossing the Dart/Rust boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeValue {
    Null,
    Bool {
        value: bool,
    },
    /// Arbitrary-width integer encoded in decimal (preserves full 128-bit range).
    Int {
        value: String,
    },
    Bytes {
        value: Vec<u8>,
    },
    Str {
        value: String,
    },
    Array {
        items: Vec<RuntimeValue>,
    },
    Object {
        entries: Vec<RuntimeValueEntry>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeValueEntry {
    pub key: String,
    pub value: RuntimeValue,
}

impl From<IrValue> for RuntimeValue {
    fn from(v: IrValue) -> Self {
        match v {
            IrValue::Null => Self::Null,
            IrValue::Bool(value) => Self::Bool { value },
            IrValue::Int(i) => Self::Int {
                value: i.to_string(),
            },
            IrValue::Bytes(value) => Self::Bytes { value },
            IrValue::String(value) => Self::Str { value },
            IrValue::Array(items) => Self::Array {
                items: items.into_iter().map(Into::into).collect(),
            },
            IrValue::Object(map) => Self::Object {
                entries: map
                    .into_iter()
                    .map(|(key, value)| RuntimeValueEntry {
                        key,
                        value: value.into(),
                    })
                    .collect(),
            },
        }
    }
}

fn into_ir_value(v: RuntimeValue) -> anyhow::Result<IrValue> {
    Ok(match v {
        RuntimeValue::Null => IrValue::Null,
        RuntimeValue::Bool { value } => IrValue::Bool(value),
        RuntimeValue::Int { value } => {
            let n = value
                .parse::<i128>()
                .map_err(|e| anyhow::anyhow!("invalid integer `{value}`: {e}"))?;
            IrValue::Int(n)
        }
        RuntimeValue::Bytes { value } => IrValue::Bytes(value),
        RuntimeValue::Str { value } => IrValue::String(value),
        RuntimeValue::Array { items } => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(into_ir_value(item)?);
            }
            IrValue::Array(out)
        }
        RuntimeValue::Object { entries } => {
            let mut out = BTreeMap::new();
            for entry in entries {
                out.insert(entry.key, into_ir_value(entry.value)?);
            }
            IrValue::Object(out)
        }
    })
}

fn pack_args(args: Vec<RuntimeValue>) -> anyhow::Result<IrValue> {
    match args.len() {
        0 => Ok(IrValue::Null),
        1 => into_ir_value(args.into_iter().next().expect("len == 1")),
        _ => {
            let mut out = Vec::with_capacity(args.len());
            for item in args {
                out.push(into_ir_value(item)?);
            }
            Ok(IrValue::Array(out))
        }
    }
}

// ===========================================================================
// Value records
// ===========================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub coin_public_key_hex: String,
    pub user_address_hex: String,
}

impl From<&TkAccount> for Account {
    fn from(a: &TkAccount) -> Self {
        Self {
            name: a.name().to_owned(),
            coin_public_key_hex: hex::encode(a.coin_public_key().0),
            user_address_hex: hex::encode(a.user_address()),
        }
    }
}

impl Account {
    fn to_tk(&self) -> anyhow::Result<TkAccount> {
        let user_address = moonproof_testkit::bytes32(&self.user_address_hex)
            .map_err(|e| anyhow::anyhow!("invalid user_address_hex: {e}"))?;
        let coin_pk = moonproof_testkit::bytes32(&self.coin_public_key_hex)
            .map_err(|e| anyhow::anyhow!("invalid coin_public_key_hex: {e}"))?;
        Ok(TkAccount::from_public(
            &self.name,
            &self.user_address_hex,
            user_address,
            CoinPublicKey(coin_pk),
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HolderRef {
    User { address: String },
    Contract { address: String },
}

impl HolderRef {
    fn to_tk(&self) -> anyhow::Result<TkHolder> {
        match self {
            Self::User { address } => Ok(TkHolder::User(
                moonproof_testkit::bytes32(address).map_err(|e| anyhow::anyhow!("{e}"))?,
            )),
            Self::Contract { address } => Ok(TkHolder::Contract(
                moonproof_testkit::bytes32(address).map_err(|e| anyhow::anyhow!("{e}"))?,
            )),
        }
    }
}

impl From<TkHolder> for HolderRef {
    fn from(h: TkHolder) -> Self {
        match h {
            TkHolder::User(bytes) => Self::User {
                address: hex::encode(bytes),
            },
            TkHolder::Contract(bytes) => Self::Contract {
                address: hex::encode(bytes),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceChange {
    pub holder: HolderRef,
    pub token: String,
    pub delta: String,
}

impl From<&TkBalanceChange> for BalanceChange {
    fn from(b: &TkBalanceChange) -> Self {
        Self {
            holder: b.holder.into(),
            token: b.token.to_string(),
            delta: b.delta.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallEffects {
    pub claimed_nullifiers: Vec<Vec<u8>>,
    pub claimed_shielded_receives: Vec<Vec<u8>>,
    pub claimed_shielded_spends: Vec<Vec<u8>>,
    pub claimed_contract_calls: usize,
    pub claimed_unshielded_spends: usize,
    pub minted_shielded: usize,
    pub minted_unshielded: usize,
}

impl From<&TkCallEffects> for CallEffects {
    fn from(e: &TkCallEffects) -> Self {
        Self {
            claimed_nullifiers: e.claimed_nullifiers.iter().map(|b| b.to_vec()).collect(),
            claimed_shielded_receives: e
                .claimed_shielded_receives
                .iter()
                .map(|b| b.to_vec())
                .collect(),
            claimed_shielded_spends: e
                .claimed_shielded_spends
                .iter()
                .map(|b| b.to_vec())
                .collect(),
            claimed_contract_calls: e.claimed_contract_calls.len(),
            claimed_unshielded_spends: e.claimed_unshielded_spends.len(),
            minted_shielded: e.shielded_mints.len(),
            minted_unshielded: e.unshielded_mints.len(),
        }
    }
}

fn usize_to_u32(v: usize) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

fn usize_to_u64(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// Summary of a live ZKIR v3.2 circuit transcript verification pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZkirCheckReportDto {
    pub circuit: String,
    pub passed: bool,
    pub k: u32,
    pub instruction_count: u64,
    pub public_input_count: u64,
    pub guarded_skipped_ops: u64,
    pub private_transcript_atoms: u64,
    pub error: Option<String>,
}

impl From<&TkZkirCheckReport> for ZkirCheckReportDto {
    fn from(r: &TkZkirCheckReport) -> Self {
        Self {
            circuit: r.circuit.clone(),
            passed: true,
            k: r.halo2_k,
            instruction_count: usize_to_u64(r.instruction_count),
            public_input_count: usize_to_u64(r.verified_public_ops),
            guarded_skipped_ops: usize_to_u64(r.guarded_skipped_ops),
            private_transcript_atoms: usize_to_u64(r.private_transcript_atoms),
            error: None,
        }
    }
}

/// A recorded witness invocation observed during contract execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WitnessCallDto {
    pub name: String,
    pub args: RuntimeValue,
    pub observed: RuntimeValue,
    pub next_private_state: RuntimeValue,
}

impl From<&TkWitnessCall> for WitnessCallDto {
    fn from(w: &TkWitnessCall) -> Self {
        Self {
            name: w.name.clone(),
            args: w.args.clone().into(),
            observed: w.observed.clone().into(),
            next_private_state: w.next_private_state.clone().into(),
        }
    }
}

/// A single ledger field delta between two chain states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldChangeDto {
    pub field: String,
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Structured per-contract ledger state diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractStateDiffDto {
    pub contract_name: String,
    pub contract_address: String,
    pub changes: Vec<FieldChangeDto>,
    pub pretty: String,
    pub is_empty: bool,
}

impl From<&TkContractStateDiff> for ContractStateDiffDto {
    fn from(d: &TkContractStateDiff) -> Self {
        let changes = d
            .diff
            .changes
            .iter()
            .map(|(field, change)| match change {
                TkFieldChange::Added(val) => FieldChangeDto {
                    field: field.clone(),
                    kind: "added".to_owned(),
                    before: None,
                    after: Some(val.pretty()),
                },
                TkFieldChange::Removed(val) => FieldChangeDto {
                    field: field.clone(),
                    kind: "removed".to_owned(),
                    before: Some(val.pretty()),
                    after: None,
                },
                TkFieldChange::Modified { before, after } => FieldChangeDto {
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

/// A single static privacy or soundness audit finding (`MP001`–`MP005`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticFindingDto {
    pub rule: String,
    pub rule_slug: String,
    pub severity: String,
    pub contract: String,
    pub circuit: String,
    pub source: String,
    pub sink: String,
    pub detail: String,
    pub remediation: String,
}

impl From<&TkStaticFinding> for StaticFindingDto {
    fn from(f: &TkStaticFinding) -> Self {
        Self {
            rule: f.rule_id.clone(),
            rule_slug: f.rule.slug().to_owned(),
            severity: f.severity.as_str().to_owned(),
            contract: f.contract.clone(),
            circuit: f.circuit.clone(),
            source: f.source.clone(),
            sink: f.sink.describe(),
            detail: f.message.clone(),
            remediation: f.remediation.clone(),
        }
    }
}

fn format_audit_report(report: &TkContractAuditReport) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let high = report
        .findings
        .iter()
        .filter(|f| f.severity == TkSeverity::High)
        .count();
    let medium = report
        .findings
        .iter()
        .filter(|f| f.severity == TkSeverity::Medium)
        .count();
    let low = report
        .findings
        .iter()
        .filter(|f| f.severity == TkSeverity::Low)
        .count();

    let _ = writeln!(
        out,
        "Static privacy audit: 1 contract(s), {} exported circuit(s), {} finding(s) ({high} high, {medium} medium, {low} low)",
        report.circuits_analyzed,
        report.findings.len(),
    );

    if report.findings.is_empty() {
        let _ = writeln!(
            out,
            "  [PASS] {} ({} circuit(s), {} witness(es))",
            report.contract,
            report.circuits_analyzed,
            report.witnesses_found.len()
        );
        return out;
    }

    let _ = writeln!(
        out,
        "\n  {} ({} finding(s)):",
        report.contract,
        report.findings.len()
    );
    for f in &report.findings {
        let _ = writeln!(
            out,
            "    [{:<6}] {} ({}) {}.{}",
            f.severity.as_str().to_ascii_uppercase(),
            f.rule_id,
            f.rule.slug(),
            f.contract,
            f.circuit
        );
        match (f.source_file.as_deref(), f.span.as_ref()) {
            (Some(file), Some(span)) => {
                let _ = writeln!(
                    out,
                    "             at {file}:{}:{}",
                    span.start_line, span.start_col
                );
            }
            (Some(file), None) => {
                let _ = writeln!(out, "             at {file}");
            }
            (None, Some(span)) => {
                let _ = writeln!(
                    out,
                    "             at line {}:{}",
                    span.start_line, span.start_col
                );
            }
            (None, None) => {}
        }
        let _ = writeln!(out, "             {}", f.message);
        let _ = writeln!(out, "             fix: {}", f.remediation);
    }
    out
}

/// Complete static privacy audit report for a contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticAuditReportDto {
    pub contract_name: String,
    pub circuits_analyzed: u32,
    pub witnesses_found: Vec<String>,
    pub clean: bool,
    pub findings: Vec<StaticFindingDto>,
    pub pretty: String,
}

impl From<&TkContractAuditReport> for StaticAuditReportDto {
    fn from(r: &TkContractAuditReport) -> Self {
        Self {
            contract_name: r.contract.clone(),
            circuits_analyzed: usize_to_u32(r.circuits_analyzed),
            witnesses_found: r.witnesses_found.clone(),
            clean: r.count_at_least(TkSeverity::Medium) == 0,
            findings: r.findings.iter().map(Into::into).collect(),
            pretty: format_audit_report(r),
        }
    }
}

/// Aggregated multi-dimensional execution profile for a `(contract, circuit)` pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircuitProfileDto {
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
    pub avg_compute_time: u128,
    pub avg_read_time: u128,
    pub avg_bytes_written: u128,
    pub avg_bytes_deleted: u128,
    pub zkir_instructions: Option<u64>,
    pub halo2_k: Option<u32>,
}

impl From<&TkCircuitProfile> for CircuitProfileDto {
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
            avg_compute_time: p.avg_compute_time,
            avg_read_time: p.avg_read_time,
            avg_bytes_written: p.avg_bytes_written,
            avg_bytes_deleted: p.avg_bytes_deleted,
            zkir_instructions: p.zkir_instructions.map(usize_to_u64),
            halo2_k: p.halo2_k,
        }
    }
}

fn ledger_value_to_runtime_value(val: TkLedgerValue) -> RuntimeValue {
    match val {
        TkLedgerValue::Counter(n) => RuntimeValue::Int {
            value: n.to_string(),
        },
        TkLedgerValue::Cell(v) => v.into(),
        TkLedgerValue::Map(entries) => RuntimeValue::Object {
            entries: entries
                .into_iter()
                .map(|(k, v)| RuntimeValueEntry {
                    key: k.to_string(),
                    value: v.into(),
                })
                .collect(),
        },
        TkLedgerValue::Set(items) | TkLedgerValue::List(items) => RuntimeValue::Array {
            items: items.into_iter().map(Into::into).collect(),
        },
        TkLedgerValue::MerkleTree { root, size, depth } => RuntimeValue::Object {
            entries: vec![
                RuntimeValueEntry {
                    key: "root".to_owned(),
                    value: RuntimeValue::Str { value: root },
                },
                RuntimeValueEntry {
                    key: "size".to_owned(),
                    value: RuntimeValue::Int {
                        value: size.to_string(),
                    },
                },
                RuntimeValueEntry {
                    key: "depth".to_owned(),
                    value: RuntimeValue::Int {
                        value: depth.to_string(),
                    },
                },
            ],
        },
        TkLedgerValue::HistoricMerkleTree {
            root,
            size,
            depth,
            history_len,
        } => RuntimeValue::Object {
            entries: vec![
                RuntimeValueEntry {
                    key: "root".to_owned(),
                    value: RuntimeValue::Str { value: root },
                },
                RuntimeValueEntry {
                    key: "size".to_owned(),
                    value: RuntimeValue::Int {
                        value: size.to_string(),
                    },
                },
                RuntimeValueEntry {
                    key: "depth".to_owned(),
                    value: RuntimeValue::Int {
                        value: depth.to_string(),
                    },
                },
                RuntimeValueEntry {
                    key: "historyLen".to_owned(),
                    value: RuntimeValue::Int {
                        value: history_len.to_string(),
                    },
                },
            ],
        },
        TkLedgerValue::Raw(raw) => RuntimeValue::Str { value: raw },
    }
}

/// Inspected ledger snapshot for a single deployed contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerContractSnapshotDto {
    pub contract_name: String,
    pub contract_address: String,
    pub fields: Vec<RuntimeValueEntry>,
}

/// Weighted action descriptor for stateful invariant fuzzing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvariantActionSpecDto {
    pub name: String,
    pub weight: u32,
}

/// Configuration for a stateful invariant fuzzing campaign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvariantConfigDto {
    pub runs: u32,
    pub depth: u32,
    pub seed: u64,
    pub shrink_budget: u32,
    pub fail_fast: bool,
}

impl From<InvariantConfigDto> for TkInvariantConfig {
    fn from(c: InvariantConfigDto) -> Self {
        Self {
            runs: c.runs as usize,
            depth: c.depth as usize,
            seed: c.seed,
            max_shrink_steps: c.shrink_budget as usize,
        }
    }
}

/// One executed action recorded during an invariant fuzzing run.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// Detailed failure report from an invariant campaign with shrunk sequence and diffs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvariantFailureDto {
    pub seed: u64,
    pub run_index: u32,
    pub invariant_name: String,
    pub message: String,
    pub original_sequence: Vec<ActionRecordDto>,
    pub minimal_sequence: Vec<ActionRecordDto>,
    pub state_diffs: Vec<ContractStateDiffDto>,
}

impl From<&TkChainInvariantFailure> for InvariantFailureDto {
    fn from(f: &TkChainInvariantFailure) -> Self {
        Self {
            seed: f.seed,
            run_index: usize_to_u32(f.run_index),
            invariant_name: f.invariant_name.clone(),
            message: f.message.clone(),
            original_sequence: f.original_sequence.iter().map(Into::into).collect(),
            minimal_sequence: f.minimal_sequence.iter().map(Into::into).collect(),
            state_diffs: f.state_diffs.iter().map(Into::into).collect(),
        }
    }
}

/// Final summary report returned when an [`InvariantSession`] finishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvariantReportDto {
    pub runs_executed: u32,
    pub steps_executed: u32,
    pub reverts_ignored: u32,
    pub passed: bool,
    pub pretty: String,
    pub failure: Option<InvariantFailureDto>,
}

impl From<&TkChainInvariantReport> for InvariantReportDto {
    fn from(r: &TkChainInvariantReport) -> Self {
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

/// Next step yielded by [`InvariantSession::next_step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvariantStepDto {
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

impl From<HostInvariantStep> for InvariantStepDto {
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

/// Pull-stepper stateful invariant fuzzing session over a [`Chain`].
#[frb(opaque)]
pub struct InvariantSession {
    inner: tokio::sync::Mutex<ChainInvariantSession>,
}

impl InvariantSession {
    /// Advance the session to the next host action, invariant check, or final report.
    #[frb]
    pub async fn next_step(&self) -> anyhow::Result<InvariantStepDto> {
        let mut guard = self.inner.lock().await;
        let step = guard.next_step().await?;
        Ok(step.into())
    }

    /// Report the outcome of the most recent `RunAction` step.
    #[frb]
    pub async fn submit_action(&self, ok: bool, detail: String) -> anyhow::Result<()> {
        let mut guard = self.inner.lock().await;
        guard.submit_action(ok, detail);
        Ok(())
    }

    /// Report the outcome of the most recent `CheckInvariant` step.
    #[frb]
    pub async fn submit_invariant(&self, violation: Option<String>) -> anyhow::Result<()> {
        let mut guard = self.inner.lock().await;
        guard.submit_invariant(violation);
        Ok(())
    }
}

#[derive(Debug)]
struct RejectingWitnesses;

impl moonproof_runtime::witnesses::Witnesses for RejectingWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &IrValue,
        _private_state: &IrValue,
    ) -> moonproof_runtime::IrResult<moonproof_runtime::witnesses::WitnessResult> {
        Err(moonproof_runtime::IrDriverError::Witness(format!(
            "contract invoked witness `{witness_name}` but no witnesses were supplied"
        )))
    }
}

fn no_witnesses() -> moonproof_testkit::Witnesses {
    Arc::new(RejectingWitnesses)
}

#[frb(ignore)]
#[derive(Debug)]
struct SharedWitnessMap {
    values: std::sync::RwLock<HashMap<String, IrValue>>,
}

impl moonproof_runtime::witnesses::Witnesses for SharedWitnessMap {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &IrValue,
        private_state: &IrValue,
    ) -> moonproof_runtime::IrResult<moonproof_runtime::witnesses::WitnessResult> {
        let guard = self.values.read().map_err(|_| {
            moonproof_runtime::IrDriverError::Witness("witness store lock poisoned".to_owned())
        })?;
        let Some(value) = guard.get(witness_name) else {
            return Err(moonproof_runtime::IrDriverError::Witness(format!(
                "witness `{witness_name}` not set in WitnessStore"
            )));
        };
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: value.clone(),
            next_private_state: private_state.clone(),
        })
    }
}

/// Thread-safe, mutable off-chain witness store shared with deployed or joined
/// contracts. Call [`WitnessStore::set`] before a circuit call/prove and
/// [`WitnessStore::clear`] immediately afterward so private inputs never linger.
#[frb(opaque)]
pub struct WitnessStore {
    inner: Arc<SharedWitnessMap>,
}

/// Create an empty [`WitnessStore`].
#[frb(sync)]
pub fn witness_store_new() -> WitnessStore {
    WitnessStore {
        inner: Arc::new(SharedWitnessMap {
            values: std::sync::RwLock::new(HashMap::new()),
        }),
    }
}

impl WitnessStore {
    /// Stage a single witness value by Compact witness name.
    #[frb(sync)]
    pub fn set(&self, name: String, value: RuntimeValue) -> anyhow::Result<()> {
        let ir = into_ir_value(value)?;
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.insert(name, ir);
        Ok(())
    }

    /// Stage multiple witness values atomically.
    #[frb(sync)]
    pub fn set_all(&self, entries: Vec<RuntimeValueEntry>) -> anyhow::Result<()> {
        let mut converted = Vec::with_capacity(entries.len());
        for entry in entries {
            converted.push((entry.key, into_ir_value(entry.value)?));
        }
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        for (k, v) in converted {
            guard.insert(k, v);
        }
        Ok(())
    }

    /// Remove a single staged witness value.
    #[frb(sync)]
    pub fn remove(&self, name: String) -> anyhow::Result<()> {
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.remove(&name);
        Ok(())
    }

    /// Clear all staged witness values immediately.
    #[frb(sync)]
    pub fn clear(&self) -> anyhow::Result<()> {
        let mut guard = self
            .inner
            .values
            .write()
            .map_err(|_| anyhow::anyhow!("witness store lock poisoned"))?;
        guard.clear();
        Ok(())
    }

    fn as_witnesses(&self) -> moonproof_testkit::Witnesses {
        Arc::clone(&self.inner) as moonproof_testkit::Witnesses
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, Default)]
pub struct DeployOptions {
    pub account: Option<String>,
    pub args: Option<RuntimeValue>,
    pub private_state: Option<RuntimeValue>,
}

fn parse_token(s: Option<&str>) -> anyhow::Result<TkToken> {
    match s {
        None | Some("") => Ok(TkToken::NIGHT),
        Some(raw) => raw.parse().map_err(|e| anyhow::anyhow!("{e}")),
    }
}

fn parse_u128(label: &str, s: &str) -> anyhow::Result<u128> {
    s.parse::<u128>()
        .map_err(|e| anyhow::anyhow!("invalid {label} `{s}`: {e}"))
}

// ===========================================================================
// Artifact
// ===========================================================================

#[frb(opaque)]
pub struct Artifact {
    inner: TkArtifact,
}

#[frb(sync)]
pub fn load_artifact(path: String) -> anyhow::Result<Artifact> {
    let inner = TkArtifact::load(Path::new(&path))?;
    Ok(Artifact { inner })
}

#[frb(sync)]
#[expect(
    clippy::implicit_hasher,
    reason = "flutter_rust_bridge cannot export functions generic over the hasher"
)]
pub fn artifact_from_bytes(
    name: String,
    runtime_ir: Vec<u8>,
    verifier_keys: HashMap<String, Vec<u8>>,
) -> anyhow::Result<Artifact> {
    let inner = TkArtifact::from_bytes(&name, &runtime_ir, verifier_keys)?;
    Ok(Artifact { inner })
}

impl Artifact {
    #[frb(sync)]
    pub fn name(&self) -> String {
        self.inner.name().to_owned()
    }

    #[frb(sync)]
    pub fn circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn provable_circuits(&self) -> Vec<String> {
        self.inner
            .circuits()
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn ledger_fields(&self) -> Vec<String> {
        self.inner
            .ledger_fields()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn witnesses(&self) -> Vec<String> {
        self.inner
            .witnesses()
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    #[frb(sync)]
    pub fn static_audit(&self) -> StaticAuditReportDto {
        (&self.inner.static_audit()).into()
    }

    #[frb(sync)]
    pub fn assert_privacy_clean(&self) -> anyhow::Result<StaticAuditReportDto> {
        let report = self.inner.assert_privacy_clean()?;
        Ok((&report).into())
    }
}

// ===========================================================================
// Receipt
// ===========================================================================

#[frb(opaque)]
#[derive(Clone)]
pub struct Receipt {
    outcome: CallOutcome,
}

/// Result of calling a circuit alongside structured per-contract ledger diffs.
#[frb(non_opaque)]
pub struct CallWithDiffDto {
    pub receipt: Receipt,
    pub diffs: Vec<ContractStateDiffDto>,
}

impl Receipt {
    #[frb(sync)]
    pub fn result(&self) -> RuntimeValue {
        self.outcome.result.clone().into()
    }

    #[frb(sync)]
    pub fn effects(&self) -> CallEffects {
        (&self.outcome.effects).into()
    }

    #[frb(sync)]
    pub fn events(&self) -> Vec<ContractEvent> {
        self.outcome.events.iter().map(Into::into).collect()
    }

    #[frb(sync)]
    pub fn balance_changes(&self) -> Vec<BalanceChange> {
        self.outcome
            .balance_changes
            .iter()
            .map(Into::into)
            .collect()
    }

    #[frb(sync)]
    pub fn public_data(&self) -> Vec<u8> {
        self.outcome.public_data.clone()
    }

    #[frb(sync)]
    pub fn tx_hash(&self) -> Option<String> {
        self.outcome.submitted.as_ref().map(|s| s.tx_hash.clone())
    }

    #[frb(sync)]
    pub fn block_height(&self) -> Option<u64> {
        self.outcome.submitted.as_ref().map(|s| s.block_height)
    }

    #[frb(sync)]
    pub fn exposes_bytes(&self, secret: Vec<u8>) -> anyhow::Result<bool> {
        self.outcome
            .exposes(&Secret::Bytes(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb(sync)]
    pub fn exposes_string(&self, secret: String) -> anyhow::Result<bool> {
        self.outcome
            .exposes(&Secret::Text(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb(sync)]
    pub fn exposes_int(&self, secret: String) -> anyhow::Result<bool> {
        let n = parse_u128("secret int", &secret)?;
        self.outcome
            .exposes(&Secret::Integer(n))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb(sync)]
    pub fn zkir_reports(&self) -> Vec<ZkirCheckReportDto> {
        self.outcome.zkir_reports.iter().map(Into::into).collect()
    }

    #[frb(sync)]
    pub fn state_diffs(&self) -> Vec<ContractStateDiffDto> {
        self.outcome.state_diffs.iter().map(Into::into).collect()
    }
}

// ===========================================================================
// Chain & Contract
// ===========================================================================

#[frb(opaque)]
pub struct Chain {
    project: Arc<Project>,
    inner: Arc<dyn ContractChain>,
}

impl Drop for Chain {
    fn drop(&mut self) {
        maybe_flush_env_coverage();
    }
}

/// Open a fresh in-process simulator resolved from CWD or `MOONPROOF_PROJECT_ROOT`.
#[frb(sync)]
pub fn simulator() -> anyhow::Result<Chain> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Chain { project, inner })
}

/// Open a fresh in-process simulator rooted at `project_root`.
#[frb(sync)]
pub fn simulator_at(project_root: String) -> anyhow::Result<Chain> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Ok(Chain { project, inner })
}

/// Open a standalone in-process simulator without requiring `moonproof.toml`
/// on disk (ideal for mobile/desktop Flutter apps using embedded contract IR).
#[frb(sync)]
pub fn simulator_standalone() -> Chain {
    let project = Arc::new(Project::standalone());
    let inner: Arc<dyn ContractChain> = Arc::new(project.simulator());
    Chain { project, inner }
}

/// Connect asynchronously to a configured network.
#[frb]
pub async fn connect(network: Option<String>, wallet: Option<String>) -> anyhow::Result<Chain> {
    let project = build_project(None)?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Chain { project, inner })
}

/// Connect asynchronously to a configured network rooted at `project_root`.
#[frb]
pub async fn connect_at(
    project_root: String,
    network: Option<String>,
    wallet: Option<String>,
) -> anyhow::Result<Chain> {
    let project = build_project(Some(Path::new(&project_root)))?;
    let inner: Arc<dyn ContractChain> = project
        .connect(network.as_deref(), wallet.as_deref(), None)
        .await?;
    Ok(Chain { project, inner })
}

/// Explicit Midnight network endpoints for programmatic connection without a
/// `moonproof.toml` or local CLI keystore (for Flutter mobile/desktop apps).
#[derive(Clone, PartialEq, Eq)]
pub struct NetworkEndpointConfig {
    pub indexer_uri: String,
    pub node_ws_url: String,
    pub network_id: String,
    pub proof_server_url: Option<String>,
    pub wallet_mnemonic: Option<String>,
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
#[frb]
pub async fn connect_endpoint(config: NetworkEndpointConfig) -> anyhow::Result<Chain> {
    let seed = if let Some(phrase) = config
        .wallet_mnemonic
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_mnemonic(phrase)?
    } else if let Some(seed_hex) = config
        .wallet_seed_hex
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        moonproof_dapp::keystore::seed_from_hex(seed_hex)?
    } else {
        anyhow::bail!("wallet_mnemonic or wallet_seed_hex is required to connect");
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
    Ok(Chain { project, inner })
}

/// Open the chain selected by `MOONPROOF_CHAIN` (`simulator` by default).
#[frb]
pub async fn chain_from_env() -> anyhow::Result<Chain> {
    let chain = std::env::var("MOONPROOF_CHAIN")
        .ok()
        .filter(|v| !v.is_empty());
    match chain.as_deref() {
        None | Some("simulator") => simulator(),
        Some(network) => connect(Some(network.to_owned()), None).await,
    }
}

impl Chain {
    async fn deploy_impl(
        &self,
        artifact: TkArtifact,
        options: DeployOptions,
        witnesses: moonproof_testkit::Witnesses,
    ) -> anyhow::Result<Contract> {
        let account = match options.account.as_deref() {
            Some(name) => self.project.account_on(self.inner.as_ref(), name)?,
            None => self.project.default_account(self.inner.as_ref())?,
        };
        let args = match options.args {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let private_state = match options.private_state {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let id = self
            .inner
            .deploy(&artifact, args, witnesses, private_state, &account)
            .await?;
        let address = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        Ok(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address,
            holder,
            account,
            witness_snapshots: Arc::new(StdMutex::new(WitnessSnapshotStore::new())),
        })
    }

    async fn join_impl(
        &self,
        artifact: TkArtifact,
        address_hex: &str,
        private_state: Option<RuntimeValue>,
        witnesses: moonproof_testkit::Witnesses,
    ) -> anyhow::Result<Contract> {
        let address =
            moonproof_testkit::bytes32(address_hex).map_err(|e| anyhow::anyhow!("{e}"))?;
        let ps = match private_state {
            Some(v) => into_ir_value(v)?,
            None => IrValue::Null,
        };
        let id = self.inner.join(&artifact, address, witnesses, ps).await?;
        let addr_str = self.inner.address(id).await?;
        let holder = self.inner.holder(id).await?.into();
        let account = self.project.default_account(self.inner.as_ref())?;
        Ok(Contract {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.inner),
            id,
            name: artifact.name().to_owned(),
            address: addr_str,
            holder,
            account,
            witness_snapshots: Arc::new(StdMutex::new(WitnessSnapshotStore::new())),
        })
    }

    #[frb(sync)]
    pub fn kind(&self) -> String {
        self.inner.kind().to_owned()
    }

    #[frb(sync)]
    pub fn account(&self, name: String) -> anyhow::Result<Account> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok((&acc).into())
    }

    #[frb(sync)]
    pub fn holder_for_account(&self, name: String) -> anyhow::Result<HolderRef> {
        let acc = self.project.account_on(self.inner.as_ref(), &name)?;
        Ok(HolderRef::User {
            address: hex::encode(acc.user_address()),
        })
    }

    #[frb]
    pub async fn deploy(&self, contract: String) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, DeployOptions::default(), no_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_with(
        &self,
        contract: String,
        options: DeployOptions,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, no_witnesses()).await
    }

    #[frb]
    pub async fn deploy_with_witnesses(
        &self,
        contract: String,
        options: DeployOptions,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.deploy_impl(artifact, options, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_artifact(&self, artifact: &Artifact) -> anyhow::Result<Contract> {
        self.deploy_impl(
            artifact.inner.clone(),
            DeployOptions::default(),
            no_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn deploy_artifact_with(
        &self,
        artifact: &Artifact,
        options: DeployOptions,
    ) -> anyhow::Result<Contract> {
        self.deploy_impl(artifact.inner.clone(), options, no_witnesses())
            .await
    }

    #[frb]
    pub async fn deploy_artifact_with_witnesses(
        &self,
        artifact: &Artifact,
        options: DeployOptions,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        self.deploy_impl(artifact.inner.clone(), options, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn join(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, &address, private_state, no_witnesses())
            .await
    }

    #[frb]
    pub async fn join_with_witnesses(
        &self,
        contract: String,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        let artifact = self.project.artifact(&contract)?;
        self.join_impl(artifact, &address, private_state, witnesses.as_witnesses())
            .await
    }

    #[frb]
    pub async fn join_artifact(
        &self,
        artifact: &Artifact,
        address: String,
        private_state: Option<RuntimeValue>,
    ) -> anyhow::Result<Contract> {
        self.join_impl(
            artifact.inner.clone(),
            &address,
            private_state,
            no_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn join_artifact_with_witnesses(
        &self,
        artifact: &Artifact,
        address: String,
        private_state: Option<RuntimeValue>,
        witnesses: &WitnessStore,
    ) -> anyhow::Result<Contract> {
        self.join_impl(
            artifact.inner.clone(),
            &address,
            private_state,
            witnesses.as_witnesses(),
        )
        .await
    }

    #[frb]
    pub async fn fund(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> anyhow::Result<()> {
        let h = holder.to_tk()?;
        let amt = parse_u128("amount", &amount)?;
        let tok = parse_token(token.as_deref())?;
        self.inner.fund(h, tok, amt).await?;
        Ok(())
    }

    #[frb]
    pub async fn balance(
        &self,
        holder: HolderRef,
        token: Option<String>,
    ) -> anyhow::Result<String> {
        let h = holder.to_tk()?;
        let tok = parse_token(token.as_deref())?;
        Ok(self.inner.balance(h, tok).await?.to_string())
    }

    #[frb]
    pub async fn now(&self) -> anyhow::Result<u64> {
        Ok(self.inner.now().await?)
    }

    #[frb]
    pub async fn advance(&self, seconds: u64) -> anyhow::Result<()> {
        self.inner.advance(seconds).await?;
        Ok(())
    }

    #[frb]
    pub async fn snapshot(&self) -> anyhow::Result<u64> {
        Ok(self.inner.snapshot().await?.id())
    }

    #[frb]
    pub async fn revert(&self, snapshot_id: u64) -> anyhow::Result<()> {
        self.inner.revert(TkSnapshot::from_id(snapshot_id)).await?;
        Ok(())
    }

    #[frb]
    pub async fn begin_batch(&self) -> anyhow::Result<u64> {
        Ok(self.inner.begin_batch().await?.id())
    }

    #[frb]
    pub async fn commit_batch(&self, batch_id: u64) -> anyhow::Result<Option<LandedTx>> {
        let landed = self.inner.commit_batch(TkBatch::from_id(batch_id)).await?;
        Ok(landed.map(Into::into))
    }

    #[frb]
    pub async fn abort_batch(&self, batch_id: u64) -> anyhow::Result<()> {
        self.inner.abort_batch(TkBatch::from_id(batch_id)).await?;
        Ok(())
    }

    #[frb(sync)]
    pub fn set_zkir_check(&self, enabled: bool) -> anyhow::Result<()> {
        self.inner.set_zkir_check(enabled)?;
        Ok(())
    }

    #[frb(sync)]
    pub fn zkir_check_enabled(&self) -> bool {
        self.inner.zkir_check_enabled()
    }

    #[frb]
    pub async fn warp(&self, timestamp_secs: u64) -> anyhow::Result<()> {
        self.inner.warp(timestamp_secs).await?;
        Ok(())
    }

    #[frb]
    pub async fn deal(
        &self,
        holder: HolderRef,
        amount: String,
        token: Option<String>,
    ) -> anyhow::Result<()> {
        let h = holder.to_tk()?;
        let amt = parse_u128("amount", &amount)?;
        let tok = parse_token(token.as_deref())?;
        self.inner.deal(h, tok, amt).await?;
        Ok(())
    }

    #[frb]
    pub async fn prank(&self, account: Account) -> anyhow::Result<()> {
        let tk = account.to_tk()?;
        self.inner.prank(tk).await?;
        Ok(())
    }

    #[frb]
    pub async fn start_prank(&self, account: Account) -> anyhow::Result<()> {
        let tk = account.to_tk()?;
        self.inner.start_prank(tk).await?;
        Ok(())
    }

    #[frb]
    pub async fn stop_prank(&self) -> anyhow::Result<()> {
        self.inner.stop_prank().await?;
        Ok(())
    }

    #[frb]
    pub async fn diff_since(&self, snapshot: u64) -> anyhow::Result<Vec<ContractStateDiffDto>> {
        let diffs = self.inner.diff_since(TkSnapshot::from_id(snapshot)).await?;
        Ok(diffs.iter().map(Into::into).collect())
    }

    #[frb]
    pub async fn profiler_summary(&self) -> anyhow::Result<Vec<CircuitProfileDto>> {
        let rows = self.inner.profiler_summary().await?;
        Ok(rows.iter().map(Into::into).collect())
    }

    #[frb]
    pub async fn profiler_table(&self) -> anyhow::Result<String> {
        Ok(self.inner.profiler_table().await?)
    }

    #[frb]
    pub async fn profiler_json(&self) -> anyhow::Result<String> {
        Ok(self.inner.profiler_json().await?)
    }

    #[frb]
    pub async fn reset_profiler(&self) -> anyhow::Result<()> {
        self.inner.reset_profiler().await?;
        Ok(())
    }

    #[frb]
    pub async fn inspect_all_ledgers(&self) -> anyhow::Result<Vec<LedgerContractSnapshotDto>> {
        let snapshots = self.inner.inspect_all_ledgers().await?;
        Ok(snapshots
            .into_iter()
            .map(
                |(contract_name, contract_address, fields)| LedgerContractSnapshotDto {
                    contract_name,
                    contract_address,
                    fields: fields
                        .into_iter()
                        .map(|(key, value)| RuntimeValueEntry {
                            key,
                            value: ledger_value_to_runtime_value(value),
                        })
                        .collect(),
                },
            )
            .collect())
    }

    #[frb(sync)]
    pub fn begin_invariants(
        &self,
        actions: Vec<InvariantActionSpecDto>,
        invariant_names: Vec<String>,
        config: InvariantConfigDto,
    ) -> InvariantSession {
        let action_specs = actions.into_iter().map(|a| (a.name, a.weight)).collect();
        let session = ChainInvariantSession::new(
            Arc::clone(&self.inner),
            action_specs,
            invariant_names,
            config.into(),
        );
        InvariantSession {
            inner: tokio::sync::Mutex::new(session),
        }
    }
}

#[frb(ignore)]
struct WitnessSnapshotStore {
    next_id: u64,
    snapshots: HashMap<u64, TkWitnessSnapshot>,
}

impl WitnessSnapshotStore {
    fn new() -> Self {
        Self {
            next_id: 1,
            snapshots: HashMap::new(),
        }
    }

    fn insert(&mut self, snapshot: TkWitnessSnapshot) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.snapshots.insert(id, snapshot);
        id
    }

    fn get(&self, id: u64) -> Option<TkWitnessSnapshot> {
        self.snapshots.get(&id).cloned()
    }
}

#[frb(opaque)]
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

impl Contract {
    #[frb(sync)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    #[frb(sync)]
    pub fn address(&self) -> String {
        self.address.clone()
    }

    #[frb(sync)]
    pub fn holder(&self) -> HolderRef {
        self.holder.clone()
    }

    #[frb(sync)]
    pub fn account(&self) -> Account {
        (&self.account).into()
    }

    #[frb(sync)]
    pub fn as_account(&self, name: String) -> anyhow::Result<Self> {
        let account = self.project.account_on(self.chain.as_ref(), &name)?;
        Ok(Self {
            project: Arc::clone(&self.project),
            chain: Arc::clone(&self.chain),
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            holder: self.holder.clone(),
            account,
            witness_snapshots: Arc::clone(&self.witness_snapshots),
        })
    }

    #[frb]
    pub async fn call(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> anyhow::Result<RuntimeValue> {
        let receipt = self.tx(circuit, args).await?;
        Ok(receipt.result())
    }

    #[frb]
    pub async fn tx(&self, circuit: String, args: Vec<RuntimeValue>) -> anyhow::Result<Receipt> {
        let ir_args = pack_args(args)?;
        let outcome = self
            .chain
            .call(self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Receipt { outcome })
    }

    /// Generate an unbalanced, ZK-proven transaction (`ProvenTx` tagged bytes)
    /// without balancing DUST fees or submitting to the node.
    #[frb]
    pub async fn prove(&self, circuit: String, args: Vec<RuntimeValue>) -> anyhow::Result<Vec<u8>> {
        let ir_args = pack_args(args)?;
        Ok(self
            .chain
            .prove_unbalanced(self.id, &circuit, ir_args, &self.account)
            .await?)
    }

    #[frb]
    pub async fn call_in_batch(
        &self,
        batch_id: u64,
        circuit: String,
        args: Vec<RuntimeValue>,
    ) -> anyhow::Result<Receipt> {
        let ir_args = pack_args(args)?;
        let batch = TkBatch::from_id(batch_id);
        let outcome = self
            .chain
            .call_in(&batch, self.id, &circuit, ir_args, &self.account)
            .await?;
        Ok(Receipt { outcome })
    }

    #[frb]
    pub async fn read(&self, field: String) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.read(self.id, &field).await?.into())
    }

    #[frb]
    pub async fn state(&self) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.ledger(self.id).await?.into())
    }

    #[frb]
    pub async fn private_state(&self) -> anyhow::Result<RuntimeValue> {
        Ok(self.chain.private_state(self.id).await?.into())
    }

    #[frb]
    pub async fn public_state(&self) -> anyhow::Result<Vec<u8>> {
        Ok(self.chain.public_state(self.id).await?)
    }

    #[frb]
    pub async fn minted_token(&self, domain_sep: Vec<u8>) -> anyhow::Result<String> {
        let sep: [u8; 32] = domain_sep.try_into().map_err(|v: Vec<u8>| {
            anyhow::anyhow!("domain_sep must be 32 bytes, got {}", v.len())
        })?;
        Ok(self.chain.minted_token(self.id, sep).await?.to_string())
    }

    #[frb]
    pub async fn merkle_path(
        &self,
        field: String,
        leaf: RuntimeValue,
        index: Option<u64>,
    ) -> anyhow::Result<Option<RuntimeValue>> {
        let ir_leaf = into_ir_value(leaf)?;
        let path = self
            .chain
            .merkle_path(self.id, &field, &ir_leaf, index)
            .await?;
        Ok(path.map(Into::into))
    }

    #[frb]
    pub async fn exposes_bytes(&self, secret: Vec<u8>) -> anyhow::Result<bool> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Bytes(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb]
    pub async fn exposes_string(&self, secret: String) -> anyhow::Result<bool> {
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Text(secret))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb]
    pub async fn exposes_int(&self, secret: String) -> anyhow::Result<bool> {
        let n = parse_u128("secret int", &secret)?;
        let state = self.public_state().await?;
        moonproof_testkit::expect::exposes(&state, &Secret::Integer(n))
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[frb]
    pub async fn set_witness(&self, name: String, value: RuntimeValue) -> anyhow::Result<()> {
        let ir = into_ir_value(value)?;
        self.chain.set_witness(self.id, &name, ir).await?;
        Ok(())
    }

    #[frb]
    pub async fn set_witness_with_state(
        &self,
        name: String,
        value: RuntimeValue,
        next_private_state: RuntimeValue,
    ) -> anyhow::Result<()> {
        let ir = into_ir_value(value)?;
        let next_ps = into_ir_value(next_private_state)?;
        self.chain
            .set_witness_with_state(self.id, &name, ir, next_ps)
            .await?;
        Ok(())
    }

    #[frb]
    pub async fn set_witness_sequence(
        &self,
        name: String,
        values: Vec<RuntimeValue>,
    ) -> anyhow::Result<()> {
        let mut ir_values = Vec::with_capacity(values.len());
        for value in values {
            ir_values.push(into_ir_value(value)?);
        }
        self.chain
            .set_witness_sequence(self.id, &name, ir_values)
            .await?;
        Ok(())
    }

    #[frb]
    pub async fn remove_witness(&self, name: String) -> anyhow::Result<()> {
        self.chain.remove_witness(self.id, &name).await?;
        Ok(())
    }

    #[frb]
    pub async fn clear_witnesses(&self) -> anyhow::Result<()> {
        self.chain.clear_witnesses(self.id).await?;
        Ok(())
    }

    #[frb]
    pub async fn witness_calls(&self) -> anyhow::Result<Vec<WitnessCallDto>> {
        let calls = self.chain.witness_calls(self.id).await?;
        Ok(calls.iter().map(Into::into).collect())
    }

    #[frb]
    pub async fn clear_witness_log(&self) -> anyhow::Result<()> {
        self.chain.clear_witness_log(self.id).await?;
        Ok(())
    }

    #[frb]
    pub async fn snapshot_witnesses(&self) -> anyhow::Result<u64> {
        let snap = self.chain.snapshot_witnesses(self.id).await?;
        let mut store = self
            .witness_snapshots
            .lock()
            .map_err(|_| anyhow::anyhow!("witness snapshot store lock poisoned"))?;
        Ok(store.insert(snap))
    }

    #[frb]
    pub async fn revert_witnesses(&self, snapshot: u64) -> anyhow::Result<()> {
        let snap = {
            let store = self
                .witness_snapshots
                .lock()
                .map_err(|_| anyhow::anyhow!("witness snapshot store lock poisoned"))?;
            store
                .get(snapshot)
                .ok_or_else(|| anyhow::anyhow!("unknown witness snapshot `{snapshot}`"))?
        };
        self.chain.revert_witnesses(self.id, snap).await?;
        Ok(())
    }

    #[frb]
    pub async fn call_with_diff(
        &self,
        circuit: String,
        args: Vec<RuntimeValue>,
        caller: Option<Account>,
    ) -> anyhow::Result<CallWithDiffDto> {
        let ir_args = pack_args(args)?;
        let effective_account = match caller {
            Some(acc) => Some(acc.to_tk()?),
            None => None,
        };
        let caller_ref = effective_account.as_ref().unwrap_or(&self.account);
        let (outcome, diffs) = self
            .chain
            .call_with_diff(self.id, &circuit, ir_args, caller_ref)
            .await?;
        Ok(CallWithDiffDto {
            receipt: Receipt { outcome },
            diffs: diffs.iter().map(Into::into).collect(),
        })
    }

    #[frb]
    pub async fn static_audit(&self) -> anyhow::Result<StaticAuditReportDto> {
        let report = self.chain.static_audit(self.id).await?;
        Ok((&report).into())
    }

    #[frb]
    pub async fn assert_privacy_clean(&self) -> anyhow::Result<StaticAuditReportDto> {
        let report = self.chain.assert_privacy_clean(self.id).await?;
        Ok((&report).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_dir(name: &str) -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts");
        p.push(name);
        p
    }

    fn counter_fixture_dir() -> PathBuf {
        fixture_dir("counter")
    }

    #[tokio::test]
    async fn simulator_deploy_call_snapshot_and_batch() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            tmp.path().join("moonproof.toml"),
            "[project]\nname = \"flutter_demo\"\n",
        )
        .expect("write config");

        let chain = simulator_at(tmp.path().display().to_string()).expect("simulator");
        assert_eq!(chain.kind(), "simulator");

        let artifact =
            load_artifact(counter_fixture_dir().display().to_string()).expect("load artifact");
        assert_eq!(artifact.name(), "counter");

        let counter = chain.deploy_artifact(&artifact).await.expect("deploy");
        assert_eq!(counter.name(), "counter");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "0".to_owned()
            }
        );

        counter
            .call("increment".to_owned(), vec![])
            .await
            .expect("increment");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "1".to_owned()
            }
        );

        let snap = chain.snapshot().await.expect("snapshot");
        counter
            .call("increment".to_owned(), vec![])
            .await
            .expect("inc 2");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "2".to_owned()
            }
        );
        chain.revert(snap).await.expect("revert");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "1".to_owned()
            }
        );

        let batch = chain.begin_batch().await.expect("begin batch");
        counter
            .call_in_batch(batch, "increment".to_owned(), vec![])
            .await
            .expect("call in batch");
        counter
            .call_in_batch(batch, "increment".to_owned(), vec![])
            .await
            .expect("call in batch 2");
        chain.commit_batch(batch).await.expect("commit batch");
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "3".to_owned()
            }
        );
    }

    #[tokio::test]
    async fn cheatcodes_diffs_profiler_ledgers_and_static_audit() {
        let chain = simulator_standalone();
        assert!(!chain.zkir_check_enabled());
        chain.set_zkir_check(true).expect("enable zkir check");
        assert!(chain.zkir_check_enabled());

        // Time warp
        chain.warp(2_000_000_000).await.expect("warp");
        assert_eq!(chain.now().await.unwrap(), 2_000_000_000);

        // Balance deal
        let alice_holder = chain.holder_for_account("alice".to_owned()).unwrap();
        chain
            .deal(alice_holder.clone(), "5000".to_owned(), None)
            .await
            .expect("deal 5000");
        assert_eq!(
            chain.balance(alice_holder.clone(), None).await.unwrap(),
            "5000"
        );
        chain
            .deal(alice_holder.clone(), "1250".to_owned(), None)
            .await
            .expect("deal 1250");
        assert_eq!(chain.balance(alice_holder, None).await.unwrap(), "1250");

        // Deploy counter and verify static audit on artifact + contract
        let artifact =
            load_artifact(counter_fixture_dir().display().to_string()).expect("load counter");
        let art_audit = artifact.static_audit();
        assert_eq!(art_audit.contract_name, "counter");
        assert!(art_audit.clean);
        assert!(art_audit.pretty.contains("[PASS]"));
        artifact
            .assert_privacy_clean()
            .expect("counter artifact clean");

        let counter = chain.deploy_artifact(&artifact).await.expect("deploy");
        let contract_audit = counter.static_audit().await.expect("contract static audit");
        assert!(contract_audit.clean);
        counter
            .assert_privacy_clean()
            .await
            .expect("counter contract clean");

        // Snapshot + call_with_diff + Receipt zkir_reports / state_diffs + diff_since
        let snap = chain.snapshot().await.expect("snapshot");
        let res = counter
            .call_with_diff("increment".to_owned(), vec![], None)
            .await
            .expect("call_with_diff");
        let zkir_reports = res.receipt.zkir_reports();
        assert_eq!(zkir_reports.len(), 1);
        assert!(zkir_reports[0].passed);
        assert_eq!(zkir_reports[0].circuit, "increment");
        assert_eq!(res.diffs.len(), 1);
        assert!(!res.diffs[0].is_empty);
        assert_eq!(res.diffs[0].contract_name, "counter");
        assert_eq!(res.diffs[0].changes[0].field, "round");
        assert_eq!(res.diffs[0].changes[0].kind, "modified");
        assert_eq!(res.diffs[0].changes[0].before.as_deref(), Some("0"));
        assert_eq!(res.diffs[0].changes[0].after.as_deref(), Some("1"));
        assert_eq!(res.receipt.state_diffs(), res.diffs);

        let since = chain.diff_since(snap).await.expect("diff_since");
        assert_eq!(since.len(), 1);
        assert_eq!(since[0].changes[0].after.as_deref(), Some("1"));

        // Inspect all ledgers
        let ledgers = chain.inspect_all_ledgers().await.expect("inspect ledgers");
        assert_eq!(ledgers.len(), 1);
        assert_eq!(ledgers[0].contract_name, "counter");
        assert!(ledgers[0].fields.iter().any(|e| e.key == "round"
            && e.value
                == RuntimeValue::Int {
                    value: "1".to_owned()
                }));

        // Profiler summary / table / json / reset
        let summary = chain.profiler_summary().await.expect("profiler summary");
        assert_eq!(summary.len(), 1);
        assert_eq!(summary[0].contract, "counter");
        assert_eq!(summary[0].circuit, "increment");
        assert_eq!(summary[0].calls, 1);
        assert!(summary[0].zkir_instructions.is_some());
        assert!(summary[0].halo2_k.is_some());
        let table = chain.profiler_table().await.expect("profiler table");
        assert!(table.contains("increment"));
        let json = chain.profiler_json().await.expect("profiler json");
        assert!(json.contains("increment"));
        chain.reset_profiler().await.expect("reset profiler");
        assert_eq!(chain.profiler_summary().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn prank_and_start_prank() {
        let chain = simulator_standalone();
        let bob = chain.account("bob".to_owned()).expect("bob");
        let bob_holder = chain.holder_for_account("bob".to_owned()).expect("holder");
        let deposit_artifact = load_artifact(fixture_dir("token_deposit").display().to_string())
            .expect("load token_deposit");
        let deposit_contract = chain
            .deploy_artifact(&deposit_artifact)
            .await
            .expect("deploy token_deposit");

        chain
            .deal(bob_holder.clone(), "300".to_owned(), None)
            .await
            .expect("deal bob");
        let deposit_args = || {
            vec![
                RuntimeValue::Object {
                    entries: vec![
                        RuntimeValueEntry {
                            key: "nonce".to_owned(),
                            value: RuntimeValue::Bytes {
                                value: vec![0x11; 32],
                            },
                        },
                        RuntimeValueEntry {
                            key: "color".to_owned(),
                            value: RuntimeValue::Bytes {
                                value: vec![0x22; 32],
                            },
                        },
                        RuntimeValueEntry {
                            key: "value".to_owned(),
                            value: int_val("10"),
                        },
                    ],
                },
                int_val("100"),
            ]
        };

        // Default caller has 0 NIGHT -> fails
        assert!(deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .is_err());

        // One-shot prank succeeds once as bob, then reverts to default caller
        chain.prank(bob.clone()).await.expect("prank bob");
        deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .expect("one-shot prank");
        assert_eq!(
            chain.balance(bob_holder.clone(), None).await.unwrap(),
            "200"
        );
        assert!(deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .is_err());

        // Persistent start_prank applies across multiple calls until stop_prank
        chain
            .start_prank(bob.clone())
            .await
            .expect("start_prank bob");
        deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .expect("persistent prank 1");
        deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .expect("persistent prank 2");
        assert_eq!(chain.balance(bob_holder.clone(), None).await.unwrap(), "0");

        chain.stop_prank().await.expect("stop_prank");
        chain
            .deal(bob_holder, "100".to_owned(), None)
            .await
            .expect("re-deal bob");
        assert!(deposit_contract
            .call("deposit".to_owned(), deposit_args())
            .await
            .is_err());
    }

    fn int_val(n: &str) -> RuntimeValue {
        RuntimeValue::Int {
            value: n.to_owned(),
        }
    }

    #[tokio::test]
    async fn dynamic_witnesses_and_snapshots() {
        let chain = simulator_standalone();
        let reg_artifact =
            load_artifact(fixture_dir("registry").display().to_string()).expect("load registry");
        let reg = chain
            .deploy_artifact(&reg_artifact)
            .await
            .expect("deploy registry");

        reg.set_witness("localCount".to_owned(), int_val("42"))
            .await
            .expect("set_witness");
        assert_eq!(
            reg.call("incrementBy".to_owned(), vec![int_val("1")])
                .await
                .unwrap(),
            int_val("42")
        );

        reg.set_witness_with_state("localCount".to_owned(), int_val("55"), int_val("99"))
            .await
            .expect("set_witness_with_state");
        assert_eq!(
            reg.call("incrementBy".to_owned(), vec![int_val("1")])
                .await
                .unwrap(),
            int_val("55")
        );
        assert_eq!(reg.private_state().await.unwrap(), int_val("99"));

        reg.set_witness_sequence("localCount".to_owned(), vec![int_val("10"), int_val("20")])
            .await
            .expect("set_witness_sequence");
        let wsnap = reg.snapshot_witnesses().await.expect("snapshot_witnesses");
        assert_eq!(
            reg.call("incrementBy".to_owned(), vec![int_val("1")])
                .await
                .unwrap(),
            int_val("10")
        );
        assert_eq!(reg.witness_calls().await.unwrap().len(), 3);
        reg.revert_witnesses(wsnap).await.expect("revert_witnesses");
        assert_eq!(reg.witness_calls().await.unwrap().len(), 2);
        assert_eq!(
            reg.call("incrementBy".to_owned(), vec![int_val("1")])
                .await
                .unwrap(),
            int_val("10")
        );

        reg.clear_witness_log().await.expect("clear_witness_log");
        assert_eq!(reg.witness_calls().await.unwrap().len(), 0);
        reg.remove_witness("localCount".to_owned())
            .await
            .expect("remove_witness");
        reg.clear_witnesses().await.expect("clear_witnesses");
    }

    #[tokio::test]
    async fn invariant_session_shrinks_failure() {
        let chain = simulator_standalone();
        let counter_artifact =
            load_artifact(counter_fixture_dir().display().to_string()).expect("load counter");
        let counter = chain
            .deploy_artifact(&counter_artifact)
            .await
            .expect("deploy counter");
        let session = chain.begin_invariants(
            vec![
                InvariantActionSpecDto {
                    name: "inc".to_owned(),
                    weight: 1,
                },
                InvariantActionSpecDto {
                    name: "noop".to_owned(),
                    weight: 1,
                },
            ],
            vec!["round_lt_2".to_owned()],
            InvariantConfigDto {
                runs: 4,
                depth: 8,
                seed: 7,
                shrink_budget: 32,
                fail_fast: true,
            },
        );
        let final_report = loop {
            match session.next_step().await.expect("next_step") {
                InvariantStepDto::RunAction { action_name, .. } => {
                    if action_name == "inc" {
                        counter
                            .call("increment".to_owned(), vec![])
                            .await
                            .expect("inc");
                        session
                            .submit_action(true, "increment()".to_owned())
                            .await
                            .unwrap();
                    } else {
                        session
                            .submit_action(true, "noop()".to_owned())
                            .await
                            .unwrap();
                    }
                }
                InvariantStepDto::CheckInvariant { .. } => {
                    let round = counter.read("round".to_owned()).await.unwrap();
                    let val: u64 = match round {
                        RuntimeValue::Int { value } => value.parse().unwrap(),
                        other => panic!("unexpected round: {other:?}"),
                    };
                    if val >= 2 {
                        session
                            .submit_invariant(Some(format!("round reached {val}")))
                            .await
                            .unwrap();
                    } else {
                        session.submit_invariant(None).await.unwrap();
                    }
                }
                InvariantStepDto::Finished { report } => break report,
            }
        };
        assert!(!final_report.passed);
        let failure = final_report.failure.expect("expected invariant failure");
        assert_eq!(failure.invariant_name, "round_lt_2");
        assert_eq!(failure.minimal_sequence.len(), 2);
        assert!(failure
            .minimal_sequence
            .iter()
            .all(|s| s.action_name == "inc"));
        assert_eq!(failure.state_diffs.len(), 1);
        // Chain is restored to initial snapshot after campaign finishes
        assert_eq!(
            counter.read("round".to_owned()).await.unwrap(),
            RuntimeValue::Int {
                value: "0".to_owned()
            }
        );
    }
}
