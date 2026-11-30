//! Static IR taint and privacy analyzer for compiled Compact contracts.
//!
//! Operates directly on [`RuntimeIr`] (produced either by the runtime-IR
//! `compactc` fork or lifted from stock `contract/index.js`), performing
//! inter-procedural fixed-point taint propagation across helper circuits,
//! `fold`/`map` lambdas, struct fields, ledger ADT operations, event
//! emissions, cross-contract calls, and exported circuit returns.
//!
//! # Rules
//!
//! - `MP001` (`High`): `direct-witness-disclosure` — a raw witness value flows
//!   into a public sink (ledger ADT op, event emit, exported return, or
//!   cross-contract call argument) without a one-way cryptographic sanitizer.
//! - `MP002` (`High`): `derived-witness-disclosure` — a value derived from a
//!   witness via non-sanitizing operations (arithmetic, casts, slices, curve
//!   add/mul, `degradeToTransient`, etc.) flows into a public sink.
//! - `MP003` (`Medium`): `implicit-control-flow-leak` — a witness-tainted
//!   boolean controls an `if` branch that performs a public side effect
//!   (ledger write, event emit, or cross-contract call), leaking the secret
//!   bit through observable on-chain execution.
//! - `MP004` (`High`): `weak-commitment-randomness` — `persistentCommit` or
//!   `transientCommit` is called with a constant or default opening rather
//!   than secret/witness randomness, breaking hiding.
//! - `MP005` (`Low`): `unconstrained-witness` — a witness value never
//!   influences any `assert` constraint in the circuit or its callees,
//!   meaning a malicious prover can supply arbitrary values.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::Path;

use moonproof_runtime_ir::ir::{
    AdtOpInvocation, CircuitBody, Expression, PathElement, RuntimeIr, Statement, VmInstr,
};
use moonproof_runtime_ir::RuntimeValue;
use serde::{Deserialize, Serialize};

use crate::error::{ContractRuntimeError, Result};

// =====================================================================
// Public data model
// =====================================================================

/// Finding severity ordered from lowest to highest (`Low < Medium < High`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    #[must_use]
    pub const fn sarif_level(self) -> &'static str {
        match self {
            Self::High => "error",
            Self::Medium => "warning",
            Self::Low => "note",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Severity {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "high" => Ok(Self::High),
            "medium" | "med" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            other => Err(format!(
                "invalid severity `{other}` (expected `high`, `medium`, or `low`)"
            )),
        }
    }
}

/// Static privacy audit rule identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditRule {
    DirectWitnessDisclosure,
    DerivedWitnessDisclosure,
    ImplicitControlFlowLeak,
    WeakCommitmentRandomness,
    UnconstrainedWitness,
}

impl AuditRule {
    /// All built-in rules in canonical ID order.
    pub const ALL: [Self; 5] = [
        Self::DirectWitnessDisclosure,
        Self::DerivedWitnessDisclosure,
        Self::ImplicitControlFlowLeak,
        Self::WeakCommitmentRandomness,
        Self::UnconstrainedWitness,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::DirectWitnessDisclosure => "MP001",
            Self::DerivedWitnessDisclosure => "MP002",
            Self::ImplicitControlFlowLeak => "MP003",
            Self::WeakCommitmentRandomness => "MP004",
            Self::UnconstrainedWitness => "MP005",
        }
    }

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::DirectWitnessDisclosure => "direct-witness-disclosure",
            Self::DerivedWitnessDisclosure => "derived-witness-disclosure",
            Self::ImplicitControlFlowLeak => "implicit-control-flow-leak",
            Self::WeakCommitmentRandomness => "weak-commitment-randomness",
            Self::UnconstrainedWitness => "unconstrained-witness",
        }
    }

    #[must_use]
    pub const fn default_severity(self) -> Severity {
        match self {
            Self::DirectWitnessDisclosure
            | Self::DerivedWitnessDisclosure
            | Self::WeakCommitmentRandomness => Severity::High,
            Self::ImplicitControlFlowLeak => Severity::Medium,
            Self::UnconstrainedWitness => Severity::Low,
        }
    }

    #[must_use]
    pub const fn short_description(self) -> &'static str {
        match self {
            Self::DirectWitnessDisclosure => "Direct witness disclosure into public sink",
            Self::DerivedWitnessDisclosure => "Derived witness value flows into public sink",
            Self::ImplicitControlFlowLeak => "Secret-dependent control flow guards public side effect",
            Self::WeakCommitmentRandomness => "Commitment uses constant or default opening randomness",
            Self::UnconstrainedWitness => "Witness value is not constrained by any assert",
        }
    }
}

/// Public sink or audit locus where a finding occurred.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SinkKind {
    LedgerOp {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        field: Option<String>,
        adt: String,
        operation: String,
    },
    EventEmit {
        event_version: u32,
        event_tag: u32,
    },
    CircuitReturn,
    CrossContractCall {
        circuit: String,
    },
    CommitmentOpening {
        function: String,
    },
    ControlFlowGuard {
        effect: String,
    },
    UnconstrainedWitness,
}

impl SinkKind {
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::LedgerOp {
                field: Some(f),
                adt,
                operation,
            } => format!("ledger `{f}` ({adt}.{operation})"),
            Self::LedgerOp {
                field: None,
                adt,
                operation,
            } => format!("ledger {adt}.{operation}"),
            Self::EventEmit {
                event_version,
                event_tag,
            } => format!("event emit (v{event_version}, tag {event_tag})"),
            Self::CircuitReturn => "exported circuit return".to_owned(),
            Self::CrossContractCall { circuit } => format!("cross-contract call `{circuit}`"),
            Self::CommitmentOpening { function } => format!("`{function}` opening argument"),
            Self::ControlFlowGuard { effect } => format!("secret-guarded {effect}"),
            Self::UnconstrainedWitness => "no assert constraint".to_owned(),
        }
    }
}

/// One static privacy or soundness finding produced by [`audit_ir`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticFinding {
    pub rule: AuditRule,
    pub rule_id: String,
    pub severity: Severity,
    pub contract: String,
    pub circuit: String,
    pub source: String,
    pub sink: SinkKind,
    pub message: String,
    pub remediation: String,
}

/// Complete static audit report for one contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractAuditReport {
    pub contract: String,
    pub circuits_analyzed: usize,
    pub witnesses_found: Vec<String>,
    pub findings: Vec<StaticFinding>,
}

impl ContractAuditReport {
    /// Count findings at or above `min_severity`.
    #[must_use]
    pub fn count_at_least(&self, min_severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity >= min_severity)
            .count()
    }
}

/// Configuration knobs for [`audit_ir`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StaticAuditOptions {
    /// When `true`, also treat exported circuit arguments as private taint
    /// sources (`arg:<name>`) in addition to declared witnesses.
    pub taint_args: bool,
    /// Allowlist patterns suppressing expected intentional disclosures.
    ///
    /// Accepted forms:
    /// - `MP001::contract.circuit::witness:secret`
    /// - `contract.circuit::witness:secret`
    /// - `contract.circuit::secret`
    /// - `witness:secret` or `secret`
    pub allow: Vec<String>,
}

// =====================================================================
// Entry points
// =====================================================================

