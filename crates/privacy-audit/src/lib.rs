//! Static IR taint and privacy analyzer for compiled Compact and Pact 5 contracts.
//!
//! Operates directly on [`MoonIr`] (produced by the `compactc` lifter
//! fork, lifted from stock `contract/index.js`, or emitted by multi-language
//! frontends such as Pact 5), performing inter-procedural fixed-point taint
//! propagation across helper circuits, `fold`/`map` lambdas, struct fields,
//! ledger ADT operations, event emissions, cross-contract calls, and exported
//! circuit returns.
//!
//! # Rules
//!
//! - `MP001` (`High`): `direct-witness-disclosure` — a raw witness or private
//!   parameter value flows into a public sink (ledger ADT op, event emit,
//!   exported return, or cross-contract call argument) without a one-way
//!   cryptographic sanitizer.
//! - `MP002` (`High`): `derived-witness-disclosure` — a value derived from a
//!   witness or private input via non-sanitizing operations (arithmetic, casts,
//!   slices, curve add/mul, `degradeToTransient`, etc.) flows into a public
//!   sink.
//! - `MP003` (`Medium`): `implicit-control-flow-leak` — a secret-tainted
//!   boolean controls an `if` branch that performs a public side effect
//!   (ledger write, event emit, or cross-contract call), leaking the secret
//!   bit through observable on-chain execution.
//! - `MP004` (`High`): `weak-commitment-randomness` — a commitment primitive
//!   (`persistentCommit`, `transientCommit`, `mp:commit/persistent`, or
//!   `mp:commit/transient`) is called with a constant or default opening rather
//!   than secret/witness randomness, breaking hiding.
//! - `MP005` (`Low`): `unconstrained-witness` — a witness value never
//!   influences any `assert` constraint in the circuit or its callees,
//!   meaning a malicious prover can supply arbitrary values.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use moonproof_ir::ir::{
    AdtOpInvocation, Argument, CircuitBody, Expression, FrontendLanguage, MoonIr, PathElement,
    PrivacyClass, SourceSpan, Statement, TypeDescriptor, VmInstr,
};
use moonproof_ir::RuntimeValue;
use serde::{Deserialize, Serialize};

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
            Self::ImplicitControlFlowLeak => {
                "Secret-dependent control flow guards public side effect"
            }
            Self::WeakCommitmentRandomness => {
                "Commitment uses constant or default opening randomness"
            }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<SourceSpan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
}

/// Complete static audit report for one contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractAuditReport {
    pub contract: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frontend_language: Option<FrontendLanguage>,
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
    /// Accepted forms (namespaces `witness:`, `arg:`, and `field:` never
    /// collapse across each other, and `field:<Struct>.<field>` never strips
    /// down to the bare struct name):
    /// - `MP001::contract.circuit::witness:secret`
    /// - `contract.circuit::witness:secret`
    /// - `contract.circuit::secret` (shorthand for `witness:secret` only)
    /// - `witness:secret` or `secret` (witnesses only)
    /// - `contract.circuit::arg:secret` or `arg:secret`
    /// - `contract.circuit::field:Struct.field` or `field:Struct.field`
    pub allow: Vec<String>,
}

// =====================================================================
// Entry points
// =====================================================================

/// Run the static IR privacy analyzer over `ir`.
#[must_use]
pub fn audit_ir(
    contract_name: &str,
    ir: &MoonIr,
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
    let frontend_language = ir.frontend.as_ref().map(|f| f.language.clone());

    ContractAuditReport {
        contract: contract_name.to_owned(),
        frontend_language,
        circuits_analyzed,
        witnesses_found,
        findings,
    }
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
            origins: self.origins.keys().map(|k| (k.clone(), false)).collect(),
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
    native_intrinsic_by_name: BTreeMap<(String, Option<u64>), String>,
    native_intrinsic_fallback: BTreeMap<String, String>,
    circuit_by_key: BTreeMap<CircuitKey, usize>,
    circuit_fallback: BTreeMap<String, usize>,
}

impl IrCatalog {
    fn build(ir: &MoonIr) -> Self {
        let witness_names = ir.witnesses.iter().map(|w| w.name.clone()).collect();
        let mut native_intrinsic_by_name = BTreeMap::new();
        let mut native_intrinsic_fallback = BTreeMap::new();
        for n in &ir.natives {
            let intrinsic =
                moonproof_ir::canonical_intrinsic_name(n.resolve_intrinsic()).to_owned();
            native_intrinsic_by_name.insert((n.name.clone(), n.internal_uniq), intrinsic.clone());
            native_intrinsic_fallback
                .entry(n.name.clone())
                .or_insert(intrinsic);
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
            native_intrinsic_by_name,
            native_intrinsic_fallback,
            circuit_by_key,
            circuit_fallback,
        }
    }

    fn is_witness(&self, name: &str) -> bool {
        self.witness_names.contains(name)
    }

    fn native_intrinsic(&self, name: &str, uniq: Option<u64>) -> Option<&str> {
        if let Some(sym) = self.native_intrinsic_by_name.get(&(name.to_owned(), uniq)) {
            return Some(sym.as_str());
        }
        self.native_intrinsic_fallback.get(name).map(String::as_str)
    }

    fn resolve_circuit<'a>(
        &self,
        ir: &'a MoonIr,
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
///
/// Normalizes through [`moonproof_ir::canonical_intrinsic_name`] so
/// Compact standard-library names, `"__compactRuntime.*"` symbols, and
/// language-agnostic `"mp:*"` URIs share one canonical dispatch table.
fn is_one_way_sanitizer(name: &str) -> bool {
    matches!(
        moonproof_ir::canonical_intrinsic_name(name),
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
            | "mp:hash/blake2b"
            | "mp:hash/sha256"
    )
}

/// Commitment primitives whose second argument is the blinding randomness.
fn is_commitment_primitive(name: &str) -> bool {
    matches!(
        moonproof_ir::canonical_intrinsic_name(name),
        "persistentCommit" | "transientCommit"
    )
}

fn is_zswap_constructor(name: &str) -> bool {
    matches!(
        moonproof_ir::canonical_intrinsic_name(name),
        "createZswapOutput" | "createZswapInput"
    )
}

fn is_own_public_key(name: &str) -> bool {
    moonproof_ir::canonical_intrinsic_name(name) == "ownPublicKey"
}

const fn is_confidential_class(class: PrivacyClass) -> bool {
    matches!(class, PrivacyClass::Private | PrivacyClass::Shielded)
}

fn resolve_alias(mut td: &TypeDescriptor) -> &TypeDescriptor {
    for _ in 0..8 {
        match td {
            TypeDescriptor::Alias { of, .. } => td = of,
            _ => break,
        }
    }
    td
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
    /// Witness names invoked inside the helper (transitively) that were not
    /// already constrained by an `assert` inside the helper itself.
    invoked_witnesses: BTreeSet<String>,
    /// Which parameter indices flow into an `assert` inside the helper.
    constrained_params: BTreeSet<usize>,
    /// Public sinks each parameter index reaches inside the helper.
    sink_params: BTreeMap<usize, Vec<(bool, SinkKind)>>,
    /// Whether this helper performs any observable public side effect.
    has_public_effect: bool,
    /// Whether this helper returns a constant when all args are constant.
    returns_const_from_const: bool,
}

fn compute_circuit_summaries(ir: &MoonIr, ctx: &IrCatalog) -> Vec<CircuitSummary> {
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
    ir: &MoonIr,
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

    summary.invoked_witnesses = analyzer
        .invoked_witnesses
        .difference(&analyzer.constrained_witnesses)
        .cloned()
        .collect();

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
                let entries = summary.sink_params.entry(idx).or_default();
                if let Some((existing_direct, _)) =
                    entries.iter_mut().find(|(_, sink)| sink == &finding.sink)
                {
                    *existing_direct = *existing_direct || direct;
                } else {
                    entries.push((direct, finding.sink.clone()));
                }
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
    ir: &'a MoonIr,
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
    /// Where the ledger operation, emit or call being evaluated is, when
    /// the lift placed it: the sink a finding there is reported at.
    sink_span: Option<SourceSpan>,
    /// Where each witness is first called in this circuit, directly or
    /// through the circuit call that reaches it.
    witness_calls: BTreeMap<String, SourceSpan>,
}

impl<'a> CircuitAnalyzer<'a> {
    fn new(
        contract_name: &'a str,
        ir: &'a MoonIr,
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
            sink_span: None,
            witness_calls: BTreeMap::new(),
        }
    }

