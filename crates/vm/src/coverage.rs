//! Zero-cost-when-disabled IR execution coverage collector.
//!
//! Indexes every circuit, conditional branch (`Statement::If` / `Expression::If`),
//! assertion (`Expression::Assert`), ledger ADT operation (`Expression::AdtOp`),
//! and contract event emission (`Expression::Emit`) inside a [`MoonIr`] into
//! dense `u32` site tables keyed by the stable address of each IR node.
//!
//! Because `MoonVm` owns its `MoonIr` inside an `Arc`, node addresses
//! stay fixed for the executable's lifetime and require zero `unsafe` code
//! (`std::ptr::from_ref(node) as usize`). When coverage is disabled, the
//! interpreter holds `coverage: None` and skips all tracking with a single
//! branch check.

use std::sync::Arc;

use moonproof_ir::ir::{CircuitBody, Expression, MoonIr, PathElement, Statement};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

/// Whether a conditional branch came from a statement or expression `if`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchKind {
    StmtIf,
    ExprIf,
}

#[derive(Debug, Clone)]
struct CircuitSite {
    name: String,
    internal_uniq: Option<u64>,
    exported: bool,
}

#[derive(Debug, Clone)]
struct BranchSite {
    circuit_idx: u32,
    kind: BranchKind,
}

#[derive(Debug, Clone)]
struct AssertSite {
    circuit_idx: u32,
    message: String,
}

#[derive(Debug, Clone)]
struct LedgerOpSite {
    circuit_idx: u32,
    field: Option<String>,
    adt: String,
    operation: String,
}

#[derive(Debug, Clone)]
struct EmitSite {
    circuit_idx: u32,
    event_version: u32,
    event_tag: u32,
}

/// Pre-indexed map of coverable IR sites for a single [`MoonIr`].
///
/// Built lazily the first time coverage is requested on an `MoonVm`.
#[derive(Debug, Clone)]
pub struct IrCoverageMap {
    circuits: Vec<CircuitSite>,
    branches: Vec<BranchSite>,
    asserts: Vec<AssertSite>,
    ledger_ops: Vec<LedgerOpSite>,
    emits: Vec<EmitSite>,
    circuit_by_addr: FxHashMap<usize, u32>,
    branch_by_addr: FxHashMap<usize, u32>,
    assert_by_addr: FxHashMap<usize, u32>,
    ledger_op_by_addr: FxHashMap<usize, u32>,
    emit_by_addr: FxHashMap<usize, u32>,
}

impl IrCoverageMap {
    /// Walk `ir` once in deterministic pre-order and assign dense site IDs.
    #[must_use]
    pub fn build(ir: &MoonIr) -> Self {
        let mut map = Self {
            circuits: Vec::with_capacity(ir.circuits.len()),
            branches: Vec::new(),
            asserts: Vec::new(),
            ledger_ops: Vec::new(),
            emits: Vec::new(),
            circuit_by_addr: FxHashMap::default(),
            branch_by_addr: FxHashMap::default(),
            assert_by_addr: FxHashMap::default(),
            ledger_op_by_addr: FxHashMap::default(),
            emit_by_addr: FxHashMap::default(),
        };
        for circuit in &ir.circuits {
            let Ok(circuit_idx) = u32::try_from(map.circuits.len()) else {
                break;
            };
            map.circuit_by_addr
                .insert(std::ptr::from_ref(circuit) as usize, circuit_idx);
            map.circuits.push(CircuitSite {
                name: circuit.name.clone(),
                internal_uniq: circuit.internal_uniq,
                exported: circuit.exported,
            });
            map.visit_statement(circuit_idx, &circuit.body);
        }
        map
    }

    /// Build a zeroed [`IrCoverageSnapshot`] describing all coverable sites in
    /// the IR, used to seed coverage reports before any calls occur.
    #[must_use]
    pub fn empty_snapshot(&self) -> IrCoverageSnapshot {
        self.build_snapshot(&[], &[], &[], &[], &[], &[], &[])
    }