/// Run the static IR privacy analyzer over `ir`.
#[must_use]
pub fn audit_ir(
    contract_name: &str,
    ir: &RuntimeIr,
    opts: &StaticAuditOptions,
) -> ContractAuditReport {
    let ctx = IrCatalog::build(ir);
    let summaries = compute_circuit_summaries(ir, &ctx);

    let mut findings = Vec::new();
    let mut circuits_analyzed = 0usize;

    for circuit in &ir.circuits {
        if !circuit.exported {
            continue;
        }
        circuits_analyzed += 1;
        let mut runner = CircuitAnalyzer::new(contract_name, ir, &ctx, &summaries, opts);
        runner.analyze_exported_circuit(circuit);
        findings.extend(runner.findings);
    }

    let findings = dedup_and_filter_findings(findings, &opts.allow);
    let witnesses_found = ir.witnesses.iter().map(|w| w.name.clone()).collect();

    ContractAuditReport {
        contract: contract_name.to_owned(),
        circuits_analyzed,
        witnesses_found,
        findings,
    }
}

/// Load `runtime-ir.cbor` from `ir_path` and run [`audit_ir`].
///
/// # Errors
///
/// Returns an error if `ir_path` cannot be read or decoded as a [`RuntimeIr`].
pub fn audit_ir_path(
    contract_name: &str,
    ir_path: &Path,
    opts: &StaticAuditOptions,
) -> Result<ContractAuditReport> {
    let ir = moonproof_runtime_ir::from_path(ir_path).map_err(|e| ContractRuntimeError::Provider {
        provider: "static-audit",
        message: format!("loading {}: {e}", ir_path.display()),
    })?;
    Ok(audit_ir(contract_name, &ir, opts))
}

// =====================================================================
// Taint lattice & IR catalog
// =====================================================================

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TaintOrigin {
    source: String,
    direct: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct TaintSet {
    /// Map from `source` name -> `direct` (`true` if raw, `false` if derived).
    /// Joining `direct = true` with `direct = false` for the same source keeps
    /// `direct = true` (more severe).
    origins: BTreeMap<String, bool>,
}

impl TaintSet {
    fn singleton(source: String, direct: bool) -> Self {
        let mut origins = BTreeMap::new();
        origins.insert(source, direct);
        Self { origins }
    }

    fn is_empty(&self) -> bool {
        self.origins.is_empty()
    }

    fn union_with(&mut self, other: &Self) {
        for (src, &direct) in &other.origins {
            self.origins
                .entry(src.clone())
                .and_modify(|d| *d = *d || direct)
                .or_insert(direct);
        }
    }

    fn derived(&self) -> Self {
        Self {
            origins: self
                .origins
                .keys()
                .map(|k| (k.clone(), false))
                .collect(),
        }
    }

    fn with_field(&self, field: &str) -> Self {
        Self {
            origins: self
                .origins
                .iter()
                .map(|(k, &direct)| (format!("{k}.{field}"), direct))
                .collect(),
        }
    }

    fn origins_sorted(&self) -> Vec<TaintOrigin> {
        self.origins
            .iter()
            .map(|(source, &direct)| TaintOrigin {
                source: source.clone(),
                direct,
            })
            .collect()
    }
}

/// Abstract value tracked per variable and expression.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct AbstractVal {
    /// Confidentiality taint (cleared by cryptographic sanitizers).
    taint: TaintSet,
    /// Optional per-field confidentiality taint when constructed via `New`.
    fields: BTreeMap<String, AbstractVal>,
    /// All witness names that contributed to this value (NOT cleared by
    /// sanitizers, so `assert(hash(secret) == expected)` constrains `secret`).
    witness_deps: BTreeSet<String>,
    /// `true` when statically known to be a compile-time constant / default
    /// (used for `MP004` weak commitment opening detection).
    is_constant: bool,
}

impl AbstractVal {
    fn constant() -> Self {
        Self {
            is_constant: true,
            ..Self::default()
        }
    }

    fn witness(name: &str) -> Self {
        let mut witness_deps = BTreeSet::new();
        witness_deps.insert(name.to_owned());
        Self {
            taint: TaintSet::singleton(format!("witness:{name}"), true),
            fields: BTreeMap::new(),
            witness_deps,
            is_constant: false,
        }
    }

    fn argument(name: &str, tainted: bool) -> Self {
        let taint = if tainted {
            TaintSet::singleton(format!("arg:{name}"), true)
        } else {
            TaintSet::default()
        };
        Self {
            taint,
            fields: BTreeMap::new(),
            witness_deps: BTreeSet::new(),
            is_constant: false,
        }
    }

    /// Flatten confidentiality taint across this value and all struct fields.
    fn all_taint(&self) -> TaintSet {
        let mut out = self.taint.clone();
        for field in self.fields.values() {
            out.union_with(&field.all_taint());
        }
        out
    }

    /// Collect all witness dependencies across this value and all struct fields.
    fn all_witness_deps(&self) -> BTreeSet<String> {
        let mut out = self.witness_deps.clone();
        for field in self.fields.values() {
            out.extend(field.all_witness_deps());
        }
        out
    }

    /// Return a derived (non-direct) copy of this value's taint and witness deps.
    fn derive(&self) -> Self {
        Self {
            taint: self.all_taint().derived(),
            fields: BTreeMap::new(),
            witness_deps: self.all_witness_deps(),
            is_constant: self.is_constant,
        }
    }

    /// Produce a sanitized output (clears confidentiality taint, keeps witness
    /// dependencies so downstream asserts still constrain the witness).
    fn sanitized_from(inputs: &[AbstractVal]) -> Self {
        let mut deps = BTreeSet::new();
        let mut all_const = true;
        for v in inputs {
            deps.extend(v.all_witness_deps());
            all_const &= v.is_constant;
        }
        Self {
            taint: TaintSet::default(),
            fields: BTreeMap::new(),
            witness_deps: deps,
            is_constant: all_const,
        }
    }

    /// Join two values from control-flow branches.
    fn join(&self, other: &Self) -> Self {
        let mut taint = self.taint.clone();
        taint.union_with(&other.taint);
        let mut fields = self.fields.clone();
        for (k, v) in &other.fields {
            fields
                .entry(k.clone())
                .and_modify(|existing| *existing = existing.join(v))
                .or_insert_with(|| v.clone());
        }
        let mut witness_deps = self.witness_deps.clone();
        witness_deps.extend(other.witness_deps.iter().cloned());
        Self {
            taint,
            fields,
            witness_deps,
            is_constant: self.is_constant && other.is_constant,
        }
    }

