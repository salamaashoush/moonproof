//! Pre-built O(1) lookup tables and pre-compiled VM / FAB caches over a
//! [`RuntimeIr`].
//!
//! Constructed once in [`IrExecutable::new`](crate::IrExecutable::new) (and
//! when binding a cross-contract callee) so hot-path circuit execution avoids
//! linear scans, `BTreeMap` VM-op parsing, serde `TypeDescriptor`
//! deserialization, and repeated `Alignment` construction on every call.

use moonproof_runtime_ir::ir::{
    CircuitBody, Expression, Native, PathElement, RuntimeIr, Statement, TypeDescriptor, VmInstr,
    Witness,
};
use rustc_hash::{FxBuildHasher, FxHashMap};

use super::descriptor::{CircuitInputPlan, FabPlan};
use super::vm_decode::{compile_vm_ops, CompiledLedgerQuery};

/// Pre-compiled input and output [`FabPlan`]s for one [`CircuitBody`].
#[derive(Debug, Clone)]
pub struct CircuitIoPlan {
    pub input: Option<CircuitInputPlan>,
    pub output: Option<FabPlan>,
}

/// Pre-compiled argument and result [`FabPlan`]s for one [`Native`].
#[derive(Debug, Clone)]
pub struct NativeFabPlans {
    pub args: Vec<Option<FabPlan>>,
    pub result: Option<FabPlan>,
}

/// O(1) indices and pre-compiled query / FAB caches for a [`RuntimeIr`].
///
/// All symbol entries store indices into the owning `RuntimeIr` so the index
/// carries no AST clones and stays cheap to share via `Arc`. Query and
/// circuit-I/O caches are keyed by stable heap addresses of slices/elements
/// owned by the `Arc<RuntimeIr>` (zero `unsafe`).
#[derive(Debug, Default)]
pub struct IrIndex {
    ir_ptr: usize,
    witnesses_by_name: FxHashMap<String, usize>,
    natives_by_uniq: FxHashMap<u64, usize>,
    natives_by_name: FxHashMap<String, Vec<usize>>,
    circuits_by_uniq: FxHashMap<u64, usize>,
    circuits_by_name: FxHashMap<String, Vec<usize>>,
    exported_circuits_by_name: FxHashMap<String, usize>,
    compiled_queries: FxHashMap<(usize, usize), CompiledLedgerQuery>,
    circuit_io_by_ptr: FxHashMap<usize, CircuitIoPlan>,
    witness_result_plans: Vec<Option<FabPlan>>,
    native_plans_by_ptr: FxHashMap<usize, NativeFabPlans>,
}