    fn visit_statement(&mut self, circuit_idx: u32, stmt: &Statement) {
        match stmt {
            Statement::Seq { items } => {
                for item in items {
                    self.visit_statement(circuit_idx, item);
                }
            }
            Statement::If { cond, then, r#else } => {
                if let Ok(id) = u32::try_from(self.branches.len()) {
                    self.branch_by_addr
                        .insert(std::ptr::from_ref(stmt) as usize, id);
                    self.branches.push(BranchSite {
                        circuit_idx,
                        kind: BranchKind::StmtIf,
                    });
                }
                self.visit_expression(circuit_idx, cond);
                self.visit_statement(circuit_idx, then);
                if let Some(else_branch) = r#else {
                    self.visit_statement(circuit_idx, else_branch);
                }
            }
            Statement::Const { value, .. } | Statement::Expr { value } => {
                self.visit_expression(circuit_idx, value);
            }
            Statement::ConstDestructure { .. } | Statement::Unimplemented | Statement::Noop => {}
        }
    }

    fn visit_expression(&mut self, circuit_idx: u32, expr: &Expression) {
        match expr {
            Expression::If { cond, then, r#else } => {
                self.register_branch(circuit_idx, expr, BranchKind::ExprIf);
                self.visit_expression(circuit_idx, cond);
                self.visit_expression(circuit_idx, then);
                self.visit_expression(circuit_idx, r#else);
            }
            Expression::Assert { cond, message } => {
                if let Ok(id) = u32::try_from(self.asserts.len()) {
                    self.assert_by_addr
                        .insert(std::ptr::from_ref(expr) as usize, id);
                    self.asserts.push(AssertSite {
                        circuit_idx,
                        message: message.clone(),
                    });
                }
                self.visit_expression(circuit_idx, cond);
            }
            Expression::AdtOp(inv) => {
                if inv.adt != "Kernel" {
                    if let Ok(id) = u32::try_from(self.ledger_ops.len()) {
                        self.ledger_op_by_addr
                            .insert(std::ptr::from_ref(expr) as usize, id);
                        self.ledger_ops.push(LedgerOpSite {
                            circuit_idx,
                            field: inv.field.clone(),
                            adt: inv.adt.clone(),
                            operation: inv.operation.clone(),
                        });
                    }
                }
                for elem in &inv.field_path {
                    if let PathElement::Expr { value, .. } = elem {
                        self.visit_expression(circuit_idx, value);
                    }
                }
                for arg in &inv.arguments {
                    self.visit_expression(circuit_idx, arg);
                }
            }
            Expression::Emit {
                event_version,
                event_tag,
                payload,
                ..
            } => {
                if let Ok(id) = u32::try_from(self.emits.len()) {
                    self.emit_by_addr
                        .insert(std::ptr::from_ref(expr) as usize, id);
                    self.emits.push(EmitSite {
                        circuit_idx,
                        event_version: *event_version,
                        event_tag: *event_tag,
                    });
                }
                self.visit_expression(circuit_idx, payload);
            }
            other => self.visit_expression_children(circuit_idx, other),
        }
    }

    fn register_branch<T>(&mut self, circuit_idx: u32, node: &T, kind: BranchKind) {
        if let Ok(id) = u32::try_from(self.branches.len()) {
            self.branch_by_addr
                .insert(std::ptr::from_ref(node) as usize, id);
            self.branches.push(BranchSite { circuit_idx, kind });
        }
    }

    fn visit_expression_children(&mut self, circuit_idx: u32, expr: &Expression) {
        match expr {
            Expression::Tuple { items } | Expression::Vector { items } => {
                for item in items {
                    self.visit_expression(circuit_idx, &item.value);
                }
            }
            Expression::Seq { items } => {
                for item in items {
                    self.visit_expression(circuit_idx, item);
                }
            }
            Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
                for arg in arguments {
                    self.visit_expression(circuit_idx, arg);
                }
            }
            Expression::ContractCall {
                address, arguments, ..
            } => {
                self.visit_expression(circuit_idx, address);
                for arg in arguments {
                    self.visit_expression(circuit_idx, arg);
                }
            }
            Expression::Binop { left, right, .. }
            | Expression::Eq { left, right, .. }
            | Expression::Neq { left, right, .. }
            | Expression::And { left, right }
            | Expression::Or { left, right } => {
                self.visit_expression(circuit_idx, left);
                self.visit_expression(circuit_idx, right);
            }
            Expression::VectorRef { value, index, .. }
            | Expression::BytesRef { value, index, .. } => {
                self.visit_expression(circuit_idx, value);
                self.visit_expression(circuit_idx, index);
            }
            Expression::VectorSlice { value, start, .. }
            | Expression::BytesSlice { value, start, .. } => {
                self.visit_expression(circuit_idx, value);
                self.visit_expression(circuit_idx, start);
            }
            Expression::EltRef { value, .. }
            | Expression::TupleRef { value, .. }
            | Expression::TupleSlice { value, .. }
            | Expression::Not { value }
            | Expression::Assign { value, .. }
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
            | Expression::CastToEnum { value, .. } => {
                self.visit_expression(circuit_idx, value);
            }
            Expression::If { .. }
            | Expression::Assert { .. }
            | Expression::AdtOp(_)
            | Expression::Emit { .. }
            | Expression::Literal { .. }
            | Expression::Var { .. }
            | Expression::Default { .. }
            | Expression::EnumRef { .. }
            | Expression::Map { .. }
            | Expression::Fold { .. }
            | Expression::Unimplemented => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_snapshot(
        &self,
        circuit_calls: &[u64],
        branch_then: &[u64],
        branch_else: &[u64],
        assert_pass: &[u64],
        assert_fail: &[u64],
        ledger_op_hits: &[u64],
        emit_hits: &[u64],
    ) -> IrCoverageSnapshot {
        let mut circuits: Vec<CircuitIrCoverage> = self
            .circuits
            .iter()
            .enumerate()
            .map(|(i, site)| CircuitIrCoverage {
                name: site.name.clone(),
                internal_uniq: site.internal_uniq,
                exported: site.exported,
                calls: circuit_calls.get(i).copied().unwrap_or(0),
                branches: Vec::new(),
                asserts: Vec::new(),
                ledger_ops: Vec::new(),
                emits: Vec::new(),
            })
            .collect();

        for (i, site) in self.branches.iter().enumerate() {
            if let Some(circuit) = circuits.get_mut(site.circuit_idx as usize) {
                circuit.branches.push(BranchCoverage {
                    kind: site.kind,
                    then_hits: branch_then.get(i).copied().unwrap_or(0),
                    else_hits: branch_else.get(i).copied().unwrap_or(0),
                });
            }
        }
        for (i, site) in self.asserts.iter().enumerate() {
            if let Some(circuit) = circuits.get_mut(site.circuit_idx as usize) {
                circuit.asserts.push(AssertCoverage {
                    message: site.message.clone(),
                    pass_hits: assert_pass.get(i).copied().unwrap_or(0),
                    fail_hits: assert_fail.get(i).copied().unwrap_or(0),
                });
            }
        }
        for (i, site) in self.ledger_ops.iter().enumerate() {
            if let Some(circuit) = circuits.get_mut(site.circuit_idx as usize) {
                circuit.ledger_ops.push(LedgerOpCoverage {
                    field: site.field.clone(),
                    adt: site.adt.clone(),
                    operation: site.operation.clone(),
                    hits: ledger_op_hits.get(i).copied().unwrap_or(0),
                });
            }
        }
        for (i, site) in self.emits.iter().enumerate() {
            if let Some(circuit) = circuits.get_mut(site.circuit_idx as usize) {
                circuit.emits.push(EmitCoverage {
                    event_version: site.event_version,
                    event_tag: site.event_tag,
                    hits: emit_hits.get(i).copied().unwrap_or(0),
                });
            }
        }

        IrCoverageSnapshot { circuits }
    }
}

/// Live mutable hit counters accumulated during one or more circuit executions.
#[derive(Debug, Clone)]
pub struct IrCoverageCollector {
    map: Arc<IrCoverageMap>,
    circuit_calls: Vec<u64>,
    branch_then: Vec<u64>,
    branch_else: Vec<u64>,
    assert_pass: Vec<u64>,
    assert_fail: Vec<u64>,
    ledger_op_hits: Vec<u64>,
    emit_hits: Vec<u64>,
}

impl IrCoverageCollector {
    /// Create a fresh zeroed collector bound to `map`.
    #[must_use]
    pub fn new(map: Arc<IrCoverageMap>) -> Self {
        let circuit_calls = vec![0; map.circuits.len()];
        let branch_then = vec![0; map.branches.len()];
        let branch_else = vec![0; map.branches.len()];
        let assert_pass = vec![0; map.asserts.len()];
        let assert_fail = vec![0; map.asserts.len()];
        let ledger_op_hits = vec![0; map.ledger_ops.len()];
        let emit_hits = vec![0; map.emits.len()];
        Self {
            map,
            circuit_calls,
            branch_then,
            branch_else,
            assert_pass,
            assert_fail,
            ledger_op_hits,
            emit_hits,
        }
    }

    /// Reset all counters to zero (e.g. before replaying a call tree attempt).
    pub fn clear(&mut self) {
        self.circuit_calls.fill(0);
        self.branch_then.fill(0);
        self.branch_else.fill(0);
        self.assert_pass.fill(0);
        self.assert_fail.fill(0);
        self.ledger_op_hits.fill(0);
        self.emit_hits.fill(0);
    }

    /// Record entry into `circuit`.
    pub fn record_circuit(&mut self, circuit: &CircuitBody) {
        let addr = std::ptr::from_ref(circuit) as usize;
        if let Some(&id) = self.map.circuit_by_addr.get(&addr) {
            self.circuit_calls[id as usize] += 1;
        }
    }

    /// Record a taken arm of `Statement::If`.
    pub fn record_stmt_if(&mut self, stmt: &Statement, taken_then: bool) {
        let addr = std::ptr::from_ref(stmt) as usize;
        if let Some(&id) = self.map.branch_by_addr.get(&addr) {
            if taken_then {
                self.branch_then[id as usize] += 1;
            } else {
                self.branch_else[id as usize] += 1;
            }
        }
    }

    /// Record a taken arm of `Expression::If`.
    pub fn record_expr_if(&mut self, expr: &Expression, taken_then: bool) {
        let addr = std::ptr::from_ref(expr) as usize;
        if let Some(&id) = self.map.branch_by_addr.get(&addr) {
            if taken_then {
                self.branch_then[id as usize] += 1;
            } else {
                self.branch_else[id as usize] += 1;
            }
        }
    }

    /// Record an `Expression::Assert` outcome (`passed == true` or reverted).
    pub fn record_assert(&mut self, expr: &Expression, passed: bool) {
        let addr = std::ptr::from_ref(expr) as usize;
        if let Some(&id) = self.map.assert_by_addr.get(&addr) {
            if passed {
                self.assert_pass[id as usize] += 1;
            } else {
                self.assert_fail[id as usize] += 1;
            }
        }
    }

    /// Record execution of an `Expression::AdtOp` ledger operation.
    pub fn record_adt_op(&mut self, expr: &Expression) {
        let addr = std::ptr::from_ref(expr) as usize;
        if let Some(&id) = self.map.ledger_op_by_addr.get(&addr) {
            self.ledger_op_hits[id as usize] += 1;
        }
    }

    /// Record execution of an `Expression::Emit` event emission.
    pub fn record_emit(&mut self, expr: &Expression) {
        let addr = std::ptr::from_ref(expr) as usize;
        if let Some(&id) = self.map.emit_by_addr.get(&addr) {
            self.emit_hits[id as usize] += 1;
        }
    }

    /// Freeze the current counters into a serializable, mergeable snapshot.
    #[must_use]
    pub fn snapshot(&self) -> IrCoverageSnapshot {
        self.map.build_snapshot(
            &self.circuit_calls,
            &self.branch_then,
            &self.branch_else,
            &self.assert_pass,
            &self.assert_fail,
            &self.ledger_op_hits,
            &self.emit_hits,
        )
    }
}

/// Serializable deep IR coverage snapshot for one contract.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrCoverageSnapshot {
    #[serde(default)]
    pub circuits: Vec<CircuitIrCoverage>,
}