    fn field_access(&self, field: &str) -> Self {
        if let Some(sub) = self.fields.get(field) {
            return sub.clone();
        }
        Self {
            taint: self.taint.with_field(field),
            fields: BTreeMap::new(),
            witness_deps: self.witness_deps.clone(),
            is_constant: self.is_constant,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct CircuitKey {
    name: String,
    uniq: Option<u64>,
}

struct IrCatalog {
    witness_names: BTreeSet<String>,
    native_host_by_name: BTreeMap<(String, Option<u64>), String>,
    native_host_fallback: BTreeMap<String, String>,
    circuit_by_key: BTreeMap<CircuitKey, usize>,
    circuit_fallback: BTreeMap<String, usize>,
}

impl IrCatalog {
    fn build(ir: &RuntimeIr) -> Self {
        let witness_names = ir.witnesses.iter().map(|w| w.name.clone()).collect();
        let mut native_host_by_name = BTreeMap::new();
        let mut native_host_fallback = BTreeMap::new();
        for n in &ir.natives {
            native_host_by_name.insert((n.name.clone(), n.internal_uniq), n.host_symbol.clone());
            native_host_fallback
                .entry(n.name.clone())
                .or_insert_with(|| n.host_symbol.clone());
        }
        let mut circuit_by_key = BTreeMap::new();
        let mut circuit_fallback = BTreeMap::new();
        for (idx, c) in ir.circuits.iter().enumerate() {
            circuit_by_key.insert(
                CircuitKey {
                    name: c.name.clone(),
                    uniq: c.internal_uniq,
                },
                idx,
            );
            circuit_fallback.entry(c.name.clone()).or_insert(idx);
        }
        Self {
            witness_names,
            native_host_by_name,
            native_host_fallback,
            circuit_by_key,
            circuit_fallback,
        }
    }

    fn is_witness(&self, name: &str) -> bool {
        self.witness_names.contains(name)
    }

    fn native_symbol(&self, name: &str, uniq: Option<u64>) -> Option<&str> {
        if let Some(sym) = self.native_host_by_name.get(&(name.to_owned(), uniq)) {
            return Some(sym.as_str());
        }
        self.native_host_fallback.get(name).map(String::as_str)
    }

    fn resolve_circuit<'a>(
        &self,
        ir: &'a RuntimeIr,
        name: &str,
        uniq: Option<u64>,
    ) -> Option<(usize, &'a CircuitBody)> {
        let key = CircuitKey {
            name: name.to_owned(),
            uniq,
        };
        let idx = self
            .circuit_by_key
            .get(&key)
            .or_else(|| self.circuit_fallback.get(name))
            .copied()?;
        ir.circuits.get(idx).map(|c| (idx, c))
    }
}

/// Cryptographic one-way primitives that clear confidentiality taint on output.
fn is_one_way_sanitizer(name: &str) -> bool {
    matches!(
        name,
        "persistentHash"
            | "transientHash"
            | "keccak256"
            | "sha512"
            | "hashToCurve"
            | "coinCommitment"
            | "merkleTreePathRoot"
            | "merkleTreePathRootNoLeafHash"
            | "ecMulGenerator"
            | "secp256k1MulGenerator"
            | "secp256r1MulGenerator"
            | "curve25519MulGenerator"
    )
}

/// Commitment primitives whose second argument is the blinding randomness.
fn is_commitment_primitive(name: &str) -> bool {
    matches!(name, "persistentCommit" | "transientCommit")
}

// =====================================================================
// Inter-procedural fixed-point circuit summaries
// =====================================================================

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct CircuitSummary {
    /// Which parameter indices flow into the return value without sanitization
    /// (`param_idx -> direct`).
    return_taint_from_param: BTreeMap<usize, bool>,
    /// Direct/derived taint from witnesses invoked inside the helper itself.
    return_taint_from_witness: TaintSet,
    /// Which parameter indices contribute to `witness_deps` of the return value.
    return_deps_from_param: BTreeSet<usize>,
    /// Witness names invoked inside the helper that flow to its return value.
    return_deps_from_witness: BTreeSet<String>,
    /// Which parameter indices flow into an `assert` inside the helper.
    constrained_params: BTreeSet<usize>,
    /// Which parameter indices reach a public sink inside the helper.
    sink_params: BTreeMap<usize, (bool, SinkKind)>,
    /// Whether this helper performs any observable public side effect.
    has_public_effect: bool,
    /// Whether this helper returns a constant when all args are constant.
    returns_const_from_const: bool,
}

fn compute_circuit_summaries(ir: &RuntimeIr, ctx: &IrCatalog) -> Vec<CircuitSummary> {
    let mut summaries = vec![CircuitSummary::default(); ir.circuits.len()];
    // Fixed-point iteration bounded by circuit count + 2 (Compact circuits are acyclic).
    let max_iters = ir.circuits.len().min(16) + 2;
    for _ in 0..max_iters {
        let mut changed = false;
        for (idx, circuit) in ir.circuits.iter().enumerate() {
            let next = summarize_circuit(ir, ctx, &summaries, circuit);
            if next != summaries[idx] {
                summaries[idx] = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    summaries
}

fn summarize_circuit(
    ir: &RuntimeIr,
    ctx: &IrCatalog,
    summaries: &[CircuitSummary],
    circuit: &CircuitBody,
) -> CircuitSummary {
    let opts = StaticAuditOptions::default();
    let mut analyzer = CircuitAnalyzer::new("", ir, ctx, summaries, &opts);
    analyzer.circuit_name.clone_from(&circuit.name);
    analyzer.in_summary_mode = true;

    for (i, arg) in circuit.arguments.iter().enumerate() {
        let mut v = AbstractVal::default();
        let tag = format!("__param:{i}");
        v.taint = TaintSet::singleton(tag.clone(), true);
        v.witness_deps.insert(tag);
        v.is_constant = true;
        analyzer.env.insert(arg.name.clone(), v);
    }

    let ret = analyzer.eval_stmt(&circuit.body);

    let mut summary = CircuitSummary {
        has_public_effect: analyzer.saw_public_effect,
        returns_const_from_const: ret.is_constant,
        ..CircuitSummary::default()
    };

    for origin in ret.all_taint().origins_sorted() {
        if let Some(idx) = parse_param_tag(&origin.source) {
            summary
                .return_taint_from_param
                .entry(idx)
                .and_modify(|d| *d = *d || origin.direct)
                .or_insert(origin.direct);
        } else {
            summary
                .return_taint_from_witness
                .union_with(&TaintSet::singleton(origin.source, origin.direct));
        }
    }

    for dep in ret.all_witness_deps() {
        if let Some(idx) = parse_param_tag(&dep) {
            summary.return_deps_from_param.insert(idx);
        } else {
            summary.return_deps_from_witness.insert(dep);
        }
    }

    for dep in &analyzer.constrained_witnesses {
        if let Some(idx) = parse_param_tag(dep) {
            summary.constrained_params.insert(idx);
        }
    }

    for finding in &analyzer.findings {
        if matches!(
            finding.rule,
            AuditRule::DirectWitnessDisclosure | AuditRule::DerivedWitnessDisclosure
        ) {
            if let Some(idx) = parse_param_tag(&finding.source) {
                let direct = finding.rule == AuditRule::DirectWitnessDisclosure;
                summary
                    .sink_params
                    .entry(idx)
                    .and_modify(|(d, _)| *d = *d || direct)
                    .or_insert((direct, finding.sink.clone()));
            }
        }
    }

    summary
}

fn parse_param_tag(tag: &str) -> Option<usize> {
    let rest = tag.strip_prefix("__param:")?;
    let head = rest.split('.').next()?;
    head.parse::<usize>().ok()
}

// =====================================================================
// Intra-procedural taint & information-flow walker
// =====================================================================

struct CircuitAnalyzer<'a> {
    contract_name: &'a str,
    circuit_name: String,
    ir: &'a RuntimeIr,
    ctx: &'a IrCatalog,
    summaries: &'a [CircuitSummary],
    opts: &'a StaticAuditOptions,
    in_summary_mode: bool,
    env: BTreeMap<String, AbstractVal>,
    pc_taint: TaintSet,
    invoked_witnesses: BTreeSet<String>,
    constrained_witnesses: BTreeSet<String>,
    saw_public_effect: bool,
    findings: Vec<StaticFinding>,
}

impl<'a> CircuitAnalyzer<'a> {
    fn new(
        contract_name: &'a str,
        ir: &'a RuntimeIr,
        ctx: &'a IrCatalog,
        summaries: &'a [CircuitSummary],
        opts: &'a StaticAuditOptions,
    ) -> Self {
        Self {
            contract_name,
            circuit_name: String::new(),
            ir,
            ctx,
            summaries,
            opts,
            in_summary_mode: false,
            env: BTreeMap::new(),
            pc_taint: TaintSet::default(),
            invoked_witnesses: BTreeSet::new(),
            constrained_witnesses: BTreeSet::new(),
            saw_public_effect: false,
            findings: Vec::new(),
        }
    }

    fn analyze_exported_circuit(&mut self, circuit: &CircuitBody) {
        self.circuit_name.clone_from(&circuit.name);
        for arg in &circuit.arguments {
            self.env.insert(
                arg.name.clone(),
                AbstractVal::argument(&arg.name, self.opts.taint_args),
            );
        }

        let ret = self.eval_stmt(&circuit.body);

        // Exported circuit return value is publicly visible to callers/on-chain.
        self.check_public_sink(&ret, &SinkKind::CircuitReturn);

        // MP005: report witnesses invoked in this circuit that never flowed
        // into any `assert` constraint.
        let unconstrained: Vec<String> = self
            .invoked_witnesses
            .difference(&self.constrained_witnesses)
            .cloned()
            .collect();
        for witness in unconstrained {
            self.push_finding(
                AuditRule::UnconstrainedWitness,
                format!("witness:{witness}"),
                SinkKind::UnconstrainedWitness,
                format!(
                    "witness `{witness}` in `{}.{}` is never constrained by an `assert`; a malicious prover can supply any value",
                    self.contract_name, self.circuit_name
                ),
                format!(
                    "Constrain `{witness}` (or a commitment/hash derived from it) with `assert(...)` against ledger state or public inputs."
                ),
            );
        }
    }

    fn eval_stmt(&mut self, stmt: &Statement) -> AbstractVal {
        match stmt {
            Statement::Seq { items } => {
                let mut last = AbstractVal::constant();
                for item in items {
                    last = self.eval_stmt(item);
                }
                last
            }
            Statement::Const { binding, value } => {
                let v = self.eval_expr(value);
                self.env.insert(binding.name.clone(), v);
                AbstractVal::constant()
            }
            Statement::ConstDestructure { bindings } => {
                for b in bindings {
                    self.env.insert(b.name.clone(), AbstractVal::constant());
                }
                AbstractVal::constant()
            }
            Statement::If { cond, then, r#else } => self.eval_if_stmt(cond, then, r#else.as_deref()),
            Statement::Expr { value } => self.eval_expr(value),
            Statement::Unimplemented | Statement::Noop => AbstractVal::constant(),
        }
    }

    fn eval_if_stmt(
        &mut self,
        cond: &Expression,
        then_stmt: &Statement,
        else_stmt: Option<&Statement>,
    ) -> AbstractVal {
        let cond_val = self.eval_expr(cond);
        let saved_pc = self.pc_taint.clone();
        self.pc_taint.union_with(&cond_val.all_taint());

        let base_env = self.env.clone();
        let then_val = self.eval_stmt(then_stmt);
        let then_env = std::mem::replace(&mut self.env, base_env);

        let else_val = else_stmt.map_or_else(AbstractVal::constant, |e| self.eval_stmt(e));
        let else_env = std::mem::take(&mut self.env);

        self.env = join_envs(&then_env, &else_env);
        self.pc_taint = saved_pc;

        let mut merged = then_val.join(&else_val);
        merged.witness_deps.extend(cond_val.all_witness_deps());
        merged
    }

    fn eval_expr(&mut self, expr: &Expression) -> AbstractVal {
        match expr {
            Expression::Literal { .. }
            | Expression::Default { .. }
            | Expression::EnumRef { .. }
            | Expression::Unimplemented => AbstractVal::constant(),
            Expression::Var { name } => self.env.get(name).cloned().unwrap_or_default(),
            Expression::If { cond, then, r#else } => self.eval_if_expr(cond, then, r#else),
            Expression::EltRef { value, field, .. } => self.eval_expr(value).field_access(field),
            Expression::Tuple { items } | Expression::Vector { items } => {
                let mut acc = AbstractVal::constant();
                for item in items {
                    let v = self.eval_expr(&item.value);
                    acc = acc.join(&v);
                }
                acc
            }
            Expression::TupleRef { value, .. }
            | Expression::TupleSlice { value, .. }
            | Expression::Not { value }
            | Expression::Cast { value, .. }
            | Expression::SafeCast { value, .. }
            | Expression::DowncastUnsigned { value, .. }
            | Expression::FieldToBytes { value, .. }
            | Expression::CastToField { value, .. }
            | Expression::CastFromField { value, .. }
            | Expression::CastFromBytes { value, .. }
            | Expression::VectorToBytes { value, .. }
            | Expression::BytesToVector { value, .. }
            | Expression::CastFromEnum { value, .. }
            | Expression::CastToEnum { value, .. } => self.eval_expr(value).derive(),
            Expression::VectorRef { value, index, .. }
            | Expression::BytesRef { value, index, .. } => {
                let v = self.eval_expr(value);
                let i = self.eval_expr(index);
                v.join(&i).derive()
            }
            Expression::VectorSlice { value, start, .. }
            | Expression::BytesSlice { value, start, .. } => {
                let v = self.eval_expr(value);
                let s = self.eval_expr(start);
                v.join(&s).derive()
            }
            Expression::Binop { left, right, .. }
            | Expression::Eq { left, right, .. }
            | Expression::Neq { left, right, .. }
            | Expression::And { left, right }
            | Expression::Or { left, right } => {
                let l = self.eval_expr(left);
                let r = self.eval_expr(right);
                l.join(&r).derive()
            }
            Expression::Assign { name, value } => {
                let v = self.eval_expr(value);
                self.env.insert(name.clone(), v.clone());
                v
            }
            Expression::Seq { items } => {
                let mut last = AbstractVal::constant();
                for item in items {
                    last = self.eval_expr(item);
                }
                last
            }
            Expression::New { of_type, arguments } => self.eval_new(of_type, arguments),
            Expression::Assert { cond, .. } => {
                let c = self.eval_expr(cond);
                self.constrained_witnesses.extend(c.all_witness_deps());
                AbstractVal::constant()
            }
            Expression::Call {
                function,
                function_uniq,
                arguments,
            } => self.eval_call(function, *function_uniq, arguments),
            Expression::AdtOp(inv) => self.eval_adt_op(inv),
            Expression::Emit {
                event_version,
                event_tag,
                payload,
                vm_ops,
                ..
            } => self.eval_emit(*event_version, *event_tag, payload, vm_ops),
            Expression::ContractCall {
                circuit,
                address,
                arguments,
                ..
            } => self.eval_contract_call(circuit, address, arguments),
            Expression::Fold {
                function,
                initial,
                arguments,
                ..
            } => self.eval_fold(function, initial, arguments),
            Expression::Map {
                function,
                arguments,
                ..
            } => self.eval_map(function, arguments),
        }
    }

    fn eval_if_expr(
        &mut self,
        cond: &Expression,
        then_expr: &Expression,
        else_expr: &Expression,
    ) -> AbstractVal {
        let cond_val = self.eval_expr(cond);
        let saved_pc = self.pc_taint.clone();
        self.pc_taint.union_with(&cond_val.all_taint());

        let base_env = self.env.clone();
        let then_val = self.eval_expr(then_expr);
        let then_env = std::mem::replace(&mut self.env, base_env);

        let else_val = self.eval_expr(else_expr);
        let else_env = std::mem::take(&mut self.env);

        self.env = join_envs(&then_env, &else_env);
        self.pc_taint = saved_pc;

        let mut merged = then_val.join(&else_val);
        // Secret-dependent ternary selection derives from the condition.
        merged.taint.union_with(&cond_val.all_taint().derived());
        merged.witness_deps.extend(cond_val.all_witness_deps());
        merged
    }

    fn eval_new(
        &mut self,
        of_type: &moonproof_runtime_ir::ir::TypeDescriptor,
        arguments: &[Expression],
    ) -> AbstractVal {
        let vals: Vec<AbstractVal> = arguments.iter().map(|a| self.eval_expr(a)).collect();
        let mut fields = BTreeMap::new();
        let mut deps = BTreeSet::new();
        let mut all_const = true;
        if let moonproof_runtime_ir::ir::TypeDescriptor::Struct { elements, .. } = of_type {
            for (elt, val) in elements.iter().zip(&vals) {
                deps.extend(val.all_witness_deps());
                all_const &= val.is_constant;
                fields.insert(elt.name.clone(), val.clone());
            }
            return AbstractVal {
                taint: TaintSet::default(),
                fields,
                witness_deps: deps,
                is_constant: all_const,
            };
        }
        let mut merged = AbstractVal::constant();
        for v in vals {
            merged = merged.join(&v);
        }
        merged
    }

    fn eval_call(
        &mut self,
        function: &str,
        function_uniq: Option<u64>,
        arguments: &[Expression],
    ) -> AbstractVal {
        let arg_vals: Vec<AbstractVal> = arguments.iter().map(|a| self.eval_expr(a)).collect();
        self.apply_call(function, function_uniq, &arg_vals)
    }

    fn apply_call(
        &mut self,
        function: &str,
        function_uniq: Option<u64>,
        arg_vals: &[AbstractVal],
    ) -> AbstractVal {
        // 1. User-declared witness call -> primary taint source!
        if self.ctx.is_witness(function) {
            self.invoked_witnesses.insert(function.to_owned());
            return AbstractVal::witness(function);
        }

        // 2. Native stdlib call (check both Compact name and resolved host symbol).
        let host_sym = self
            .ctx
            .native_symbol(function, function_uniq)
            .unwrap_or(function);

        if is_commitment_primitive(function) || is_commitment_primitive(host_sym) {
            return self.eval_commitment_call(host_sym, arg_vals);
        }
        if is_one_way_sanitizer(function) || is_one_way_sanitizer(host_sym) {
            return AbstractVal::sanitized_from(arg_vals);
        }
        if matches!(host_sym, "createZswapOutput" | "createZswapInput") {
            for arg in arg_vals {
                self.constrained_witnesses.extend(arg.all_witness_deps());
            }
            return AbstractVal::constant();
        }
        if host_sym == "ownPublicKey" {
            return AbstractVal::default();
        }

        // 3. Internal helper circuit call via inter-procedural summary.
        if let Some((idx, _)) = self.ctx.resolve_circuit(self.ir, function, function_uniq) {
            if let Some(summary) = self.summaries.get(idx).cloned() {
                return self.apply_circuit_summary(&summary, arg_vals);
            }
        }

        // 4. Unknown or non-sanitizing native (e.g. ecAdd, ecMul, degradeToTransient):
        // propagate derived taint from all arguments.
        let mut combined = AbstractVal::constant();
        for arg in arg_vals {
            combined = combined.join(arg);
        }
        combined.derive()
    }

    fn eval_commitment_call(&mut self, func: &str, arg_vals: &[AbstractVal]) -> AbstractVal {
        // persistentCommit(value, opening) / transientCommit(value, opening)
        let value_arg = arg_vals.first();
        let opening_arg = arg_vals.get(1);

        let value_tainted = value_arg.is_some_and(|v| !v.all_taint().is_empty());
        let weak_opening = opening_arg.is_some_and(|o| o.is_constant);

        if weak_opening && value_tainted {
            let sources =
                value_arg.map_or_default(|v| v.all_taint().origins_sorted());
            for origin in sources {
                self.push_finding(
                    AuditRule::WeakCommitmentRandomness,
                    origin.source.clone(),
                    SinkKind::CommitmentOpening {
                        function: func.to_owned(),
                    },
                    format!(
                        "`{func}` in `{}.{}` commits `{}` with a constant or default opening, breaking hiding",
                        self.contract_name, self.circuit_name, origin.source
                    ),
                    format!(
                        "Pass secret witness randomness as the opening argument to `{func}` instead of a constant/default value."
                    ),
                );
            }
            // Do NOT sanitize when the commitment opening is constant/weak.
            let mut combined = AbstractVal::constant();
            for arg in arg_vals {
                combined = combined.join(arg);
            }
            return combined.derive();
        }

        // Strong commitment with non-constant opening sanitizes confidentiality taint.
        AbstractVal::sanitized_from(arg_vals)
    }

    fn apply_circuit_summary(
        &mut self,
        summary: &CircuitSummary,
        arg_vals: &[AbstractVal],
    ) -> AbstractVal {
        if summary.has_public_effect {
            self.saw_public_effect = true;
            self.check_implicit_flow("helper circuit public effect");
        }
        for &param_idx in &summary.constrained_params {
            if let Some(arg) = arg_vals.get(param_idx) {
                self.constrained_witnesses.extend(arg.all_witness_deps());
            }
        }
        for (&param_idx, &(direct, ref sink)) in &summary.sink_params {
            if let Some(arg) = arg_vals.get(param_idx) {
                let effective = if direct { arg.clone() } else { arg.derive() };
                self.check_public_sink(&effective, sink);
            }
        }

        let mut ret = AbstractVal {
            taint: summary.return_taint_from_witness.clone(),
            fields: BTreeMap::new(),
            witness_deps: summary.return_deps_from_witness.clone(),
            is_constant: summary.returns_const_from_const
                && arg_vals.iter().all(|a| a.is_constant),
        };
        for (&param_idx, &direct) in &summary.return_taint_from_param {
            if let Some(arg) = arg_vals.get(param_idx) {
                let t = if direct {
                    arg.all_taint()
                } else {
                    arg.all_taint().derived()
                };
                ret.taint.union_with(&t);
            }
        }
        for &param_idx in &summary.return_deps_from_param {
            if let Some(arg) = arg_vals.get(param_idx) {
                ret.witness_deps.extend(arg.all_witness_deps());
            }
        }
        ret
    }

    fn eval_adt_op(&mut self, inv: &AdtOpInvocation) -> AbstractVal {
        let mut operand_deps = BTreeSet::new();
        let sink = SinkKind::LedgerOp {
            field: inv.field.clone(),
            adt: inv.adt.clone(),
            operation: inv.operation.clone(),
        };

        for elem in &inv.field_path {
            if let PathElement::Expr { value, .. } = elem {
                let v = self.eval_expr(value);
                operand_deps.extend(v.all_witness_deps());
                self.check_public_sink(&v, &sink);
            }
        }
        for arg in &inv.arguments {
            let v = self.eval_expr(arg);
            operand_deps.extend(v.all_witness_deps());
            self.check_public_sink(&v, &sink);
        }

        // Also inspect VM instructions for `{"vm": "ref", "value": <Expression>}`
        // (and `{"vm": "ref", "name": "..."}`) operands — essential for both
        // lifted contracts and fork IR where ledger keys/values live in `vm_ops`.
        let mut vm_exprs = Vec::new();
        let mut vm_names = BTreeSet::new();
        collect_vm_refs(&inv.vm_ops, &mut vm_exprs, &mut vm_names);
        for expr in vm_exprs {
            let v = self.eval_expr(&expr);
            operand_deps.extend(v.all_witness_deps());
            self.check_public_sink(&v, &sink);
        }
        for name in vm_names {
            if let Some(v) = self.env.get(&name).cloned() {
                operand_deps.extend(v.all_witness_deps());
                self.check_public_sink(&v, &sink);
            }
        }

        if is_mutating_adt_op(inv) {
            self.saw_public_effect = true;
            self.check_implicit_flow(&sink.describe());
        }

        // Return value from a public ledger op is public (untainted), but keeps
        // operand witness deps so `assert(tree.checkRoot(root_from_witness))`
        // constrains the witness!
        AbstractVal {
            taint: TaintSet::default(),
            fields: BTreeMap::new(),
            witness_deps: operand_deps,
            is_constant: false,
        }
    }

    fn eval_emit(
        &mut self,
        event_version: u32,
        event_tag: u32,
        payload: &Expression,
        vm_ops: &[VmInstr],
    ) -> AbstractVal {
        let sink = SinkKind::EventEmit {
            event_version,
            event_tag,
        };
        let payload_val = self.eval_expr(payload);
        self.check_public_sink(&payload_val, &sink);

        let mut vm_exprs = Vec::new();
        let mut vm_names = BTreeSet::new();
        collect_vm_refs(vm_ops, &mut vm_exprs, &mut vm_names);
        for expr in vm_exprs {
            let v = self.eval_expr(&expr);
            self.check_public_sink(&v, &sink);
        }
        for name in vm_names {
            if let Some(v) = self.env.get(&name).cloned() {
                self.check_public_sink(&v, &sink);
            }
        }

        self.saw_public_effect = true;
        self.check_implicit_flow(&sink.describe());
        AbstractVal::constant()
    }

    fn eval_contract_call(
        &mut self,
        circuit: &str,
        address: &Expression,
        arguments: &[Expression],
    ) -> AbstractVal {
        let sink = SinkKind::CrossContractCall {
            circuit: circuit.to_owned(),
        };
        let addr_val = self.eval_expr(address);
        self.check_public_sink(&addr_val, &sink);

        let mut deps = addr_val.all_witness_deps();
        for arg in arguments {
            let v = self.eval_expr(arg);
            deps.extend(v.all_witness_deps());
            self.check_public_sink(&v, &sink);
        }

        self.saw_public_effect = true;
        self.check_implicit_flow(&sink.describe());

        AbstractVal {
            taint: TaintSet::default(),
            fields: BTreeMap::new(),
            witness_deps: deps,
            is_constant: false,
        }
    }

    fn eval_fold(
        &mut self,
        function: &RuntimeValue,
        initial: &RuntimeValue,
        arguments: &[RuntimeValue],
    ) -> AbstractVal {
        let mut acc = extract_wrapped_expr(initial).map_or_default(|e| self.eval_expr(&e));
        let arg_vals: Vec<AbstractVal> = arguments
            .iter()
            .map(|a| extract_wrapped_expr(a).map_or_default(|e| self.eval_expr(&e)))
            .collect();

        // Run two abstract iterations to reach a fixed point over the fold accumulator.
        for _ in 0..2 {
            let mut call_args = Vec::with_capacity(1 + arg_vals.len());
            call_args.push(acc.clone());
            call_args.extend(arg_vals.iter().cloned());
            let next = self.eval_higher_order_fn(function, &call_args);
            acc = acc.join(&next);
        }
        acc
    }

    fn eval_map(&mut self, function: &RuntimeValue, arguments: &[RuntimeValue]) -> AbstractVal {
        let arg_vals: Vec<AbstractVal> = arguments
            .iter()
            .map(|a| extract_wrapped_expr(a).map_or_default(|e| self.eval_expr(&e)))
            .collect();
        self.eval_higher_order_fn(function, &arg_vals)
    }

    fn eval_higher_order_fn(
        &mut self,
        function: &RuntimeValue,
        call_args: &[AbstractVal],
    ) -> AbstractVal {
        let Some(obj) = function.as_object() else {
            return AbstractVal::default();
        };
        let kind = obj.get("kind").and_then(RuntimeValue::as_str);
        match kind {
            Some("fref") => {
                let name = obj
                    .get("name")
                    .and_then(RuntimeValue::as_str)
                    .unwrap_or_default();
                let uniq = obj.get("uniq").and_then(RuntimeValue::as_u64);
                self.apply_call(name, uniq, call_args)
            }
            Some("lambda") => {
                let arg_names: Vec<String> = obj
                    .get("arguments")
                    .and_then(RuntimeValue::as_array)
                    .map_or_default(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                item.as_object()
                                    .and_then(|o| o.get("name"))
                                    .and_then(RuntimeValue::as_str)
                                    .or_else(|| item.as_str())
                                    .map(str::to_owned)
                            })
                            .collect()
                    });
                let body = obj
                    .get("body")
                    .and_then(|v| serde_json::to_value(v).ok())
                    .and_then(|jv| serde_json::from_value::<Statement>(jv).ok());
                let Some(body) = body else {
                    let mut combined = AbstractVal::constant();
                    for a in call_args {
                        combined = combined.join(a);
                    }
                    return combined.derive();
                };
                let saved_env = self.env.clone();
                for (name, val) in arg_names.into_iter().zip(call_args.iter().cloned()) {
                    self.env.insert(name, val);
                }
                let res = self.eval_stmt(&body);
                self.env = saved_env;
                res
            }
            _ => {
                let mut combined = AbstractVal::constant();
                for a in call_args {
                    combined = combined.join(a);
                }
                combined.derive()
            }
        }
    }

    fn check_public_sink(&mut self, val: &AbstractVal, sink: &SinkKind) {
        let taint = val.all_taint();
        if taint.is_empty() {
            return;
        }
        let sink_desc = sink.describe();
        for origin in taint.origins_sorted() {
            let (rule, verb, remediation) = if origin.direct {
                (
                    AuditRule::DirectWitnessDisclosure,
                    "flows directly into",
                    "Hash or commit this secret (`persistentHash` / `persistentCommit` with secret randomness) before passing it to public ledger state, events, or returns.",
                )
            } else {
                (
                    AuditRule::DerivedWitnessDisclosure,
                    "derives a value that flows into",
                    "Ensure secret-derived values pass through a one-way cryptographic primitive (`persistentHash`, `transientHash`, `persistentCommit`) before reaching a public sink.",
                )
            };
            self.push_finding(
                rule,
                origin.source.clone(),
                sink.clone(),
                format!(
                    "`{}` {verb} {sink_desc} in `{}.{}`",
                    origin.source, self.contract_name, self.circuit_name
                ),
                remediation.to_owned(),
            );
        }
    }

    fn check_implicit_flow(&mut self, effect: &str) {
        if self.in_summary_mode || self.pc_taint.is_empty() {
            return;
        }
        for origin in self.pc_taint.origins_sorted() {
            self.push_finding(
                AuditRule::ImplicitControlFlowLeak,
                origin.source.clone(),
                SinkKind::ControlFlowGuard {
                    effect: effect.to_owned(),
                },
                format!(
                    "secret-dependent branch on `{}` guards public side effect ({effect}) in `{}.{}`",
                    origin.source, self.contract_name, self.circuit_name
                ),
                "Avoid branching public ledger writes, emits, or cross-contract calls on secret witness conditions, or make both branches perform uniform public operations.".to_owned(),
            );
        }
    }

    fn push_finding(
        &mut self,
        rule: AuditRule,
        source: String,
        sink: SinkKind,
        message: String,
        remediation: String,
    ) {
        self.findings.push(StaticFinding {
            rule,
            rule_id: rule.id().to_owned(),
            severity: rule.default_severity(),
            contract: self.contract_name.to_owned(),
            circuit: self.circuit_name.clone(),
            source,
            sink,
            message,
            remediation,
        });
    }
}

fn join_envs(
    a: &BTreeMap<String, AbstractVal>,
    b: &BTreeMap<String, AbstractVal>,
) -> BTreeMap<String, AbstractVal> {
    let mut out = a.clone();
    for (k, v) in b {
        out.entry(k.clone())
            .and_modify(|existing| *existing = existing.join(v))
            .or_insert_with(|| v.clone());
    }
    out
}

fn extract_wrapped_expr(val: &RuntimeValue) -> Option<Expression> {
    let inner = val.as_object()?.get("value")?;
    let jv = serde_json::to_value(inner).ok()?;
    serde_json::from_value(jv).ok()
}

fn collect_vm_refs(
    vm_ops: &[VmInstr],
    exprs: &mut Vec<Expression>,
    names: &mut BTreeSet<String>,
) {
    for instr in vm_ops {
        for v in instr.0.values() {
            collect_vm_refs_value(v, exprs, names);
        }
    }
}

fn collect_vm_refs_value(
    val: &RuntimeValue,
    exprs: &mut Vec<Expression>,
    names: &mut BTreeSet<String>,
) {
    match val {
        RuntimeValue::Object(map) => {
            if map.get("vm").and_then(RuntimeValue::as_str) == Some("ref") {
                if let Some(name) = map.get("name").and_then(RuntimeValue::as_str) {
                    names.insert(name.to_owned());
                }
                if let Some(inner) = map.get("value") {
                    if let Some(expr) = serde_json::to_value(inner)
                        .ok()
                        .and_then(|jv| serde_json::from_value::<Expression>(jv).ok())
                    {
                        exprs.push(expr);
                        return;
                    }
                }
            }
            for child in map.values() {
                collect_vm_refs_value(child, exprs, names);
            }
        }
        RuntimeValue::Array(items) => {
            for item in items {
                collect_vm_refs_value(item, exprs, names);
            }
        }
        _ => {}
    }
}

fn is_mutating_adt_op(inv: &AdtOpInvocation) -> bool {
    if inv.adt == "Kernel" {
        return matches!(
            inv.operation.as_str(),
            "mintShielded"
                | "mintUnshielded"
                | "sendUnshielded"
                | "receiveUnshielded"
                | "claimZswapNullifier"
                | "claimZswapCoinSpend"
                | "claimZswapCoinReceive"
                | "claimContractCall"
                | "checkpoint"
        );
    }
    !matches!(
        inv.operation.as_str(),
        "read"
            | "lookup"
            | "member"
            | "isEmpty"
            | "size"
            | "length"
            | "head"
            | "checkRoot"
            | "isFull"
            | "lessThan"
    )
}

fn dedup_and_filter_findings(
    findings: Vec<StaticFinding>,
    allow: &[String],
) -> Vec<StaticFinding> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in findings {
        if is_allowed(&f, allow) {
            continue;
        }
        let key = (
            f.rule,
            f.contract.clone(),
            f.circuit.clone(),
            f.source.clone(),
            f.sink.clone(),
        );
        if seen.insert(key) {
            out.push(f);
        }
    }
    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.rule_id.cmp(&b.rule_id))
            .then_with(|| a.contract.cmp(&b.contract))
            .then_with(|| a.circuit.cmp(&b.circuit))
            .then_with(|| a.source.cmp(&b.source))
    });
    out
}