    fn note_witness_call(&mut self, witness: &str) {
        if let Some(span) = &self.sink_span {
            self.witness_calls
                .entry(witness.to_owned())
                .or_insert_with(|| span.clone());
        }
    }

    /// Run `f` with `span`, when there is one, as the sink being evaluated.
    fn at_sink<T>(&mut self, span: Option<&SourceSpan>, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(span) = span else {
            return f(self);
        };
        let outer = self.sink_span.replace(span.clone());
        let out = f(self);
        self.sink_span = outer;
        out
    }

    fn is_pact(&self) -> bool {
        matches!(
            self.ir.frontend.as_ref().map(|f| &f.language),
            Some(FrontendLanguage::Pact5)
        )
    }

    fn param_privacy(&self, circuit_name: &str, arg_name: &str) -> Option<PrivacyClass> {
        let privacy = self.ir.privacy.as_ref()?;
        privacy
            .field_classes
            .get(&format!("{circuit_name}.{arg_name}"))
            .or_else(|| {
                privacy
                    .field_classes
                    .get(&format!("{circuit_name}::{arg_name}"))
            })
            .copied()
    }

    fn struct_field_privacy(&self, struct_name: &str, field_name: &str) -> Option<PrivacyClass> {
        let privacy = self.ir.privacy.as_ref()?;
        privacy
            .field_classes
            .get(&format!("{struct_name}.{field_name}"))
            .or_else(|| {
                privacy
                    .field_classes
                    .get(&format!("{struct_name}::{field_name}"))
            })
            .copied()
    }

    fn initial_arg_val(&self, circuit_name: &str, arg: &Argument) -> AbstractVal {
        let tainted = self.opts.taint_args
            || self
                .param_privacy(circuit_name, &arg.name)
                .is_some_and(is_confidential_class);
        if tainted {
            return AbstractVal::argument(&arg.name, true);
        }
        let mut val = AbstractVal::argument(&arg.name, false);
        self.populate_private_struct_fields(
            &arg.arg_type,
            &format!("arg:{}", arg.name),
            &mut val,
            0,
        );
        val
    }