/// Deep IR coverage counters for a single circuit (exported or internal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitIrCoverage {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_uniq: Option<u64>,
    pub exported: bool,
    #[serde(default)]
    pub calls: u64,
    #[serde(default)]
    pub branches: Vec<BranchCoverage>,
    #[serde(default)]
    pub asserts: Vec<AssertCoverage>,
    #[serde(default)]
    pub ledger_ops: Vec<LedgerOpCoverage>,
    #[serde(default)]
    pub emits: Vec<EmitCoverage>,
}

/// Hit counts for one conditional branch (`then` and `else`/fallthrough arms).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchCoverage {
    pub kind: BranchKind,
    #[serde(default)]
    pub then_hits: u64,
    #[serde(default)]
    pub else_hits: u64,
}

/// Hit counts for one `assert` site (both passing and reverting executions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssertCoverage {
    pub message: String,
    #[serde(default)]
    pub pass_hits: u64,
    #[serde(default)]
    pub fail_hits: u64,
}

/// Hit count for one ledger ADT operation site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerOpCoverage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub adt: String,
    pub operation: String,
    #[serde(default)]
    pub hits: u64,
}

/// Hit count for one contract event `emit` site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmitCoverage {
    pub event_version: u32,
    pub event_tag: u32,
    #[serde(default)]
    pub hits: u64,
}