impl IrIndex {
    /// Build lookup tables, pre-compiled ledger VM queries, and FAB encoding
    /// plans for every witness, native, constructor op, and circuit in `ir`.
    #[must_use]
    pub fn build(ir: &RuntimeIr) -> Self {
        let ir_ptr = std::ptr::from_ref(ir) as usize;
        let mut witnesses_by_name =
            FxHashMap::with_capacity_and_hasher(ir.witnesses.len(), FxBuildHasher);
        let mut witness_result_plans = Vec::with_capacity(ir.witnesses.len());
        for (idx, w) in ir.witnesses.iter().enumerate() {
            witnesses_by_name.entry(w.name.clone()).or_insert(idx);
            witness_result_plans.push(FabPlan::compile(&w.result_type));
        }

        let mut natives_by_uniq =
            FxHashMap::with_capacity_and_hasher(ir.natives.len(), FxBuildHasher);
        let mut natives_by_name: FxHashMap<String, Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(ir.natives.len(), FxBuildHasher);
        let mut native_plans_by_ptr =
            FxHashMap::with_capacity_and_hasher(ir.natives.len(), FxBuildHasher);
        for (idx, n) in ir.natives.iter().enumerate() {
            if let Some(u) = n.internal_uniq {
                natives_by_uniq.insert(u, idx);
            }
            natives_by_name.entry(n.name.clone()).or_default().push(idx);
            let args = n
                .arguments
                .iter()
                .map(|a| FabPlan::compile(&a.arg_type))
                .collect();
            let result = FabPlan::compile(&n.result_type);
            native_plans_by_ptr.insert(
                std::ptr::from_ref(n) as usize,
                NativeFabPlans { args, result },
            );
        }

        let mut circuits_by_uniq =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), FxBuildHasher);
        let mut circuits_by_name: FxHashMap<String, Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), FxBuildHasher);
        let mut exported_circuits_by_name =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), FxBuildHasher);
        let mut circuit_io_by_ptr =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), FxBuildHasher);
        let mut compiled_queries = FxHashMap::default();

        for init_op in &ir.constructor.init_ops {
            collect_expr_queries(init_op, &mut compiled_queries);
        }
        collect_stmt_queries(&ir.constructor.body, &mut compiled_queries);

        for (idx, c) in ir.circuits.iter().enumerate() {
            if let Some(u) = c.internal_uniq {
                circuits_by_uniq.insert(u, idx);
            }
            circuits_by_name
                .entry(c.name.clone())
                .or_default()
                .push(idx);
            if c.exported {
                exported_circuits_by_name
                    .entry(c.name.clone())
                    .or_insert(idx);
            }
            let input = CircuitInputPlan::compile(&c.arguments);
            let output = if matches!(&c.result_type, TypeDescriptor::Tuple { types } if types.is_empty())
            {
                None
            } else {
                FabPlan::compile(&c.result_type)
            };
            circuit_io_by_ptr.insert(
                std::ptr::from_ref(c) as usize,
                CircuitIoPlan { input, output },
            );
            collect_stmt_queries(&c.body, &mut compiled_queries);
        }

        Self {
            ir_ptr,
            witnesses_by_name,
            natives_by_uniq,
            natives_by_name,
            circuits_by_uniq,
            circuits_by_name,
            exported_circuits_by_name,
            compiled_queries,
            circuit_io_by_ptr,
            witness_result_plans,
            native_plans_by_ptr,
        }
    }

    /// Return `true` when this index was built for the exact `RuntimeIr`
    /// allocation at `ir`. Guards every pointer- and index-based lookup
    /// against accidental reuse with a moved or distinct IR instance.
    #[inline]
    #[must_use]
    pub fn matches_ir(&self, ir: &RuntimeIr) -> bool {
        self.ir_ptr != 0 && self.ir_ptr == std::ptr::from_ref(ir) as usize
    }

    #[inline]
    #[must_use]
    pub fn witness<'ir>(&self, ir: &'ir RuntimeIr, name: &str) -> Option<&'ir Witness> {
        if !self.matches_ir(ir) {
            return None;
        }
        let &idx = self.witnesses_by_name.get(name)?;
        ir.witnesses.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn witness_with_plan<'a, 'ir>(
        &'a self,
        ir: &'ir RuntimeIr,
        name: &str,
    ) -> Option<(&'ir Witness, Option<&'a FabPlan>)> {
        if !self.matches_ir(ir) {
            return None;
        }
        let &idx = self.witnesses_by_name.get(name)?;
        let witness = ir.witnesses.get(idx)?;
        let plan = self.witness_result_plans.get(idx).and_then(Option::as_ref);
        Some((witness, plan))
    }

    #[inline]
    #[must_use]
    pub fn native_by_uniq<'ir>(&self, ir: &'ir RuntimeIr, uniq: u64) -> Option<&'ir Native> {
        if !self.matches_ir(ir) {
            return None;
        }
        let &idx = self.natives_by_uniq.get(&uniq)?;
        ir.natives.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn native_indices_by_name(&self, ir: &RuntimeIr, name: &str) -> Option<&[usize]> {
        if !self.matches_ir(ir) {
            return None;
        }
        self.natives_by_name.get(name).map(Vec::as_slice)
    }

    #[inline]
    #[must_use]
    pub fn native_plans(&self, ir: &RuntimeIr, native: &Native) -> Option<&NativeFabPlans> {
        if !self.matches_ir(ir) {
            return None;
        }
        self.native_plans_by_ptr
            .get(&(std::ptr::from_ref(native) as usize))
    }

    #[inline]
    #[must_use]
    pub fn circuit_by_uniq<'ir>(&self, ir: &'ir RuntimeIr, uniq: u64) -> Option<&'ir CircuitBody> {
        if !self.matches_ir(ir) {
            return None;
        }
        let &idx = self.circuits_by_uniq.get(&uniq)?;
        ir.circuits.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn circuit_indices_by_name(&self, ir: &RuntimeIr, name: &str) -> Option<&[usize]> {
        if !self.matches_ir(ir) {
            return None;
        }
        self.circuits_by_name.get(name).map(Vec::as_slice)
    }

    #[inline]
    #[must_use]
    pub fn first_circuit<'ir>(&self, ir: &'ir RuntimeIr, name: &str) -> Option<&'ir CircuitBody> {
        if !self.matches_ir(ir) {
            return None;
        }
        let indices = self.circuits_by_name.get(name)?;
        let &idx = indices.first()?;
        ir.circuits.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn exported_circuit<'ir>(
        &self,
        ir: &'ir RuntimeIr,
        name: &str,
    ) -> Option<&'ir CircuitBody> {
        if !self.matches_ir(ir) {
            return None;
        }
        let &idx = self.exported_circuits_by_name.get(name)?;
        ir.circuits.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn compiled_query(
        &self,
        ir: &RuntimeIr,
        vm_ops: &[VmInstr],
    ) -> Option<&CompiledLedgerQuery> {
        if !self.matches_ir(ir) || vm_ops.is_empty() {
            return None;
        }
        self.compiled_queries
            .get(&(vm_ops.as_ptr() as usize, vm_ops.len()))
    }

    #[inline]
    #[must_use]
    pub fn circuit_io_plan(&self, ir: &RuntimeIr, circuit: &CircuitBody) -> Option<&CircuitIoPlan> {
        if !self.matches_ir(ir) {
            return None;
        }
        self.circuit_io_by_ptr
            .get(&(std::ptr::from_ref(circuit) as usize))
    }

    /// Number of pre-compiled VM-op query templates cached in this index.
    #[must_use]
    pub fn compiled_query_count(&self) -> usize {
        self.compiled_queries.len()
    }
}