fn is_allowed(f: &StaticFinding, allow: &[String]) -> bool {
    if allow.is_empty() {
        return false;
    }
    let bare_source = f
        .source
        .strip_prefix("witness:")
        .or_else(|| f.source.strip_prefix("arg:"))
        .unwrap_or(&f.source);
    let root_source = bare_source.split('.').next().unwrap_or(bare_source);

    let candidates = [
        format!("{}::{}.{}::{}", f.rule_id, f.contract, f.circuit, f.source),
        format!(
            "{}::{}.{}::{bare_source}",
            f.rule_id, f.contract, f.circuit
        ),
        format!("{}::{}.{}::{root_source}", f.rule_id, f.contract, f.circuit),
        format!("{}::{}", f.rule_id, f.source),
        format!("{}::{bare_source}", f.rule_id),
        format!("{}.{}::{}", f.contract, f.circuit, f.source),
        format!("{}.{}::{bare_source}", f.contract, f.circuit),
        format!("{}.{}::{root_source}", f.contract, f.circuit),
        f.source.clone(),
        bare_source.to_owned(),
        root_source.to_owned(),
    ];

    allow
        .iter()
        .any(|pat| candidates.iter().any(|c| c == pat))
}

// =====================================================================
// Output formatters (Human, JSON, SARIF 2.1.0)
// =====================================================================