    fn populate_private_struct_fields(
        &self,
        td: &TypeDescriptor,
        prefix: &str,
        out: &mut AbstractVal,
        depth: usize,
    ) {
        if depth >= 8 || self.ir.privacy.is_none() {
            return;
        }
        match resolve_alias(td) {
            TypeDescriptor::Struct { name, elements } => {
                for elt in elements {
                    let field_source = format!("{prefix}.{}", elt.name);
                    let mut field_val = if self
                        .struct_field_privacy(name, &elt.name)
                        .is_some_and(is_confidential_class)
                    {
                        AbstractVal {
                            taint: TaintSet::singleton(field_source.clone(), true),
                            fields: BTreeMap::new(),
                            witness_deps: BTreeSet::new(),
                            is_constant: false,
                        }
                    } else {
                        AbstractVal::default()
                    };
                    self.populate_private_struct_fields(
                        &elt.field_type,
                        &field_source,
                        &mut field_val,
                        depth + 1,
                    );
                    if !field_val.all_taint().is_empty() {
                        out.fields
                            .entry(elt.name.clone())
                            .and_modify(|existing| *existing = existing.join(&field_val))
                            .or_insert(field_val);
                    }
                }
            }
            TypeDescriptor::Vector { elt_type, .. } => {
                let elem_prefix = format!("{prefix}[]");
                self.populate_private_struct_fields(elt_type, &elem_prefix, out, depth + 1);
            }
            TypeDescriptor::Tuple { types } => {
                for (idx, item_ty) in types.iter().enumerate() {
                    let item_prefix = format!("{prefix}.{idx}");
                    self.populate_private_struct_fields(item_ty, &item_prefix, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// The sink's own place when the lift recorded it, else the circuit's
    /// `return` for a returned value, else the circuit, else the field.
    fn resolve_location(&self, sink: &SinkKind) -> (Option<SourceSpan>, Option<String>) {
        let debug_info = self.ir.debug_info.as_ref();
        let span = self
            .sink_span
            .clone()
            .or_else(|| match sink {
                SinkKind::CircuitReturn => {
                    debug_info?.return_spans.get(&self.circuit_name).cloned()
                }
                _ => None,
            })
            .or_else(|| debug_info?.circuit_spans.get(&self.circuit_name).cloned())
            .or_else(|| match sink {
                SinkKind::LedgerOp { field: Some(f), .. } => {
                    debug_info?.field_spans.get(f).cloned()
                }
                _ => None,
            });
        let source_file = span
            .as_ref()
            .and_then(|s| s.file.clone())
            .or_else(|| debug_info?.sources.first().cloned());
        (span, source_file)
    }

    fn analyze_exported_circuit(&mut self, circuit: &CircuitBody) {
        self.circuit_name.clone_from(&circuit.name);
        for arg in &circuit.arguments {
            let val = self.initial_arg_val(&circuit.name, arg);
            self.env.insert(arg.name.clone(), val);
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
            let (message, remediation) = if self.is_pact() {
                (
                    format!(
                        "witness `{witness}` in `{}.{}` is never constrained by `(enforce ...)`; a malicious prover can supply any value",
                        self.contract_name, self.circuit_name
                    ),
                    format!(
                        "Constrain `{witness}` (or a commitment/hash derived from it) with `(enforce ...)` against table state or public inputs."
                    ),
                )
            } else {
                (
                    format!(
                        "witness `{witness}` in `{}.{}` is never constrained by an `assert`; a malicious prover can supply any value",
                        self.contract_name, self.circuit_name
                    ),
                    format!(
                        "Constrain `{witness}` (or a commitment/hash derived from it) with `assert(...)` against ledger state or public inputs."
                    ),
                )
            };
            let call = self.witness_calls.get(&witness).cloned();
            self.at_sink(call.as_ref(), |a| {
                a.push_finding(
                    AuditRule::UnconstrainedWitness,
                    format!("witness:{witness}"),
                    SinkKind::UnconstrainedWitness,
                    message,
                    remediation,
                );
            });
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
            Statement::If { cond, then, r#else } => {
                self.eval_if_stmt(cond, then, r#else.as_deref())
            }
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
        let base_constrained = self.constrained_witnesses.clone();
        let then_val = self.eval_stmt(then_stmt);
        let then_env = std::mem::replace(&mut self.env, base_env);
        let then_constrained = std::mem::replace(&mut self.constrained_witnesses, base_constrained);

        let else_val = else_stmt.map_or_else(AbstractVal::constant, |e| self.eval_stmt(e));
        let else_env = std::mem::take(&mut self.env);
        let else_constrained = std::mem::take(&mut self.constrained_witnesses);

        self.env = join_envs(&then_env, &else_env);
        self.constrained_witnesses = then_constrained
            .intersection(&else_constrained)
            .cloned()
            .collect();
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
                span,
            } => self.at_sink(span.as_deref(), |a| {
                a.eval_call(function, *function_uniq, arguments)
            }),
            Expression::AdtOp(inv) => self.at_sink(inv.span.as_deref(), |a| a.eval_adt_op(inv)),
            Expression::Emit { span, .. } => self.at_sink(span.as_deref(), |a| a.eval_emit(expr)),
            Expression::ContractCall {
                circuit,
                address,
                arguments,
                span,
                ..
            } => self.at_sink(span.as_deref(), |a| {
                a.eval_contract_call(circuit, address, arguments)
            }),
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
        let base_constrained = self.constrained_witnesses.clone();
        let then_val = self.eval_expr(then_expr);
        let then_env = std::mem::replace(&mut self.env, base_env);
        let then_constrained = std::mem::replace(&mut self.constrained_witnesses, base_constrained);

        let else_val = self.eval_expr(else_expr);
        let else_env = std::mem::take(&mut self.env);
        let else_constrained = std::mem::take(&mut self.constrained_witnesses);

        self.env = join_envs(&then_env, &else_env);
        self.constrained_witnesses = then_constrained
            .intersection(&else_constrained)
            .cloned()
            .collect();
        self.pc_taint = saved_pc;

        let mut merged = then_val.join(&else_val);
        // Secret-dependent ternary selection derives from the condition.
        merged.taint.union_with(&cond_val.all_taint().derived());
        merged.witness_deps.extend(cond_val.all_witness_deps());
        merged
    }

    fn eval_new(&mut self, of_type: &TypeDescriptor, arguments: &[Expression]) -> AbstractVal {
        let vals: Vec<AbstractVal> = arguments.iter().map(|a| self.eval_expr(a)).collect();
        let mut fields = BTreeMap::new();
        let mut deps = BTreeSet::new();
        let mut all_const = true;
        if let TypeDescriptor::Struct { name, elements } = resolve_alias(of_type) {
            for (elt, val) in elements.iter().zip(&vals) {
                deps.extend(val.all_witness_deps());
                let mut field_val = val.clone();
                if field_val.all_taint().is_empty()
                    && self
                        .struct_field_privacy(name, &elt.name)
                        .is_some_and(is_confidential_class)
                {
                    field_val.taint =
                        TaintSet::singleton(format!("field:{name}.{}", elt.name), true);
                    field_val.is_constant = false;
                }
                all_const &= field_val.is_constant;
                fields.insert(elt.name.clone(), field_val);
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
            self.note_witness_call(function);
            return AbstractVal::witness(function);
        }

        // 2. Native stdlib call (check both caller-side name and canonicalized intrinsic).
        let canonical_fn = moonproof_ir::canonical_intrinsic_name(function);
        let intrinsic = self
            .ctx
            .native_intrinsic(function, function_uniq)
            .unwrap_or(canonical_fn);

        if is_commitment_primitive(canonical_fn) || is_commitment_primitive(intrinsic) {
            return self.eval_commitment_call(intrinsic, arg_vals);
        }
        if is_one_way_sanitizer(canonical_fn) || is_one_way_sanitizer(intrinsic) {
            return AbstractVal::sanitized_from(arg_vals);
        }
        if is_zswap_constructor(canonical_fn) || is_zswap_constructor(intrinsic) {
            for arg in arg_vals {
                self.constrained_witnesses.extend(arg.all_witness_deps());
            }
            return AbstractVal::constant();
        }
        if is_own_public_key(canonical_fn) || is_own_public_key(intrinsic) {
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
        // or mp:commit/persistent / mp:commit/transient
        let value_arg = arg_vals.first();
        let opening_arg = arg_vals.get(1);

        let value_tainted = value_arg.is_some_and(|v| !v.all_taint().is_empty());
        let weak_opening = opening_arg.is_some_and(|o| o.is_constant);

        if weak_opening && value_tainted {
            let sources = value_arg.map_or_default(|v| v.all_taint().origins_sorted());
            let is_pact = self.is_pact();
            for origin in sources {
                let remediation = if is_pact {
                    format!(
                        "Pass secret witness randomness as the blinding argument to `(zk.commit value blinding)` (`{func}`) instead of a constant or default value."
                    )
                } else {
                    format!(
                        "Pass secret witness randomness as the opening argument to `{func}` instead of a constant/default value."
                    )
                };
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
                    remediation,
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
        for witness in &summary.invoked_witnesses {
            self.invoked_witnesses.insert(witness.clone());
            self.note_witness_call(witness);
        }
        for &param_idx in &summary.constrained_params {
            if let Some(arg) = arg_vals.get(param_idx) {
                self.constrained_witnesses.extend(arg.all_witness_deps());
            }
        }
        for (&param_idx, sinks) in &summary.sink_params {
            if let Some(arg) = arg_vals.get(param_idx) {
                for &(direct, ref sink) in sinks {
                    let effective = if direct { arg.clone() } else { arg.derive() };
                    self.check_public_sink(&effective, sink);
                }
            }
        }

        let mut ret = AbstractVal {
            taint: summary.return_taint_from_witness.clone(),
            fields: BTreeMap::new(),
            witness_deps: summary.return_deps_from_witness.clone(),
            is_constant: summary.returns_const_from_const && arg_vals.iter().all(|a| a.is_constant),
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
        // since ledger keys/values live in `vm_ops`.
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

    fn eval_emit(&mut self, emit: &Expression) -> AbstractVal {
        let Expression::Emit {
            event_version,
            event_tag,
            payload,
            vm_ops,
            ..
        } = emit
        else {
            return AbstractVal::constant();
        };
        let (event_version, event_tag) = (*event_version, *event_tag);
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
                let body = obj.get("body").and_then(|v| {
                    moonproof_ir::from_runtime_value::<Statement>(v)
                        .ok()
                        .or_else(|| moonproof_ir::cbor_fast::decode_statement_value(v).ok())
                });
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
        let is_pact = self.is_pact();
        for origin in taint.origins_sorted() {
            let (rule, verb, remediation) = if origin.direct {
                (
                    AuditRule::DirectWitnessDisclosure,
                    "flows directly into",
                    if is_pact {
                        "Hash or commit this secret with `(zk.hash ...)` or `(zk.commit value blinding)` using secret randomness, or wrap intentional public reveals in `(zk.disclose ...)` before passing to public tables, events, or returns."
                    } else {
                        "Hash or commit this secret (`persistentHash` / `persistentCommit` with secret randomness) before passing it to public ledger state, events, or returns."
                    },
                )
            } else {
                (
                    AuditRule::DerivedWitnessDisclosure,
                    "derives a value that flows into",
                    if is_pact {
                        "Ensure secret-derived values pass through a one-way cryptographic primitive (`(zk.hash ...)`, `(zk.commit value blinding)`) or explicit `(zk.disclose ...)` before reaching a public sink."
                    } else {
                        "Ensure secret-derived values pass through a one-way cryptographic primitive (`persistentHash`, `transientHash`, `persistentCommit`) before reaching a public sink."
                    },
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
        let is_pact = self.is_pact();
        let remediation = if is_pact {
            "Avoid branching public table writes, event emissions, or cross-module calls on secret conditions in `(if ...)`, or make both branches perform uniform public operations or wrap intentional branch reveals in `(zk.disclose ...)`."
        } else {
            "Avoid branching public ledger writes, emits, or cross-contract calls on secret witness conditions, or make both branches perform uniform public operations."
        };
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
                remediation.to_owned(),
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
        let (span, source_file) = self.resolve_location(&sink);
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
            span,
            source_file,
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
    moonproof_ir::from_runtime_value(inner)
        .ok()
        .or_else(|| moonproof_ir::cbor_fast::decode_expression_value(inner).ok())
}

fn collect_vm_refs(vm_ops: &[VmInstr], exprs: &mut Vec<Expression>, names: &mut BTreeSet<String>) {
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
                    if let Some(expr) = moonproof_ir::from_runtime_value::<Expression>(inner)
                        .ok()
                        .or_else(|| moonproof_ir::cbor_fast::decode_expression_value(inner).ok())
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

fn dedup_and_filter_findings(findings: Vec<StaticFinding>, allow: &[String]) -> Vec<StaticFinding> {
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

    // Build source keys strictly within the finding's own namespace:
    // - `witness:<name>` (and `witness:<name>.<field>`) may also match the
    //   unprefixed shorthand `<name>` and witness root `witness:<name>` / `<name>`.
    // - `arg:<...>` and `field:<Struct>.<field>` NEVER drop their namespace
    //   prefix and NEVER collapse `field:<Struct>.<field>` down to the bare
    //   struct type name (`field:<Struct>` or `<Struct>`).
    let mut source_keys = Vec::with_capacity(4);
    source_keys.push(f.source.clone());
    if let Some(bare_witness) = f.source.strip_prefix("witness:") {
        source_keys.push(bare_witness.to_owned());
        if let Some((root, _)) = bare_witness.split_once('.') {
            source_keys.push(format!("witness:{root}"));
            source_keys.push(root.to_owned());
        }
    }

    allow.iter().any(|pat| {
        source_keys.iter().any(|src| {
            pat == src
                || *pat == format!("{}.{}::{src}", f.contract, f.circuit)
                || *pat == format!("{}::{src}", f.rule_id)
                || *pat == format!("{}::{}.{}::{src}", f.rule_id, f.contract, f.circuit)
        })
    })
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

fn sarif_language_tag(lang: Option<&FrontendLanguage>, findings: &[StaticFinding]) -> String {
    match lang {
        Some(FrontendLanguage::Pact5) => "pact".to_owned(),
        Some(FrontendLanguage::Compact) => "compact".to_owned(),
        Some(FrontendLanguage::Custom(name)) => name.to_ascii_lowercase(),
        None => {
            if findings.iter().any(|f| {
                f.source_file.as_deref().is_some_and(|p| {
                    std::path::Path::new(p)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("pact"))
                })
            }) {
                "pact".to_owned()
            } else {
                "compact".to_owned()
            }
        }
    }
}

fn sarif_artifact_uri(lang: Option<&FrontendLanguage>, finding: &StaticFinding) -> String {
    if let Some(ref file) = finding.source_file {
        return file.clone();
    }
    if let Some(file) = finding.span.as_ref().and_then(|s| s.file.as_ref()) {
        return file.clone();
    }
    match lang {
        Some(FrontendLanguage::Pact5) => format!("{}.pact", finding.contract),
        Some(FrontendLanguage::Compact) | None => format!("{}.compact", finding.contract),
        Some(FrontendLanguage::Custom(name)) => {
            format!("{}.{}", finding.contract, name.to_ascii_lowercase())
        }
    }
}

/// Format one or more contract audit reports as SARIF 2.1.0 for GitHub Code
/// Scanning and IDE diagnostic integrations.
#[must_use]
pub fn format_sarif(reports: &[ContractAuditReport]) -> serde_json::Value {
    let mut lang_tags = BTreeSet::new();
    for report in reports {
        lang_tags.insert(sarif_language_tag(
            report.frontend_language.as_ref(),
            &report.findings,
        ));
    }
    if lang_tags.is_empty() {
        lang_tags.insert("compact".to_owned());
    }
    let mut tags = Vec::with_capacity(2 + lang_tags.len());
    tags.push("privacy".to_owned());
    tags.push("zk".to_owned());
    tags.extend(lang_tags);

    let rules: Vec<serde_json::Value> = AuditRule::ALL
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id(),
                "name": r.slug(),
                "shortDescription": { "text": r.short_description() },
                "defaultConfiguration": { "level": r.default_severity().sarif_level() },
                "properties": {
                    "tags": tags,
                    "severity": r.default_severity().as_str(),
                }
            })
        })
        .collect();

    let results: Vec<serde_json::Value> = reports
        .iter()
        .flat_map(|report| {
            let lang = report.frontend_language.as_ref();
            report.findings.iter().map(move |f| (lang, f))
        })
        .map(|(lang, f)| {
            let uri = sarif_artifact_uri(lang, f);
            let mut physical_location = serde_json::json!({
                "artifactLocation": { "uri": uri }
            });
            if let Some(ref span) = f.span {
                physical_location["region"] = serde_json::json!({
                    "startLine": span.start_line,
                    "startColumn": span.start_col,
                    "endLine": span.end_line,
                    "endColumn": span.end_col,
                });
            }
            serde_json::json!({
                "ruleId": f.rule_id,
                "level": f.severity.sarif_level(),
                "message": { "text": format!("{} Remediation: {}", f.message, f.remediation) },
                "locations": [{
                    "physicalLocation": physical_location,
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
    use indexmap::IndexMap;
    use moonproof_ir::ir::{
        Argument, BindingTarget, Constructor, DebugInfo, FrontendLanguage, FrontendMeta, IntLit,
        Native, PrivacyClass, PrivacyMeta, SourceSpan, StateValue, StructField, TypeDescriptor,
        Witness,
    };

    fn empty_ir() -> MoonIr {
        MoonIr {
            schema_version: moonproof_ir::SCHEMA_VERSION,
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
                    intrinsic: None,
                    class: "circuit".to_owned(),
                    arguments: Vec::new(),
                    result_type: TypeDescriptor::Bytes { length: 32 },
                },
                Native {
                    name: "persistentCommit".to_owned(),
                    internal_uniq: Some(11),
                    host_symbol: "persistentCommit".to_owned(),
                    intrinsic: None,
                    class: "circuit".to_owned(),
                    arguments: Vec::new(),
                    result_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            circuits: Vec::new(),
            descriptors: IndexMap::default(),
            constructor: Constructor {
                arguments: Vec::new(),
                initial_state: StateValue::Array { items: Vec::new() },
                init_ops: Vec::new(),
                register_operations: Vec::new(),
                body: Statement::Noop,
            },
            external_contracts: Vec::new(),
            pure_circuits: Vec::new(),
            frontend: None,
            debug_info: None,
            capabilities: None,
            workflows: Vec::new(),
            privacy: None,
            type_roles: IndexMap::default(),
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
            span: None,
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
                            span: None,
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
                                span: None,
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
                            span: None,
                        },
                    },
                    Statement::Expr {
                        value: Expression::Call {
                            function: "add_one".to_owned(),
                            function_uniq: None,
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                            span: None,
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

    #[test]
    #[allow(clippy::too_many_lines)]
    fn pact5_ir_v3_mp001_mp004_mp005_sarif_spans_and_remediation() {
        let mut circuit_spans = IndexMap::new();
        circuit_spans.insert(
            "unsafe_transfer".to_owned(),
            SourceSpan {
                file: Some("vault.pact".to_owned()),
                start_line: 24,
                start_col: 4,
                end_line: 39,
                end_col: 5,
            },
        );
        circuit_spans.insert(
            "safe_transfer".to_owned(),
            SourceSpan {
                file: None,
                start_line: 41,
                start_col: 4,
                end_line: 55,
                end_col: 5,
            },
        );

        let mut field_classes = IndexMap::new();
        // Per-circuit parameter privacy classification: taints `secret_amount`
        // without requiring `opts.taint_args = true`, while `public_memo` stays public.
        field_classes.insert(
            "unsafe_transfer.secret_amount".to_owned(),
            PrivacyClass::Private,
        );
        field_classes.insert(
            "unsafe_transfer.public_memo".to_owned(),
            PrivacyClass::Public,
        );
        field_classes.insert(
            "safe_transfer.secret_amount".to_owned(),
            PrivacyClass::Shielded,
        );

        let mut ir = MoonIr::new("pact5c-0.1.0", "pact-5.0", "0.14.0")
            .with_frontend(FrontendMeta {
                language: FrontendLanguage::Pact5,
                frontend_version: "0.1.0".to_owned(),
                source_module: Some("free.vault".to_owned()),
                source_hash: None,
                metadata: IndexMap::new(),
            })
            .with_debug_info(DebugInfo {
                sources: vec!["vault.pact".to_owned()],
                circuit_spans,
                field_spans: IndexMap::new(),
                return_spans: IndexMap::new(),
            })
            .with_privacy(PrivacyMeta {
                field_classes,
                field_roles: IndexMap::new(),
                circuit_bounds: IndexMap::new(),
            });

        ir.add_witness(Witness {
            name: "blinding_nonce".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
        });
        ir.add_native(Native::new_intrinsic(
            "zk_hash",
            "mp:hash/persistent",
            "hash",
            Vec::new(),
            TypeDescriptor::Bytes { length: 32 },
        ));
        ir.add_native(Native::new_intrinsic(
            "zk_commit",
            "mp:commit/persistent",
            "commit",
            Vec::new(),
            TypeDescriptor::Bytes { length: 32 },
        ));
        ir.add_native(Native::new_intrinsic(
            "zk_transient_commit",
            "mp:commit/transient",
            "commit",
            Vec::new(),
            TypeDescriptor::Field,
        ));

        // Circuit 1: leaks private param directly (MP001), commits private param with
        // constant opening via `mp:commit/persistent` (MP004), and invokes witness
        // `blinding_nonce` without constraining it (MP005).
        ir.add_circuit(circuit(
            "unsafe_transfer",
            true,
            vec![
                Argument {
                    name: "secret_amount".to_owned(),
                    arg_type: TypeDescriptor::Field,
                },
                Argument {
                    name: "public_memo".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "unused_witness".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: call_witness("blinding_nonce"),
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "weak_commit".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "zk_commit".to_owned(),
                            function_uniq: None,
                            arguments: vec![
                                Expression::Var {
                                    name: "secret_amount".to_owned(),
                                },
                                Expression::Default {
                                    of_type: TypeDescriptor::Bytes { length: 32 },
                                },
                            ],
                            span: None,
                        },
                    },
                    Statement::Expr {
                        value: Expression::Var {
                            name: "secret_amount".to_owned(),
                        },
                    },
                ],
            },
        ));

        // Circuit 2: commits shielded param with witness blinding (`mp:commit/transient`),
        // hashes it (`mp:hash/persistent`), constrains it via Assert, and returns hash -> 0 findings!
        ir.add_circuit(circuit(
            "safe_transfer",
            true,
            vec![
                Argument {
                    name: "secret_amount".to_owned(),
                    arg_type: TypeDescriptor::Field,
                },
                Argument {
                    name: "expected_digest".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "r".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: call_witness("blinding_nonce"),
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "c".to_owned(),
                            binding_type: TypeDescriptor::Field,
                        },
                        value: Expression::Call {
                            function: "zk_transient_commit".to_owned(),
                            function_uniq: None,
                            arguments: vec![
                                Expression::Var {
                                    name: "secret_amount".to_owned(),
                                },
                                Expression::Var {
                                    name: "r".to_owned(),
                                },
                            ],
                            span: None,
                        },
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "digest".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "zk_hash".to_owned(),
                            function_uniq: None,
                            arguments: vec![Expression::Var {
                                name: "c".to_owned(),
                            }],
                            span: None,
                        },
                    },
                    Statement::Expr {
                        value: Expression::Assert {
                            cond: Box::new(Expression::Eq {
                                of_type: None,
                                left: Box::new(Expression::Var {
                                    name: "digest".to_owned(),
                                }),
                                right: Box::new(Expression::Var {
                                    name: "expected_digest".to_owned(),
                                }),
                            }),
                            message: "commitment mismatch".to_owned(),
                        },
                    },
                    Statement::Expr {
                        value: Expression::Var {
                            name: "digest".to_owned(),
                        },
                    },
                ],
            },
        ));

        // Default options (`taint_args: false`) MUST still taint `secret_amount` via PrivacyMeta!
        let report = audit_ir("vault", &ir, &StaticAuditOptions::default());
        assert_eq!(report.frontend_language, Some(FrontendLanguage::Pact5));
        assert!(
            report.findings.iter().all(|f| f.circuit != "safe_transfer"),
            "expected zero findings for safe_transfer, got {:?}",
            report.findings
        );

        let mp001 = report
            .findings
            .iter()
            .find(|f| f.rule == AuditRule::DirectWitnessDisclosure)
            .expect("expected MP001 on private Pact parameter");
        assert_eq!(mp001.source, "arg:secret_amount");
        assert_eq!(mp001.source_file.as_deref(), Some("vault.pact"));
        assert_eq!(
            mp001.span,
            Some(SourceSpan {
                file: Some("vault.pact".to_owned()),
                start_line: 24,
                start_col: 4,
                end_line: 39,
                end_col: 5,
            })
        );
        assert!(mp001.remediation.contains("(zk.commit"));
        assert!(mp001.remediation.contains("(zk.disclose"));

        let mp004 = report
            .findings
            .iter()
            .find(|f| f.rule == AuditRule::WeakCommitmentRandomness)
            .expect("expected MP004 on mp:commit/persistent with default opening");
        assert!(mp004.remediation.contains("(zk.commit"));

        let mp005 = report
            .findings
            .iter()
            .find(|f| f.rule == AuditRule::UnconstrainedWitness)
            .expect("expected MP005 on unconstrained blinding_nonce");
        assert_eq!(mp005.source, "witness:blinding_nonce");
        assert!(mp005.remediation.contains("(enforce"));

        // Verify SARIF 2.1.0 tags, .pact URI, and physicalLocation.region!
        let sarif = format_sarif(std::slice::from_ref(&report));
        let rule_tags = sarif["runs"][0]["tool"]["driver"]["rules"][0]["properties"]["tags"]
            .as_array()
            .expect("tags array");
        assert!(rule_tags.iter().any(|t| t == "pact"));
        assert!(!rule_tags.iter().any(|t| t == "compact"));

        let results = sarif["runs"][0]["results"].as_array().expect("results");
        assert_eq!(results.len(), 3);
        for res in results {
            let phys = &res["locations"][0]["physicalLocation"];
            assert_eq!(phys["artifactLocation"]["uri"], "vault.pact");
            assert_eq!(phys["region"]["startLine"], 24);
            assert_eq!(phys["region"]["startColumn"], 4);
            assert_eq!(phys["region"]["endLine"], 39);
            assert_eq!(phys["region"]["endColumn"], 5);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn privacy_meta_taints_private_struct_fields_on_args_and_new() {
        let note_ty = TypeDescriptor::Struct {
            name: "ShieldedNote".to_owned(),
            elements: vec![
                StructField {
                    name: "owner".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
                StructField {
                    name: "blinding".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
        };

        let mut field_classes = IndexMap::new();
        field_classes.insert("ShieldedNote.blinding".to_owned(), PrivacyClass::Private);

        let mut ir = MoonIr::new("pact5c-0.1.0", "pact-5.0", "0.14.0")
            .with_frontend(FrontendMeta {
                language: FrontendLanguage::Pact5,
                frontend_version: "0.1.0".to_owned(),
                source_module: Some("free.notes".to_owned()),
                source_hash: None,
                metadata: IndexMap::new(),
            })
            .with_privacy(PrivacyMeta {
                field_classes,
                field_roles: IndexMap::new(),
                circuit_bounds: IndexMap::new(),
            });

        ir.add_native(Native::new_intrinsic(
            "poseidon",
            "mp:hash/transient",
            "hash",
            Vec::new(),
            TypeDescriptor::Field,
        ));

        // 1. Public field `note.owner` returned -> 0 findings.
        ir.add_circuit(circuit(
            "read_owner",
            true,
            vec![Argument {
                name: "note".to_owned(),
                arg_type: note_ty.clone(),
            }],
            Statement::Expr {
                value: Expression::EltRef {
                    value: Box::new(Expression::Var {
                        name: "note".to_owned(),
                    }),
                    field: "owner".to_owned(),
                    index: IntLit::ZERO,
                },
            },
        ));

        // 2. Private field `note.blinding` returned -> MP001.
        ir.add_circuit(circuit(
            "leak_blinding",
            true,
            vec![Argument {
                name: "note".to_owned(),
                arg_type: note_ty.clone(),
            }],
            Statement::Expr {
                value: Expression::EltRef {
                    value: Box::new(Expression::Var {
                        name: "note".to_owned(),
                    }),
                    field: "blinding".to_owned(),
                    index: IntLit::ONE,
                },
            },
        ));

        // 3. Struct constructed via `New` with private field returned -> MP001.
        ir.add_circuit(circuit(
            "leak_constructed_note",
            true,
            vec![
                Argument {
                    name: "owner".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
                Argument {
                    name: "raw_blind".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            Statement::Expr {
                value: Expression::New {
                    of_type: note_ty.clone(),
                    arguments: vec![
                        Expression::Var {
                            name: "owner".to_owned(),
                        },
                        Expression::Var {
                            name: "raw_blind".to_owned(),
                        },
                    ],
                },
            },
        ));

        // 4. Private field sanitized via `mp:hash/transient` -> 0 findings.
        ir.add_circuit(circuit(
            "hash_blinding",
            true,
            vec![Argument {
                name: "note".to_owned(),
                arg_type: note_ty,
            }],
            Statement::Expr {
                value: Expression::Call {
                    function: "poseidon".to_owned(),
                    function_uniq: None,
                    arguments: vec![Expression::EltRef {
                        value: Box::new(Expression::Var {
                            name: "note".to_owned(),
                        }),
                        field: "blinding".to_owned(),
                        index: IntLit::ONE,
                    }],
                    span: None,
                },
            },
        ));

        let report = audit_ir("notes", &ir, &StaticAuditOptions::default());
        assert!(report.findings.iter().all(|f| f.circuit != "read_owner"));
        assert!(report.findings.iter().all(|f| f.circuit != "hash_blinding"));
        assert!(report.findings.iter().any(|f| {
            f.circuit == "leak_blinding"
                && f.rule == AuditRule::DirectWitnessDisclosure
                && f.source == "arg:note.blinding"
        }));
        assert!(report.findings.iter().any(|f| {
            f.circuit == "leak_constructed_note"
                && f.rule == AuditRule::DirectWitnessDisclosure
                && f.source == "field:ShieldedNote.blinding"
        }));

        // Without DebugInfo, Pact5 SARIF falls back to `<contract>.pact` without region.
        let sarif = format_sarif(std::slice::from_ref(&report));
        let first_phys = &sarif["runs"][0]["results"][0]["locations"][0]["physicalLocation"];
        assert_eq!(first_phys["artifactLocation"]["uri"], "notes.pact");
        assert!(first_phys.get("region").is_none());
    }

    #[test]
    fn native_resolve_intrinsic_strips_compact_runtime_prefix() {
        let mut ir = empty_ir();
        ir.natives = vec![Native {
            name: "hash_prefixed".to_owned(),
            internal_uniq: Some(99),
            host_symbol: "__compactRuntime.persistentHash".to_owned(),
            intrinsic: None,
            class: "circuit".to_owned(),
            arguments: Vec::new(),
            result_type: TypeDescriptor::Bytes { length: 32 },
        }];
        ir.circuits.push(circuit(
            "sanitized",
            true,
            vec![Argument {
                name: "expected".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "h".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "hash_prefixed".to_owned(),
                            function_uniq: Some(99),
                            arguments: vec![call_witness("secret_key")],
                            span: None,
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
                            message: "match".to_owned(),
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

        let report = audit_ir("prefixed", &ir, &StaticAuditOptions::default());
        assert_eq!(report.findings, Vec::new());
    }

    #[test]
    fn nested_vector_and_tuple_struct_fields_propagate_taint() {
        let note_ty = TypeDescriptor::Struct {
            name: "ShieldedNote".to_owned(),
            elements: vec![
                StructField {
                    name: "owner".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
                StructField {
                    name: "blinding".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
        };
        let vec_notes_ty = TypeDescriptor::Vector {
            length: 4,
            elt_type: Box::new(note_ty.clone()),
        };
        let tuple_note_ty = TypeDescriptor::Tuple {
            types: vec![TypeDescriptor::Field, note_ty],
        };

        let mut field_classes = IndexMap::new();
        field_classes.insert("ShieldedNote.blinding".to_owned(), PrivacyClass::Private);

        let mut ir = MoonIr::new("0.1.0", "0.1.0", "0.1.0").with_privacy(PrivacyMeta {
            field_classes,
            field_roles: IndexMap::new(),
            circuit_bounds: IndexMap::new(),
        });

        // Returning `Vector<4, ShieldedNote>` directly must trigger MP001.
        ir.add_circuit(circuit(
            "leak_vec",
            true,
            vec![Argument {
                name: "notes".to_owned(),
                arg_type: vec_notes_ty.clone(),
            }],
            Statement::Expr {
                value: Expression::Var {
                    name: "notes".to_owned(),
                },
            },
        ));

        // Indexing `notes[0]` must trigger MP002 (derived from private element field).
        ir.add_circuit(circuit(
            "leak_vec_elem",
            true,
            vec![Argument {
                name: "notes".to_owned(),
                arg_type: vec_notes_ty,
            }],
            Statement::Expr {
                value: Expression::VectorRef {
                    value: Box::new(Expression::Var {
                        name: "notes".to_owned(),
                    }),
                    index: Box::new(Expression::Literal {
                        value: RuntimeValue::Int(0),
                    }),
                    result_type: TypeDescriptor::Field,
                },
            },
        ));

        // Returning `Tuple<Field, ShieldedNote>` must also trigger MP001.
        ir.add_circuit(circuit(
            "leak_tuple",
            true,
            vec![Argument {
                name: "pair".to_owned(),
                arg_type: tuple_note_ty,
            }],
            Statement::Expr {
                value: Expression::Var {
                    name: "pair".to_owned(),
                },
            },
        ));

        let report = audit_ir("batch", &ir, &StaticAuditOptions::default());
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "leak_vec"
                    && f.rule == AuditRule::DirectWitnessDisclosure
                    && f.source == "arg:notes[].blinding"
            }),
            "expected MP001 on Vector<4, ShieldedNote>, got {:?}",
            report.findings
        );
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "leak_vec_elem"
                    && f.rule == AuditRule::DerivedWitnessDisclosure
                    && f.source == "arg:notes[].blinding"
            }),
            "expected MP002 on notes[0], got {:?}",
            report.findings
        );
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "leak_tuple"
                    && f.rule == AuditRule::DirectWitnessDisclosure
                    && f.source == "arg:pair.1.blinding"
            }),
            "expected MP001 on Tuple<Field, ShieldedNote>, got {:?}",
            report.findings
        );
    }

    #[test]
    fn no_bare_name_privacy_contamination() {
        let public_struct = TypeDescriptor::Struct {
            name: "PublicInfo".to_owned(),
            elements: vec![StructField {
                name: "amount".to_owned(),
                field_type: TypeDescriptor::Field,
            }],
        };

        let mut field_classes = IndexMap::new();
        // Bare/unqualified entry must NOT taint unrelated circuit params or struct fields.
        field_classes.insert("amount".to_owned(), PrivacyClass::Private);
        // Qualified entries for a different circuit/struct must NOT leak here either.
        field_classes.insert("other_circuit.amount".to_owned(), PrivacyClass::Private);
        field_classes.insert("OtherStruct.amount".to_owned(), PrivacyClass::Private);

        let mut ir = MoonIr::new("0.1.0", "0.1.0", "0.1.0").with_privacy(PrivacyMeta {
            field_classes,
            field_roles: IndexMap::new(),
            circuit_bounds: IndexMap::new(),
        });

        ir.add_circuit(circuit(
            "read_public_arg",
            true,
            vec![Argument {
                name: "amount".to_owned(),
                arg_type: TypeDescriptor::Field,
            }],
            Statement::Expr {
                value: Expression::Var {
                    name: "amount".to_owned(),
                },
            },
        ));
        ir.add_circuit(circuit(
            "read_public_struct",
            true,
            vec![Argument {
                name: "info".to_owned(),
                arg_type: public_struct,
            }],
            Statement::Expr {
                value: Expression::EltRef {
                    value: Box::new(Expression::Var {
                        name: "info".to_owned(),
                    }),
                    field: "amount".to_owned(),
                    index: IntLit::ZERO,
                },
            },
        ));

        let report = audit_ir("clean", &ir, &StaticAuditOptions::default());
        assert_eq!(report.findings, Vec::new());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn allowlist_never_over_suppresses_field_struct_or_cross_namespace() {
        let note_ty = TypeDescriptor::Struct {
            name: "ShieldedNote".to_owned(),
            elements: vec![
                StructField {
                    name: "blinding".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
                StructField {
                    name: "secret".to_owned(),
                    field_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
        };

        let mut field_classes = IndexMap::new();
        field_classes.insert("ShieldedNote.blinding".to_owned(), PrivacyClass::Private);
        field_classes.insert("ShieldedNote.secret".to_owned(), PrivacyClass::Private);
        field_classes.insert("leak_arg.secret_key".to_owned(), PrivacyClass::Private);

        let mut ir = empty_ir().with_privacy(PrivacyMeta {
            field_classes,
            field_roles: IndexMap::new(),
            circuit_bounds: IndexMap::new(),
        });

        // Constructs ShieldedNote (two private fields: blinding & secret) and returns it.
        ir.add_circuit(circuit(
            "leak_struct",
            true,
            vec![
                Argument {
                    name: "a".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
                Argument {
                    name: "b".to_owned(),
                    arg_type: TypeDescriptor::Bytes { length: 32 },
                },
            ],
            Statement::Expr {
                value: Expression::New {
                    of_type: note_ty,
                    arguments: vec![
                        Expression::Var {
                            name: "a".to_owned(),
                        },
                        Expression::Var {
                            name: "b".to_owned(),
                        },
                    ],
                },
            },
        ));

        // Leaks a private circuit parameter named `secret_key` (arg:secret_key).
        ir.add_circuit(circuit(
            "leak_arg",
            true,
            vec![Argument {
                name: "secret_key".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Expr {
                value: Expression::Var {
                    name: "secret_key".to_owned(),
                },
            },
        ));

        // 1. Bare struct name / `field:ShieldedNote` / unprefixed `ShieldedNote.blinding`
        //    must NOT suppress `field:ShieldedNote.blinding` or `field:ShieldedNote.secret`.
        // 2. Witness shorthand `secret_key` / `witness:secret_key` must NOT suppress `arg:secret_key`.
        let report = audit_ir(
            "vault",
            &ir,
            &StaticAuditOptions {
                taint_args: false,
                allow: vec![
                    "ShieldedNote".to_owned(),
                    "field:ShieldedNote".to_owned(),
                    "vault.leak_struct::ShieldedNote".to_owned(),
                    "vault.leak_struct::field:ShieldedNote".to_owned(),
                    "ShieldedNote.blinding".to_owned(),
                    "secret_key".to_owned(),
                    "witness:secret_key".to_owned(),
                    "vault.leak_arg::secret_key".to_owned(),
                ],
            },
        );
        assert!(report
            .findings
            .iter()
            .any(|f| { f.circuit == "leak_struct" && f.source == "field:ShieldedNote.blinding" }));
        assert!(report
            .findings
            .iter()
            .any(|f| { f.circuit == "leak_struct" && f.source == "field:ShieldedNote.secret" }));
        assert!(report
            .findings
            .iter()
            .any(|f| { f.circuit == "leak_arg" && f.source == "arg:secret_key" }));

        // Allowing the exact namespaced `field:ShieldedNote.blinding` suppresses ONLY
        // `blinding` while keeping `field:ShieldedNote.secret`, and `arg:secret_key`
        // suppresses `arg:secret_key`.
        let exact = audit_ir(
            "vault",
            &ir,
            &StaticAuditOptions {
                taint_args: false,
                allow: vec![
                    "vault.leak_struct::field:ShieldedNote.blinding".to_owned(),
                    "vault.leak_arg::arg:secret_key".to_owned(),
                ],
            },
        );
        assert_eq!(exact.findings.len(), 1);
        assert_eq!(exact.findings[0].source, "field:ShieldedNote.secret");
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn helper_mp005_witness_propagation_and_multi_sink_params() {
        let mut ir = empty_ir();
        // Internal helper invokes witness without constraining it.
        ir.circuits.push(circuit(
            "read_secret_helper",
            false,
            Vec::new(),
            Statement::Expr {
                value: call_witness("secret_key"),
            },
        ));
        // Internal helper invokes witness AND constrains it internally.
        ir.circuits.push(circuit(
            "verified_secret_helper",
            false,
            vec![Argument {
                name: "expected".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "h".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
                        },
                        value: Expression::Call {
                            function: "persistentHash".to_owned(),
                            function_uniq: Some(10),
                            arguments: vec![call_witness("secret_key")],
                            span: None,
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
                            message: "bad".to_owned(),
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
        // Helper that leaks its param to TWO distinct public sinks (ledger op + event emit).
        ir.circuits.push(circuit(
            "dual_sink_helper",
            false,
            vec![Argument {
                name: "x".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Seq {
                items: vec![
                    Statement::Expr {
                        value: Expression::AdtOp(AdtOpInvocation {
                            adt: "Cell".to_owned(),
                            operation: "write".to_owned(),
                            op_class: "update".to_owned(),
                            op_class_coin_index: None,
                            op_class_recipient_index: None,
                            field: Some("slot_a".to_owned()),
                            field_path: Vec::new(),
                            arguments: vec![Expression::Var {
                                name: "x".to_owned(),
                            }],
                            result_type: TypeDescriptor::Tuple { types: Vec::new() },
                            vm_ops: Vec::new(),
                            span: None,
                        }),
                    },
                    Statement::Expr {
                        value: Expression::Emit {
                            event_version: 1,
                            event_tag: 7,
                            payload_length: 32,
                            payload: Box::new(Expression::Var {
                                name: "x".to_owned(),
                            }),
                            vm_ops: Vec::new(),
                            span: None,
                        },
                    },
                ],
            },
        ));

        // Exported 1: calls `read_secret_helper`, hashes result (so no MP001), never asserts -> MP005!
        ir.circuits.push(circuit(
            "caller_unconstrained",
            true,
            Vec::new(),
            Statement::Expr {
                value: Expression::Call {
                    function: "persistentHash".to_owned(),
                    function_uniq: Some(10),
                    arguments: vec![Expression::Call {
                        function: "read_secret_helper".to_owned(),
                        function_uniq: None,
                        arguments: Vec::new(),
                        span: None,
                    }],
                    span: None,
                },
            },
        ));

        // Exported 2: calls `verified_secret_helper` -> 0 findings!
        ir.circuits.push(circuit(
            "caller_verified",
            true,
            vec![Argument {
                name: "expected".to_owned(),
                arg_type: TypeDescriptor::Bytes { length: 32 },
            }],
            Statement::Expr {
                value: Expression::Call {
                    function: "verified_secret_helper".to_owned(),
                    function_uniq: None,
                    arguments: vec![Expression::Var {
                        name: "expected".to_owned(),
                    }],
                    span: None,
                },
            },
        ));

        // Exported 3: passes witness to `dual_sink_helper` -> BOTH LedgerOp and EventEmit MP001!
        ir.circuits.push(circuit(
            "caller_dual_sink",
            true,
            Vec::new(),
            Statement::Seq {
                items: vec![
                    Statement::Const {
                        binding: BindingTarget {
                            name: "s".to_owned(),
                            binding_type: TypeDescriptor::Bytes { length: 32 },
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
                                right: Box::new(Expression::Default {
                                    of_type: TypeDescriptor::Bytes { length: 32 },
                                }),
                            }),
                            message: "nz".to_owned(),
                        },
                    },
                    Statement::Expr {
                        value: Expression::Call {
                            function: "dual_sink_helper".to_owned(),
                            function_uniq: None,
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                            span: None,
                        },
                    },
                ],
            },
        ));

        let report = audit_ir("helpers", &ir, &StaticAuditOptions::default());
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "caller_unconstrained"
                    && f.rule == AuditRule::UnconstrainedWitness
                    && f.source == "witness:secret_key"
            }),
            "expected MP005 propagated from helper, got {:?}",
            report.findings
        );
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.circuit != "caller_verified"),
            "expected 0 findings for caller_verified, got {:?}",
            report.findings
        );
        let dual_sinks: Vec<&StaticFinding> = report
            .findings
            .iter()
            .filter(|f| {
                f.circuit == "caller_dual_sink" && f.rule == AuditRule::DirectWitnessDisclosure
            })
            .collect();
        assert_eq!(
            dual_sinks.len(),
            2,
            "expected both LedgerOp and EventEmit sinks, got {dual_sinks:?}"
        );
        assert!(dual_sinks
            .iter()
            .any(|f| matches!(f.sink, SinkKind::LedgerOp { .. })));
        assert!(dual_sinks
            .iter()
            .any(|f| matches!(f.sink, SinkKind::EventEmit { .. })));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn branch_local_assert_does_not_silence_mp005() {
        let mut ir = empty_ir();
        let assert_secret = || Statement::Expr {
            value: Expression::Assert {
                cond: Box::new(Expression::Neq {
                    of_type: None,
                    left: Box::new(Expression::Var {
                        name: "s".to_owned(),
                    }),
                    right: Box::new(Expression::Default {
                        of_type: TypeDescriptor::Bytes { length: 32 },
                    }),
                }),
                message: "nz".to_owned(),
            },
        };

        // Circuit 1: `assert` only in `then` branch (no `else`) -> MUST still flag MP005!
        ir.circuits.push(circuit(
            "only_then_assert",
            true,
            vec![Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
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
                    Statement::If {
                        cond: Expression::Var {
                            name: "flag".to_owned(),
                        },
                        then: Box::new(assert_secret()),
                        r#else: None,
                    },
                    Statement::Expr {
                        value: Expression::Call {
                            function: "persistentHash".to_owned(),
                            function_uniq: Some(10),
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                            span: None,
                        },
                    },
                ],
            },
        ));

        // Circuit 2: `assert` in BOTH `then` and `else` branches -> MUST NOT flag MP005!
        ir.circuits.push(circuit(
            "both_branches_assert",
            true,
            vec![Argument {
                name: "flag".to_owned(),
                arg_type: TypeDescriptor::Boolean,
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
                    Statement::If {
                        cond: Expression::Var {
                            name: "flag".to_owned(),
                        },
                        then: Box::new(assert_secret()),
                        r#else: Some(Box::new(assert_secret())),
                    },
                    Statement::Expr {
                        value: Expression::Call {
                            function: "persistentHash".to_owned(),
                            function_uniq: Some(10),
                            arguments: vec![Expression::Var {
                                name: "s".to_owned(),
                            }],
                            span: None,
                        },
                    },
                ],
            },
        ));

        let report = audit_ir("branches", &ir, &StaticAuditOptions::default());
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "only_then_assert"
                    && f.rule == AuditRule::UnconstrainedWitness
                    && f.source == "witness:secret_key"
            }),
            "branch-local assert must not silence MP005, got {:?}",
            report.findings
        );
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.circuit != "both_branches_assert"),
            "assert in both branches must satisfy MP005, got {:?}",
            report.findings
        );
    }

    #[test]
    fn vm_ref_expression_with_i128_literal_still_detects_taint() {
        let mut ir = empty_ir();
        // Embed an `Expression::Binop` containing a `RuntimeValue::Int(u64::MAX + 1)` inside
        // a VM op `{"vm": "ref", "value": ...}` — previously silently dropped by `serde_json`.
        let big_expr = Expression::Binop {
            op: "+".to_owned(),
            bits: None,
            of_type: None,
            left: Box::new(Expression::Var {
                name: "s".to_owned(),
            }),
            right: Box::new(Expression::Literal {
                value: RuntimeValue::Int(i128::from(u64::MAX) + 1),
            }),
        };
        let big_expr_rv = moonproof_ir::to_runtime_value(&big_expr).unwrap();
        let mut ref_obj = BTreeMap::new();
        ref_obj.insert("vm".to_owned(), RuntimeValue::String("ref".to_owned()));
        ref_obj.insert("value".to_owned(), big_expr_rv);
        let mut vm_map = BTreeMap::new();
        vm_map.insert("op".to_owned(), RuntimeValue::String("push".to_owned()));
        vm_map.insert("value".to_owned(), RuntimeValue::Object(ref_obj));

        ir.circuits.push(circuit(
            "vm_ref_big_int",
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
                        value: Expression::AdtOp(AdtOpInvocation {
                            adt: "Cell".to_owned(),
                            operation: "write".to_owned(),
                            op_class: "update".to_owned(),
                            op_class_coin_index: None,
                            op_class_recipient_index: None,
                            field: Some("slot".to_owned()),
                            field_path: Vec::new(),
                            arguments: Vec::new(),
                            result_type: TypeDescriptor::Tuple { types: Vec::new() },
                            vm_ops: vec![VmInstr(vm_map)],
                            span: None,
                        }),
                    },
                ],
            },
        ));

        let report = audit_ir("vmref", &ir, &StaticAuditOptions::default());
        assert!(
            report.findings.iter().any(|f| {
                f.circuit == "vm_ref_big_int"
                    && f.rule == AuditRule::DerivedWitnessDisclosure
                    && f.source == "witness:secret_key"
            }),
            "expected MP002 via vm_ops ref containing i128 > u64::MAX, got {:?}",
            report.findings
        );
    }
}