/// Rolled-up numeric totals across one or more [`IrCoverageSnapshot`]s.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrCoverageTotals {
    pub exported_circuits_hit: usize,
    pub exported_circuits_total: usize,
    pub internal_circuits_hit: usize,
    pub internal_circuits_total: usize,
    pub branch_arms_hit: usize,
    pub branch_arms_total: usize,
    pub asserts_passed: usize,
    pub asserts_reverted: usize,
    pub asserts_total: usize,
    pub ledger_ops_hit: usize,
    pub ledger_ops_total: usize,
    pub emits_hit: usize,
    pub emits_total: usize,
}

impl IrCoverageTotals {
    /// Accumulate `other` into `self`.
    pub fn add(&mut self, other: Self) {
        self.exported_circuits_hit += other.exported_circuits_hit;
        self.exported_circuits_total += other.exported_circuits_total;
        self.internal_circuits_hit += other.internal_circuits_hit;
        self.internal_circuits_total += other.internal_circuits_total;
        self.branch_arms_hit += other.branch_arms_hit;
        self.branch_arms_total += other.branch_arms_total;
        self.asserts_passed += other.asserts_passed;
        self.asserts_reverted += other.asserts_reverted;
        self.asserts_total += other.asserts_total;
        self.ledger_ops_hit += other.ledger_ops_hit;
        self.ledger_ops_total += other.ledger_ops_total;
        self.emits_hit += other.emits_hit;
        self.emits_total += other.emits_total;
    }
}