/// Format one or more contract audit reports for terminal display.
#[must_use]
pub fn format_human(reports: &[ContractAuditReport]) -> String {
    let mut out = String::new();
    let total_circuits: usize = reports.iter().map(|r| r.circuits_analyzed).sum();
    let total_findings: usize = reports.iter().map(|r| r.findings.len()).sum();
    let high: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::High)
        .count();
    let medium: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::Medium)
        .count();
    let low: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::Low)
        .count();

    let _ = writeln!(
        out,
        "Static privacy audit: {} contract(s), {} exported circuit(s), {} finding(s) ({high} high, {medium} medium, {low} low)",
        reports.len(),
        total_circuits,
        total_findings
    );

    for report in reports {
        if report.findings.is_empty() {
            let _ = writeln!(
                out,
                "  [PASS] {} ({} circuit(s), {} witness(es))",
                report.contract,
                report.circuits_analyzed,
                report.witnesses_found.len()
            );
            continue;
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
            let _ = writeln!(out, "             {}", f.message);
            let _ = writeln!(out, "             fix: {}", f.remediation);
        }
    }
    out
}

/// Format one or more contract audit reports as structured JSON.
#[must_use]
pub fn format_json(reports: &[ContractAuditReport]) -> serde_json::Value {
    let high: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::High)
        .count();
    let medium: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::Medium)
        .count();
    let low: usize = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::Low)
        .count();
    serde_json::json!({
        "schema_version": 1,
        "summary": {
            "contracts": reports.len(),
            "circuits_analyzed": reports.iter().map(|r| r.circuits_analyzed).sum::<usize>(),
            "findings_total": high + medium + low,
            "high": high,
            "medium": medium,
            "low": low,
        },
        "contracts": reports,
    })
}