fn cache_vm_ops(vm_ops: &[VmInstr], out: &mut FxHashMap<(usize, usize), CompiledLedgerQuery>) {
    if vm_ops.is_empty() {
        return;
    }
    if let Some(compiled) = compile_vm_ops(vm_ops) {
        out.insert((vm_ops.as_ptr() as usize, vm_ops.len()), compiled);
    }
}

fn collect_stmt_queries(
    stmt: &Statement,
    out: &mut FxHashMap<(usize, usize), CompiledLedgerQuery>,
) {
    match stmt {
        Statement::Seq { items } => {
            for item in items {
                collect_stmt_queries(item, out);
            }
        }
        Statement::If { cond, then, r#else } => {
            collect_expr_queries(cond, out);
            collect_stmt_queries(then, out);
            if let Some(else_branch) = r#else {
                collect_stmt_queries(else_branch, out);
            }
        }
        Statement::Const { value, .. } | Statement::Expr { value } => {
            collect_expr_queries(value, out);
        }
        Statement::ConstDestructure { .. } | Statement::Unimplemented | Statement::Noop => {}
    }
}

fn collect_expr_queries(
    expr: &Expression,
    out: &mut FxHashMap<(usize, usize), CompiledLedgerQuery>,
) {
    match expr {
        Expression::AdtOp(inv) => {
            cache_vm_ops(&inv.vm_ops, out);
            for elem in &inv.field_path {
                if let PathElement::Expr { value, .. } = elem {
                    collect_expr_queries(value, out);
                }
            }
            for arg in &inv.arguments {
                collect_expr_queries(arg, out);
            }
        }
        Expression::Emit {
            payload, vm_ops, ..
        } => {
            cache_vm_ops(vm_ops, out);
            collect_expr_queries(payload, out);
        }
        Expression::If { cond, then, r#else } => {
            collect_expr_queries(cond, out);
            collect_expr_queries(then, out);
            collect_expr_queries(r#else, out);
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            for item in items {
                collect_expr_queries(&item.value, out);
            }
        }
        Expression::Seq { items } => {
            for item in items {
                collect_expr_queries(item, out);
            }
        }
        Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
            for arg in arguments {
                collect_expr_queries(arg, out);
            }
        }
        Expression::ContractCall {
            address, arguments, ..
        } => {
            collect_expr_queries(address, out);
            for arg in arguments {
                collect_expr_queries(arg, out);
            }
        }
        Expression::Binop { left, right, .. }
        | Expression::Eq { left, right, .. }
        | Expression::Neq { left, right, .. }
        | Expression::And { left, right }
        | Expression::Or { left, right } => {
            collect_expr_queries(left, out);
            collect_expr_queries(right, out);
        }
        Expression::VectorRef { value, index, .. } | Expression::BytesRef { value, index, .. } => {
            collect_expr_queries(value, out);
            collect_expr_queries(index, out);
        }
        Expression::VectorSlice { value, start, .. }
        | Expression::BytesSlice { value, start, .. } => {
            collect_expr_queries(value, out);
            collect_expr_queries(start, out);
        }
        Expression::Assert { cond, .. } => collect_expr_queries(cond, out),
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
            collect_expr_queries(value, out);
        }
        Expression::Literal { .. }
        | Expression::Var { .. }
        | Expression::Default { .. }
        | Expression::EnumRef { .. }
        | Expression::Map { .. }
        | Expression::Fold { .. }
        | Expression::Unimplemented => {}
    }
}