impl IrCoverageSnapshot {
    /// Merge hit counts from `other` into `self` (used across multiple calls
    /// and across parallel test processes).
    pub fn merge(&mut self, other: &Self) {
        for incoming in &other.circuits {
            if let Some(existing) = self.circuits.iter_mut().find(|c| {
                c.name == incoming.name
                    && c.internal_uniq == incoming.internal_uniq
                    && c.exported == incoming.exported
            }) {
                existing.calls += incoming.calls;
                for (dst, src) in existing.branches.iter_mut().zip(&incoming.branches) {
                    dst.then_hits += src.then_hits;
                    dst.else_hits += src.else_hits;
                }
                for (dst, src) in existing.asserts.iter_mut().zip(&incoming.asserts) {
                    dst.pass_hits += src.pass_hits;
                    dst.fail_hits += src.fail_hits;
                }
                for (dst, src) in existing.ledger_ops.iter_mut().zip(&incoming.ledger_ops) {
                    dst.hits += src.hits;
                }
                for (dst, src) in existing.emits.iter_mut().zip(&incoming.emits) {
                    dst.hits += src.hits;
                }
            } else {
                self.circuits.push(incoming.clone());
            }
        }
    }

    /// Compute rolled-up totals across all circuits in this snapshot.
    #[must_use]
    pub fn totals(&self) -> IrCoverageTotals {
        let mut t = IrCoverageTotals::default();
        for c in &self.circuits {
            if c.exported {
                t.exported_circuits_total += 1;
                if c.calls > 0 {
                    t.exported_circuits_hit += 1;
                }
            } else {
                t.internal_circuits_total += 1;
                if c.calls > 0 {
                    t.internal_circuits_hit += 1;
                }
            }
            for b in &c.branches {
                t.branch_arms_total += 2;
                if b.then_hits > 0 {
                    t.branch_arms_hit += 1;
                }
                if b.else_hits > 0 {
                    t.branch_arms_hit += 1;
                }
            }
            for a in &c.asserts {
                t.asserts_total += 1;
                if a.pass_hits > 0 {
                    t.asserts_passed += 1;
                }
                if a.fail_hits > 0 {
                    t.asserts_reverted += 1;
                }
            }
            for op in &c.ledger_ops {
                t.ledger_ops_total += 1;
                if op.hits > 0 {
                    t.ledger_ops_hit += 1;
                }
            }
            for ev in &c.emits {
                t.emits_total += 1;
                if ev.hits > 0 {
                    t.emits_hit += 1;
                }
            }
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ir::ir::{
        Argument, CircuitBody, Constructor, Expression, MoonIr, StateValue, Statement,
        TypeDescriptor,
    };
    use moonproof_ir::RuntimeValue;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;

    use crate::{CircuitCallContext, ConstructorContext, MoonVm, NoWitnesses, TraceLevel};

    #[allow(clippy::default_trait_access)]
    fn sample_ir() -> MoonIr {
        MoonIr {
            schema_version: moonproof_ir::SCHEMA_VERSION,
            compiler_version: "test".to_owned(),
            language_version: "0.28".to_owned(),
            runtime_version: "0.14".to_owned(),
            contracts: Vec::new(),
            ledger: Vec::new(),
            witnesses: Vec::new(),
            natives: Vec::new(),
            circuits: vec![
                CircuitBody {
                    name: "check".to_owned(),
                    internal_name: "check".to_owned(),
                    internal_uniq: Some(1),
                    exported: true,
                    pure: false,
                    proof: true,
                    arguments: vec![Argument {
                        name: "flag".to_owned(),
                        arg_type: TypeDescriptor::Boolean,
                    }],
                    result_type: TypeDescriptor::Boolean,
                    body: Statement::Seq {
                        items: vec![
                            Statement::Expr {
                                value: Expression::Assert {
                                    cond: Box::new(Expression::Var {
                                        name: "flag".to_owned(),
                                    }),
                                    message: "flag must be true".to_owned(),
                                },
                            },
                            Statement::If {
                                cond: Expression::Var {
                                    name: "flag".to_owned(),
                                },
                                then: Box::new(Statement::Expr {
                                    value: Expression::Call {
                                        function: "helper".to_owned(),
                                        function_uniq: Some(2),
                                        arguments: vec![Expression::Var {
                                            name: "flag".to_owned(),
                                        }],
                                        span: None,
                                    },
                                }),
                                r#else: Some(Box::new(Statement::Expr {
                                    value: Expression::Literal {
                                        value: RuntimeValue::Bool(false),
                                    },
                                })),
                            },
                        ],
                    },
                },
                CircuitBody {
                    name: "helper".to_owned(),
                    internal_name: "helper".to_owned(),
                    internal_uniq: Some(2),
                    exported: false,
                    pure: true,
                    proof: false,
                    arguments: vec![Argument {
                        name: "x".to_owned(),
                        arg_type: TypeDescriptor::Boolean,
                    }],
                    result_type: TypeDescriptor::Boolean,
                    body: Statement::Expr {
                        value: Expression::If {
                            cond: Box::new(Expression::Var {
                                name: "x".to_owned(),
                            }),
                            then: Box::new(Expression::Literal {
                                value: RuntimeValue::Bool(true),
                            }),
                            r#else: Box::new(Expression::Literal {
                                value: RuntimeValue::Bool(false),
                            }),
                        },
                    },
                },
            ],
            descriptors: Default::default(),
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
            type_roles: Default::default(),
        }
    }

    #[tokio::test]
    async fn collector_tracks_branches_asserts_reverts_and_internal_helpers() {
        let exec = MoonVm::new(Arc::new(sample_ir()), Arc::new(NoWitnesses));
        let signing_key = moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32]).unwrap();
        let coin_pk = crate::CoinPublicKey([0x22u8; 32]);
        let init = exec
            .initialize(
                ConstructorContext {
                    initial_private_state: RuntimeValue::Null,
                    initial_zswap_local_state: crate::CompactZswapLocalState::empty(coin_pk),
                    coin_public_key: coin_pk,
                    signing_key,
                    time: Some(Timestamp::from_secs(0)),
                },
                RuntimeValue::Null,
            )
            .await
            .unwrap();

        let make_ctx = || CircuitCallContext {
            contract_address: ContractAddress(HashOutput([0x33u8; 32])),
            contract_state: init.initial_contract_state.clone(),
            private_state: RuntimeValue::Null,
            ledger_parameters: INITIAL_PARAMETERS,
            coin_public_key: coin_pk,
            tblock: Timestamp::from_secs(0),
        };

        let mut cov_ok = IrCoverageCollector::new(exec.coverage_map());
        exec.execute_circuit_instrumented(
            "check",
            make_ctx(),
            RuntimeValue::Bool(true),
            TraceLevel::Off,
            None,
            Some(&mut cov_ok),
        )
        .await
        .expect("flag=true succeeds");

        let mut cov_revert = IrCoverageCollector::new(exec.coverage_map());
        let err = exec
            .execute_circuit_instrumented(
                "check",
                make_ctx(),
                RuntimeValue::Bool(false),
                TraceLevel::Off,
                None,
                Some(&mut cov_revert),
            )
            .await
            .expect_err("flag=false reverts");
        assert!(matches!(
            err,
            crate::ContractRuntimeError::AssertionFailed(ref msg) if msg == "flag must be true"
        ));

        let mut merged = exec.coverage_map().empty_snapshot();
        merged.merge(&cov_ok.snapshot());
        merged.merge(&cov_revert.snapshot());

        let totals = merged.totals();
        assert_eq!(totals.exported_circuits_hit, 1);
        assert_eq!(totals.exported_circuits_total, 1);
        assert_eq!(totals.internal_circuits_hit, 1);
        assert_eq!(totals.internal_circuits_total, 1);
        // Two If sites (4 arms total); flag=true took `then` on both.
        assert_eq!(totals.branch_arms_total, 4);
        assert_eq!(totals.branch_arms_hit, 2);
        // Single assert both passed AND reverted!
        assert_eq!(totals.asserts_total, 1);
        assert_eq!(totals.asserts_passed, 1);
        assert_eq!(totals.asserts_reverted, 1);

        let check = &merged.circuits[0];
        assert_eq!(check.calls, 2);
        assert_eq!(check.asserts[0].pass_hits, 1);
        assert_eq!(check.asserts[0].fail_hits, 1);
        assert_eq!(check.branches[0].then_hits, 1);
        assert_eq!(check.branches[0].else_hits, 0);
        let helper = &merged.circuits[1];
        assert_eq!(helper.calls, 1);
        assert_eq!(helper.branches[0].then_hits, 1);
    }
}