/// Format one or more contract audit reports as SARIF 2.1.0 for GitHub Code
/// Scanning and IDE diagnostic integrations.
#[must_use]
pub fn format_sarif(reports: &[ContractAuditReport]) -> serde_json::Value {
    let rules: Vec<serde_json::Value> = AuditRule::ALL
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id(),
                "name": r.slug(),
                "shortDescription": { "text": r.short_description() },
                "defaultConfiguration": { "level": r.default_severity().sarif_level() },
                "properties": {
                    "tags": ["privacy", "zk", "compact"],
                    "severity": r.default_severity().as_str(),
                }
            })
        })
        .collect();

    let results: Vec<serde_json::Value> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .map(|f| {
            serde_json::json!({
                "ruleId": f.rule_id,
                "level": f.severity.sarif_level(),
                "message": { "text": format!("{} Remediation: {}", f.message, f.remediation) },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": format!("{}.compact", f.contract) }
                    },
                    "logicalLocations": [{
                        "name": f.circuit,
                        "fullyQualifiedName": format!("{}.{}", f.contract, f.circuit),
                        "kind": "function"
                    }]
                }],
                "properties": {
                    "contract": f.contract,
                    "circuit": f.circuit,
                    "source": f.source,
                    "sink": f.sink,
                    "severity": f.severity.as_str(),
                }
            })
        })
        .collect();

    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "moonproof-audit",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://moonproof.dev",
                    "rules": rules
                }
            },
            "results": results
        }]
    })
}

// =====================================================================
// Unit tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_runtime_ir::ir::{
        Argument, BindingTarget, Constructor, Native, StateValue, TypeDescriptor, Witness,
    };

    fn empty_ir() -> RuntimeIr {
        RuntimeIr {
            schema_version: 2,
            compiler_version: "test".to_owned(),
            language_version: "0.28".to_owned(),
            runtime_version: "0.14".to_owned(),
            contracts: Vec::new(),
            ledger: Vec::new(),
            witnesses: vec![Witness {
                name: "secret_key".to_owned(),
                arguments: Vec::new(),
                result_type: TypeDescriptor::Bytes { length: 32 },
            }],
            natives: vec![
                Native {
                    name: "persistentHash".to_owned(),
                    internal_uniq: Some(10),
                    host_symbol: "persistentHash".to_owned(),
                    class: "circuit".to_owned(),
                    arguments: Vec::new(),
                    result_type: TypeDescriptor::Bytes { length: 32 },
                },
                Native {
                    name: "persistentCommit".to_owned(),
                    internal_uniq: Some(11),
                    host_symbol: "persistentCommit".to_owned(),
                    class: "circuit".to_owned(),
                    arguments: Vec::new(),
                    result_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            circuits: Vec::new(),
            descriptors: indexmap::IndexMap::default(),
            constructor: Constructor {
                arguments: Vec::new(),
                initial_state: StateValue::Array { items: Vec::new() },
                init_ops: Vec::new(),
                register_operations: Vec::new(),
                body: Statement::Noop,
            },
            external_contracts: Vec::new(),
            pure_circuits: Vec::new(),
        }
    }

    fn circuit(name: &str, exported: bool, args: Vec<Argument>, body: Statement) -> CircuitBody {
        CircuitBody {
            name: name.to_owned(),
            internal_name: name.to_owned(),
            internal_uniq: None,
            exported,
            pure: false,
            proof: exported,
            arguments: args,
            result_type: TypeDescriptor::Bytes { length: 32 },
            body,
        }
    }

    fn call_witness(name: &str) -> Expression {
        Expression::Call {
            function: name.to_owned(),
            function_uniq: None,
            arguments: Vec::new(),
        }
    }

    #[test]
    fn mp001_detects_direct_witness_disclosure_and_sanitizes_after_hash() {
        let mut ir = empty_ir();
        // Circuit 1: directly returns secret_key -> MP001 + MP005
        ir.circuits.push(circuit(
            "leak",
            true,
            Vec::new(),
            Statement::Expr {
                value: call_witness("secret_key"),
            },
        ));
        // Circuit 2: hashes secret_key, asserts it, returns hash -> 0 findings!
        ir.circuits.push(circuit(
            "safe",
            true,
            vec![Argument {
                name: "expected".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "s".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: call_witness("secret_key"),
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "h".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "persistentHash".to_owned(),
                            function_uniq: Some(10),
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                        },
                    },
                    Statement::Expr {
                        value: Expression::Assert {
                            cond: Box::new(Expression::Eq {
                                of_type: None,
                                left: Box::new(Expression::Var {
                                    name: "h".to_owned(),
                                }),
                                right: Box::new(Expression::Var {
                                    name: "expected".to_owned(),
                                }),
                            }),
                            message: "bad secret".to_owned(),
                        },
                    },
                    Statement::Expr {
                        value: Expression::Var {
                            name: "h".to_owned(),
                        },
                    },
                ],
            },
        ));

        let report = audit_ir("vault", &ir, &StaticAuditOptions::default());
        assert!(report
            .findings
            .iter()
            .any(|f| f.circuit == "leak" && f.rule == AuditRule::DirectWitnessDisclosure));
        assert!(
            report.findings.iter().all(|f| f.circuit != "safe"),
            "expected zero findings for safe circuit, got {:?}",
            report.findings
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn mp002_mp003_mp004_and_interprocedural_helper_propagation() {
        let mut ir = empty_ir();
        // Internal helper returning `x + 1` (derived taint!)
        ir.circuits.push(circuit(
            "add_one",
            false,
            vec![Argument {
                name: "x".to_owned(),
                arg_type: TypeDescriptor::Field,
            }],
            Statement::Expr {
                value: Expression::Binop {
                    op: "+".to_owned(),
                    bits: None,
                    of_type: None,
                    left: Box::new(Expression::Var {
                        name: "x".to_owned(),
                    }),
                    right: Box::new(Expression::Literal {
                        value: RuntimeValue::Int(1),
                    }),
                },
            },
        ));
        // Exported circuit: calls helper on witness and returns derived value (MP002),
        // branches on witness to write ledger (MP003), and commits with constant opening (MP004).
        ir.circuits.push(circuit(
            "risky",
            true,
            Vec::new(),
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "s".to_owned(),
                            binding_type: TypeDescriptor::Field,
                        },
                        value: call_witness("secret_key"),
                    },
                    Statement::Expr {
                        value: Expression::Assert {
                            cond: Box::new(Expression::Neq {
                                of_type: None,
                                left: Box::new(Expression::Var {
                                    name: "s".to_owned(),
                                }),
                                right: Box::new(Expression::Literal {
                                    value: RuntimeValue::Int(0),
                                }),
                            }),
                            message: "non-zero".to_owned(),
                        },
                    },
                    Statement::If {
                        cond: Expression::Eq {
                            of_type: None,
                            left: Box::new(Expression::Var {
                                name: "s".to_owned(),
                            }),
                            right: Box::new(Expression::Literal {
                                value: RuntimeValue::Int(1),
                            }),
                        },
                        then: Box::new(Statement::Expr {
                            value: Expression::AdtOp(AdtOpInvocation {
                                adt: "Counter".to_owned(),
                                operation: "increment".to_owned(),
                                op_class: "update".to_owned(),
                                op_class_coin_index: None,
                                op_class_recipient_index: None,
                                field: Some("count".to_owned()),
                                field_path: Vec::new(),
                                arguments: vec![Expression::Literal {
                                    value: RuntimeValue::Int(1),
                                }],
                                result_type: TypeDescriptor::Tuple { types: Vec::new() },
                                vm_ops: Vec::new(),
                            }),
                        }),
                        r#else: None,
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "weak".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "persistentCommit".to_owned(),
                            function_uniq: Some(11),
                            arguments: vec![
                                Expression::Var {
                                    name: "s".to_owned(),
                                },
                                Expression::Default {
                                    of_type: TypeDescriptor::Bytes { length: 32 },
                                },
                            ],
                        },
                    },
                    Statement::Expr {
                        value: Expression::Call {
                            function: "add_one".to_owned(),
                            function_uniq: None,
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                        },
                    },
                ],
            },
        ));

        let report = audit_ir("demo", &ir, &StaticAuditOptions::default());
        let rules: BTreeSet<AuditRule> = report.findings.iter().map(|f| f.rule).collect();
        assert!(rules.contains(&AuditRule::DerivedWitnessDisclosure));
        assert!(rules.contains(&AuditRule::ImplicitControlFlowLeak));
        assert!(rules.contains(&AuditRule::WeakCommitmentRandomness));
        // Witness WAS asserted, so MP005 must NOT fire!
        assert!(!rules.contains(&AuditRule::UnconstrainedWitness));

        // Verify SARIF 2.1.0 shape and allowlist suppression.
        let sarif = format_sarif(std::slice::from_ref(&report));
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(sarif["runs"][0]["results"].as_array().unwrap().len(), 3);

        let allowed = audit_ir(
            "demo",
            &ir,
            &StaticAuditOptions {
                taint_args: false,
                allow: vec!["demo.risky::secret_key".to_owned()],
            },
        );
        assert_eq!(allowed.findings, Vec::new());
    }
}
