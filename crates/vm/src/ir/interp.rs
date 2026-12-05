//! Statement / Expression walker — the runtime interpreter.
//!
//! Holds the mutable bookkeeping a circuit accumulates during
//! execution (public transcript, witness outputs, popeq reads, the
//! current contract state, the local variable scope) and walks the
//! body IR producing an [`ExecuteCircuitResult`]-shaped output.
//!
//! Today this handles the registry-shape body — `Statement::Seq` /
//! `Const` / `Expr`, `Expression::Var` / `Literal` / `Call` (witness
//! only) / `AdtOp` / `EltRef`. Surfaces a clear `Unimplemented`
//! error for anything else so callers know exactly which IR node
//! the interpreter needs to grow next.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use moonproof_ir::ir::{
    AdtOpInvocation, CircuitBody, Expression, FieldType, IntLit, MoonIr, Statement, TupleItem,
    TypeDescriptor, VmInstr,
};
use moonproof_ir::RuntimeValue as Value;
use moonproof_ledger::base_crypto::cost_model::RunningCost;
use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::context::{Effects, QueryContext};
use moonproof_ledger::onchain_runtime::cost_model::INITIAL_COST_MODEL;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::{GatherEvent, ResultModeGather};
use moonproof_ledger::onchain_runtime::state::{ChargedState, ContractState, StateValue};
use moonproof_ledger::onchain_runtime::vm_value::{ValueStrength, VmValue};
use moonproof_ledger::storage::db::InMemoryDB;
use rustc_hash::{FxBuildHasher, FxHashMap};

use super::descriptor::{decode_aligned_value_full, encode_literal, FabPlan};
use super::error::{IrDriverError, Result};
use super::index::{IrIndex, NativeFabPlans};
use super::vm_decode::{
    analyze_ops, decode_op, CompiledLedgerQuery, CompiledQueryBody, EvalScope, QueryFlags,
};
use super::witnesses::Witnesses;
use crate::cross_contract::CallTreeRun;
use crate::zswap_local::{CompactZswapLocalState, CompactZswapOutput};

/// Process-wide cached empty [`Effects`] to avoid allocating 9 empty storage
/// MPTs on every circuit call.
static EMPTY_EFFECTS: LazyLock<Effects<InMemoryDB>> = LazyLock::new(Effects::default);

/// Process-wide cached VM-stack representation of an empty [`Effects`] record
/// (`stack[1]`). Cloning this is a single `Arc` refcount increment.
static EMPTY_EFFECTS_VM: LazyLock<VmValue<InMemoryDB>> = LazyLock::new(|| (&*EMPTY_EFFECTS).into());

/// Process-wide cached empty [`ContractState`] used as a placeholder during
/// single-session constructor execution before building the final `ContractState`.
static EMPTY_CONTRACT_STATE: LazyLock<ContractState<InMemoryDB>> =
    LazyLock::new(ContractState::default);

/// Cheap O(1) clone of an empty [`Effects`] record.
#[inline]
#[must_use]
pub(crate) fn empty_effects() -> Effects<InMemoryDB> {
    EMPTY_EFFECTS.clone()
}

/// Cheap O(1) clone of an empty [`ContractState`].
#[inline]
#[must_use]
pub(crate) fn empty_contract_state() -> ContractState<InMemoryDB> {
    EMPTY_CONTRACT_STATE.clone()
}

#[inline]
fn effects_is_empty(effects: &Effects<InMemoryDB>) -> bool {
    effects.claimed_nullifiers.is_empty()
        && effects.claimed_shielded_receives.is_empty()
        && effects.claimed_shielded_spends.is_empty()
        && effects.claimed_contract_calls.is_empty()
        && effects.shielded_mints.is_empty()
        && effects.unshielded_mints.is_empty()
        && effects.unshielded_inputs.is_empty()
        && effects.unshielded_outputs.is_empty()
        && effects.claimed_unshielded_spends.is_empty()
}

/// Apply `ChargedState::update` with the exact same cost-model closures used
/// by `QueryContext::query`, once at circuit exit when state actually changed.
fn update_charged_state(
    charged: &ChargedState<InMemoryDB>,
    new_state: StateValue<InMemoryDB>,
) -> ChargedState<InMemoryDB> {
    let cost_model = &INITIAL_COST_MODEL;
    let (new_charged_state, _state_cost) = charged.update(
        new_state,
        |writes, deletes| {
            RunningCost::compute(
                cost_model.gc_rcmap_constant
                    + cost_model.gc_rcmap_coeff_keys_removed_size * deletes
                    + cost_model.update_rcmap_constant
                    + cost_model.update_rcmap_coeff_keys_added_size * writes
                    + cost_model.get_writes_constant
                    + cost_model.get_writes_coeff_keys_added_size * writes,
            )
        },
        |budget| {
            (budget.compute_time / cost_model.gc_rcmap_coeff_keys_removed_size).into_atomic_units(1)
                as usize
        },
    );
    new_charged_state
}

/// Persistent on-chain VM stack threaded across sequential `AdtOp`, `Emit`,
/// and `claimContractCall` queries within a single circuit or constructor run.
///
/// Calls `moonproof_ledger::onchain_runtime::vm::run_program` directly on the
/// 3-slot stack `[ctx_vm, effects_vm, state_vm]` without rebuilding MPTs via
/// `QueryContext::to_vm_stack()`, decoding `Effects::try_from`, or running
/// `ChargedState::update` between ops.
#[derive(Debug, Clone)]
pub struct VmSession {
    stack: [VmValue<InMemoryDB>; 3],
    ctx_materialized: bool,
    effects_touched: bool,
    state_mutated: bool,
}

impl VmSession {
    /// Start a session directly from a raw contract `StateValue` (used by
    /// `MoonVm::initialize` to run `init_ops` + `constructor.body` in
    /// one session before constructing `ContractState` once).
    #[must_use]
    pub(crate) fn from_state_value(initial_state: StateValue<InMemoryDB>) -> Self {
        Self {
            stack: [
                VmValue::new(ValueStrength::Weak, StateValue::Null),
                EMPTY_EFFECTS_VM.clone(),
                VmValue::new(ValueStrength::Strong, initial_state),
            ],
            ctx_materialized: false,
            effects_touched: false,
            state_mutated: false,
        }
    }

    /// Start a session from contract state and effects.
    #[must_use]
    pub(crate) fn from_state_and_effects(
        contract_state: &ContractState<InMemoryDB>,
        effects: &Effects<InMemoryDB>,
    ) -> Self {
        let effects_vm = if effects_is_empty(effects) {
            EMPTY_EFFECTS_VM.clone()
        } else {
            effects.into()
        };
        Self {
            stack: [
                VmValue::new(ValueStrength::Weak, StateValue::Null),
                effects_vm,
                VmValue::new(ValueStrength::Strong, contract_state.data.get_ref().clone()),
            ],
            ctx_materialized: false,
            effects_touched: false,
            state_mutated: false,
        }
    }

    /// Start a session from an [`InterpState`]'s current contract state and effects.
    #[must_use]
    fn from_interp_state(state: &InterpState<'_>) -> Self {
        Self::from_state_and_effects(&state.contract_state, &state.effects)
    }

    /// Flush this session back into `contract_state.data` and `effects`.
    pub(crate) fn sync_into(
        self,
        contract_state: &mut ContractState<InMemoryDB>,
        effects: &mut Effects<InMemoryDB>,
    ) -> Result<()> {
        let [_ctx, effects_vm, state_vm] = self.stack;
        if self.effects_touched {
            *effects = Effects::try_from(effects_vm)
                .map_err(|e| IrDriverError::VmOp(format!("decoding VM effects failed: {e:?}")))?;
        }
        if self.state_mutated && &state_vm.value != contract_state.data.get_ref() {
            contract_state.data = update_charged_state(&contract_state.data, state_vm.value);
        }
        Ok(())
    }

    /// Lazily materialize `stack[0]` (`ctx_vm`) the first time a query reads
    /// call context.
    pub(crate) fn ensure_context(
        &mut self,
        contract_state: &ContractState<InMemoryDB>,
        address: ContractAddress,
        tblock: Timestamp,
        coin_commitments: &[(moonproof_ledger::coin_structure::coin::Commitment, u64)],
        caller: Option<ContractAddress>,
    ) {
        if !self.ctx_materialized {
            let qctx = query_context(
                contract_state,
                address,
                tblock,
                coin_commitments,
                caller,
                &EMPTY_EFFECTS,
            );
            self.stack[0] = VmValue::from(&qctx);
            self.ctx_materialized = true;
        }
    }

    /// Execute `ops` directly on `self.stack` via `vm::run_program`, checking
    /// the exact 3-slot stack and strong-state invariants enforced by
    /// `QueryContext::query`.
    pub(crate) fn run_ops(
        &mut self,
        ops: &[Op<ResultModeGather, InMemoryDB>],
        flags: QueryFlags,
        err_context: impl FnOnce() -> String,
    ) -> Result<Vec<GatherEvent<InMemoryDB>>> {
        let res = match moonproof_ledger::onchain_runtime::vm::run_program(
            &self.stack,
            ops,
            None,
            &INITIAL_COST_MODEL,
        ) {
            Ok(res) => res,
            Err(e) => return Err(IrDriverError::VmOp(format!("{}: {e:?}", err_context()))),
        };

        let mut res_stack = res.stack;
        if res_stack.len() != 3 {
            return Err(IrDriverError::VmOp(format!(
                "{}: FinalStackWrongLength (got {})",
                err_context(),
                res_stack.len()
            )));
        }
        let new_state = res_stack.pop().expect("len == 3");
        if new_state.strength != ValueStrength::Strong {
            return Err(IrDriverError::VmOp(format!(
                "{}: WeakStateReturned",
                err_context()
            )));
        }
        let new_effects = res_stack.pop().expect("len == 3");
        let new_ctx = res_stack.pop().expect("len == 3");
        self.stack = [new_ctx, new_effects, new_state];
        self.effects_touched |= flags.touches_effects;
        self.state_mutated |= flags.mutates_state;
        Ok(res.events)
    }

    /// Consume the session and return the resulting contract `StateValue`.
    #[must_use]
    pub(crate) fn into_state_value(self) -> StateValue<InMemoryDB> {
        let [_ctx, _effects, state] = self.stack;
        state.value
    }
}

/// Fast non-cryptographic variable map used for interpreter `locals` and
/// `args` scopes.
pub type VarMap = FxHashMap<String, Value>;

/// Mutable state the interpreter maintains during a single circuit
/// execution.
pub struct InterpState<'a> {
    pub ir: &'a MoonIr,
    /// Optional pre-built O(1) lookup index over `ir`. Populated by
    /// `MoonVm`; falls back to linear scan when `None`.
    pub index: Option<&'a IrIndex>,
    pub contract_state: ContractState<InMemoryDB>,
    pub contract_address: ContractAddress,
    pub private_state: Value,
    pub locals: VarMap,
    pub args: VarMap,
    pub public_transcript: Vec<Op<ResultModeGather, InMemoryDB>>,
    pub private_transcript_outputs: Vec<AlignedValue>,
    pub popeq_read_results: Vec<AlignedValue>,
    pub witnesses: Arc<dyn Witnesses>,
    /// Pre-registered coin commitments for `update-with-coin-check`
    /// op-classes. The on-chain VM walks `context[1] (com_indices)`
    /// to look up the coin's merkle-tree index when executing
    /// `Cell.writeCoin` and similar ops. The wallet normally injects
    /// these from the live chain state; for offline/test runs the
    /// host can pre-populate them. Empty by default.
    pub coin_commitments: Vec<(moonproof_ledger::coin_structure::coin::Commitment, u64)>,
    /// Compact-runtime-side zswap local state — accumulates
    /// `CompactZswapOutput`s and `QualifiedInfo` inputs as the
    /// circuit invokes the `createZswapOutput` / `createZswapInput`
    /// kernel witnesses. The call-tx pipeline reads this and runs
    /// it through `zswap_state_to_offer` to attach the resulting
    /// `Offer<ProofPreimage>` to the wrapped `Transaction`.
    pub next_zswap_local_state: CompactZswapLocalState,
    /// Contract events emitted by `emit` (MIP-0002), in emission order.
    /// The on-chain VM surfaces each as a `GatherEvent::Log`; the
    /// indexer exposes the same values through `contractEvents`.
    pub emitted_events: Vec<EmittedEvent>,
    /// Block time the circuit runs at, read by `blockTime*` kernel
    /// calls through the query context.
    pub tblock: Timestamp,
    /// The contract that called this one, for a cross-contract callee.
    pub caller: Option<ContractAddress>,
    /// The call tree this circuit runs in. `None` when the host ran it
    /// on its own, which refuses cross-contract calls.
    pub call_tree: Option<&'a mut CallTreeRun>,
    /// What the call has claimed and moved so far: each VM query starts
    /// from it and leaves its additions here, as one call's queries share
    /// one effects record on the ledger.
    pub effects: moonproof_ledger::onchain_runtime::context::Effects<InMemoryDB>,
    /// Persistent on-chain VM stack threaded across sequential
    /// `AdtOp` / `Emit` / `claimContractCall` queries within this circuit
    /// execution. Lazily constructed on the first ledger op (so pure
    /// circuits never touch VM state) and synced back to
    /// `contract_state.data` + `effects` via [`Self::sync_from_query_context`].
    pub vm_session: Option<VmSession>,
    /// Human-readable contract label for execution traces.
    pub contract_label: String,
    /// Currently executing circuit name for execution traces.
    pub circuit_name: String,
    /// Optional execution trace sink (`None` when tracing is disabled).
    pub trace: Option<&'a mut crate::trace::ExecutionTrace>,
    /// Trace verbosity level when `trace` is `Some`.
    pub trace_level: crate::trace::TraceLevel,
    /// Call nesting depth (`0` for root, `+1` per cross-contract hop).
    pub trace_depth: usize,
    /// Optional IR execution coverage collector (`None` when disabled).
    pub coverage: Option<&'a mut crate::coverage::IrCoverageCollector>,
}

impl InterpState<'_> {
    /// Flush the persistent [`VmSession`] back into `contract_state.data`
    /// and `effects`, returning an error if effects decoding fails.
    pub(crate) fn try_sync_from_query_context(&mut self) -> Result<()> {
        if let Some(session) = self.vm_session.take() {
            session.sync_into(&mut self.contract_state, &mut self.effects)?;
        }
        Ok(())
    }

    /// Flush the persistent [`VmSession`] back into `contract_state.data`
    /// and `effects` after executing statements or expressions.
    ///
    /// Direct callers of [`run_statement`] or [`eval_expression`] that construct
    /// [`InterpState`] manually (rather than using [`MoonVm`](crate::`MoonVm`))
    /// must invoke this method before reading `self.contract_state` or `self.effects`
    /// so ledger updates accumulated in `self.vm_session` are committed.
    pub fn sync_from_query_context(&mut self) {
        if let Err(err) = self.try_sync_from_query_context() {
            tracing::error!("sync_from_query_context failed: {err}");
        }
    }
}

/// The query context VM ops run in, filled the way compact-runtime's
/// `createInitialQueryContext` fills it: the contract's own address and
/// token balance and the block time. The coin commitments let
/// `update-with-coin-check` op-classes (e.g. `Cell.writeCoin`) resolve
/// their merkle-tree index; without them the VM raises
/// `ExpectedCell(null)` walking `context[1]`.
pub(crate) fn query_context(
    contract_state: &ContractState<InMemoryDB>,
    address: ContractAddress,
    tblock: Timestamp,
    coin_commitments: &[(moonproof_ledger::coin_structure::coin::Commitment, u64)],
    caller: Option<ContractAddress>,
    effects: &moonproof_ledger::onchain_runtime::context::Effects<InMemoryDB>,
) -> QueryContext<InMemoryDB> {
    let mut qctx = QueryContext::new(contract_state.data.clone(), address);
    qctx.effects = effects.clone();
    qctx.call_context.own_address = address;
    qctx.call_context.tblock = tblock;
    qctx.call_context.balance = contract_state.balance.clone();
    qctx.call_context.caller =
        caller.map(moonproof_ledger::coin_structure::coin::PublicAddress::Contract);
    for (commitment, mt_index) in coin_commitments {
        qctx.call_context.com_indices =
            qctx.call_context.com_indices.insert(*commitment, *mt_index);
    }
    qctx
}

/// One `emit` occurrence: the tag and version the contract declared,
/// plus the state value the VM logged.
#[derive(Debug, Clone)]
pub struct EmittedEvent {
    /// The contract whose circuit emitted the event.
    pub contract_address: ContractAddress,
    pub version: u32,
    pub tag: u32,
    pub value: moonproof_ledger::onchain_runtime::state::StateValue<InMemoryDB>,
}

/// Walk a Statement tree, threading mutable interpreter state. Returns
/// the last-expression value (the circuit's implicit return), or
/// `Value::Null` if no expression contributed a value.
pub fn run_statement(state: &mut InterpState<'_>, stmt: &Statement) -> Result<Value> {
    match stmt {
        Statement::Seq { items } => {
            let mut last = Value::Null;
            for item in items {
                last = run_statement(state, item)?;
            }
            Ok(last)
        }
        Statement::Const { binding, value } => {
            let evaluated = eval_expression(state, value)?;
            state.locals.insert(binding.name.clone(), evaluated);
            Ok(Value::Null)
        }
        Statement::ConstDestructure { bindings } => {
            // Compact `const`-without-value: forward-declare locals so
            // a subsequent `Expression::Assign` to the same name can
            // bind them. Mirrors Compact source like `let t: Uint<128>;`
            // where `t` is filled in by an `assign` later in the same
            // block.
            for binding in bindings {
                state.locals.insert(binding.name.clone(), Value::Null);
            }
            Ok(Value::Null)
        }
        Statement::If { cond, then, r#else } => {
            let cond_v = eval_expression(state, cond)?;
            let cond_b = cond_v.as_bool().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("if cond not bool: {cond_v}"))
            })?;
            if let Some(cov) = state.coverage.as_deref_mut() {
                cov.record_stmt_if(stmt, cond_b);
            }
            if cond_b {
                run_statement(state, then)
            } else if let Some(else_b) = r#else {
                run_statement(state, else_b)
            } else {
                Ok(Value::Null)
            }
        }
        Statement::Expr { value } => eval_expression(state, value),
        Statement::Unimplemented => Err(IrDriverError::unimplemented(
            "Statement::Unimplemented sentinel from IR",
        )),
        Statement::Noop => Ok(Value::Null),
    }
}

/// Evaluate an expression, possibly with side effects on
/// `InterpState` (witness calls update `private_transcript_outputs`;
/// adt-op invocations append to `public_transcript` and update
/// `contract_state`).
pub fn eval_expression(state: &mut InterpState<'_>, expr: &Expression) -> Result<Value> {
    match expr {
        Expression::Var { name } => eval_var(state, name),
        Expression::Literal { value } => Ok(value.clone()),
        Expression::Default { of_type } => default_value_for_descriptor(of_type),
        Expression::Call {
            function,
            function_uniq,
            arguments,
            ..
        } => eval_call(state, function, *function_uniq, arguments),
        Expression::AdtOp(invocation) => eval_adt_op_tracked(state, expr, invocation),
        Expression::Tuple { items } | Expression::Vector { items } => eval_items(state, items),
        Expression::EltRef { .. }
        | Expression::TupleSlice { .. }
        | Expression::VectorSlice { .. }
        | Expression::BytesSlice { .. }
        | Expression::TupleRef { .. }
        | Expression::VectorRef { .. }
        | Expression::BytesRef { .. } => eval_access(state, expr),
        Expression::Fold {
            length,
            function,
            initial,
            arguments,
        } => eval_fold(state, length, function, initial, arguments),
        Expression::Map {
            length,
            function,
            arguments,
        } => eval_map(state, length, function, arguments),
        Expression::Seq { items } => eval_seq(state, items),
        Expression::If { cond, then, r#else } => eval_if(state, expr, cond, then, r#else),
        Expression::Not { value } => eval_not(state, value),
        Expression::And { left, right } => eval_and(state, left, right),
        Expression::Or { left, right } => eval_or(state, left, right),
        Expression::Eq {
            left,
            right,
            of_type,
        } => eval_equality(state, of_type.as_ref(), left, right).map(Value::Bool),
        Expression::Neq {
            left,
            right,
            of_type,
        } => eval_equality(state, of_type.as_ref(), left, right).map(|eq| Value::Bool(!eq)),
        Expression::Assert { cond, message } => eval_assert(state, expr, cond, message),
        Expression::New { of_type, arguments } => eval_new(state, of_type, arguments),
        Expression::SafeCast { .. }
        | Expression::Cast { .. }
        | Expression::DowncastUnsigned { .. }
        | Expression::CastFromBytes { .. }
        | Expression::FieldToBytes { .. }
        | Expression::CastToField { .. }
        | Expression::CastFromField { .. }
        | Expression::VectorToBytes { .. }
        | Expression::BytesToVector { .. }
        | Expression::CastFromEnum { .. }
        | Expression::CastToEnum { .. } => eval_conversion(state, expr),
        // Contract event emission (MIP-0002). The payload is evaluated
        // for its effects and bound length; the recorded event itself
        // is produced by replaying `vm_ops` against the ledger, the
        // same path `public-ledger` operations take.
        Expression::Emit {
            payload,
            payload_length,
            vm_ops,
            event_version,
            event_tag,
            ..
        } => eval_emit(
            state,
            expr,
            payload,
            *payload_length,
            vm_ops,
            *event_version,
            *event_tag,
        ),
        Expression::Assign { name, value } => eval_assign(state, name, value),
        Expression::Binop {
            op,
            of_type,
            left,
            right,
            ..
        } => {
            let l = eval_expression(state, left)?;
            let r = eval_expression(state, right)?;
            eval_binop(op, of_type.as_ref(), &l, &r)
        }
        Expression::EnumRef { of_type, variant } => eval_enum_ref(of_type, variant),
        Expression::ContractCall {
            circuit,
            address,
            address_type,
            arguments,
            ..
        } => eval_contract_call(state, circuit, address, address_type, arguments),
        Expression::Unimplemented => Err(IrDriverError::unimplemented(format!(
            "Expression variant: {expr:?}"
        ))),
    }
}

/// The indexing and slicing expressions.
fn eval_access(state: &mut InterpState<'_>, expr: &Expression) -> Result<Value> {
    match expr {
        Expression::EltRef { value, field, .. } => eval_elt_ref(state, value, field),
        Expression::TupleSlice {
            value,
            start,
            length,
            ..
        } => eval_tuple_slice(state, value, start, length),
        Expression::VectorSlice {
            value,
            start,
            length,
            ..
        } => eval_vector_slice(state, value, start, length),
        Expression::BytesSlice {
            value,
            start,
            length,
            ..
        } => eval_bytes_slice(state, value, start, length),
        Expression::TupleRef { value, index } => eval_tuple_ref(state, value, index),
        Expression::VectorRef { value, index, .. } => eval_vector_ref(state, value, index),
        Expression::BytesRef { value, index, .. } => eval_bytes_ref(state, value, index),
        other => Err(IrDriverError::unimplemented(format!(
            "Expression variant: {other:?}"
        ))),
    }
}

/// The casts and representation changes between value shapes.
fn eval_conversion(state: &mut InterpState<'_>, expr: &Expression) -> Result<Value> {
    match expr {
        Expression::SafeCast { value, .. } | Expression::Cast { value, .. } => {
            // Casts only matter at the AlignedValue boundary —
            // descriptors carry the alignment widths. The JSON-typed
            // value is invariant under Compact's static casts.
            eval_expression(state, value)
        }
        Expression::DowncastUnsigned { value, to_bits, .. } => {
            eval_downcast_unsigned(state, value, to_bits)
        }
        Expression::CastFromBytes { to, length, value } => {
            eval_cast_from_bytes(state, to, *length, value)
        }
        Expression::FieldToBytes {
            length,
            field_type,
            value,
        } => eval_field_to_bytes(state, *length, *field_type, value),
        // Move a value into a field, carried as the canonical 32-byte LE
        // form the field encoders expect.
        Expression::CastToField {
            field_type, value, ..
        } => {
            let v = eval_expression(state, value)?;
            let n = super::curve::value_as_u256(&v, "cast-to-field operand")?;
            let n = super::curve::cast_to_field(*field_type, n)?;
            Ok(Value::Bytes(n.to_le_bytes().to_vec()))
        }
        // Narrow a field element to a `Uint` bounded by `maxval`.
        // Mirrors print-typescript.ss, which lowers this to the same
        // bound check `downcast-unsigned` performs.
        Expression::CastFromField { maxval, value, .. } => {
            eval_cast_from_field(state, maxval, value)
        }
        Expression::VectorToBytes { length, value } => eval_vector_to_bytes(state, *length, value),
        Expression::BytesToVector { length, value } => eval_bytes_to_vector(state, *length, value),
        Expression::CastFromEnum {
            from: from_desc,
            to,
            value,
        } => eval_cast_from_enum(state, from_desc, to, value),
        Expression::CastToEnum { to, value, .. } => eval_cast_to_enum(state, to, value),
        other => Err(IrDriverError::unimplemented(format!(
            "Expression variant: {other:?}"
        ))),
    }
}

fn eval_seq(state: &mut InterpState<'_>, items: &[Expression]) -> Result<Value> {
    let mut last = Value::Null;
    for item in items {
        last = eval_expression(state, item)?;
    }
    Ok(last)
}

fn value_as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        _ => None,
    }
}

fn eval_not(state: &mut InterpState<'_>, value: &Expression) -> Result<Value> {
    let v = eval_expression(state, value)?;
    let b = value_as_bool(&v)
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("not on non-bool: {v}")))?;
    Ok(Value::Bool(!b))
}

fn eval_equality(
    state: &mut InterpState<'_>,
    of_type: Option<&TypeDescriptor>,
    left: &Expression,
    right: &Expression,
) -> Result<bool> {
    let l = eval_expression(state, left)?;
    let r = eval_expression(state, right)?;
    values_equal_typed(of_type, &l, &r)
}

fn eval_var(state: &InterpState<'_>, name: &str) -> Result<Value> {
    // First check args (circuit inputs), then locals
    // (Const-bound values).
    if let Some(v) = state.args.get(name) {
        return Ok(v.clone());
    }
    state
        .locals
        .get(name)
        .cloned()
        .ok_or_else(|| IrDriverError::UnboundVariable(name.to_owned()))
}

fn eval_elt_ref(state: &mut InterpState<'_>, value: &Expression, field: &str) -> Result<Value> {
    let v = eval_expression(state, value)?;
    let obj = v
        .as_object()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("elt-ref on non-object: {v}")))?;
    obj.get(field)
        .cloned()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("field '{field}' not in struct {v}")))
}

fn eval_items(state: &mut InterpState<'_>, items: &[TupleItem]) -> Result<Value> {
    // Tuple and Vector use the same JSON shape — both produce
    // an array of items. The IR distinguishes them only at the
    // type level (Tuple is a tuple of mixed types, Vector is a
    // homogeneous fixed-length array). Runtime semantics are
    // identical.
    let mut resolved: Vec<Value> = Vec::with_capacity(items.len());
    for item in items {
        match item.kind.as_str() {
            "single" => resolved.push(eval_expression(state, &item.value)?),
            "spread" => {
                // `[...rest, x]` — the inner value is itself an
                // array; flatten its elements into the parent
                // sequence.
                let inner = eval_expression(state, &item.value)?;
                let arr = inner.as_array().cloned().ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!("spread item not array: {inner}"))
                })?;
                resolved.extend(arr);
            }
            other => {
                return Err(IrDriverError::unimplemented(format!(
                    "TupleItem kind '{other}'"
                )));
            }
        }
    }
    Ok(Value::Array(resolved))
}

fn eval_tuple_slice(
    state: &mut InterpState<'_>,
    value: &Expression,
    start: &IntLit,
    length: &IntLit,
) -> Result<Value> {
    // Compact's `slice<N>(vec, k)` lowers to TupleSlice when
    // `k` is a literal constant: take `length` consecutive
    // elements starting at `start`.
    let v = eval_expression(state, value)?;
    let arr = v
        .as_array()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("tuple-slice on non-array: {v}")))?;
    let start_u = start
        .as_u32()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("tuple-slice start out of u32: {start}")))?
        as usize;
    let length_u = length.as_u32().ok_or_else(|| {
        IrDriverError::InvalidIr(format!("tuple-slice length out of u32: {length}"))
    })? as usize;
    if start_u
        .checked_add(length_u)
        .is_none_or(|end| end > arr.len())
    {
        return Err(IrDriverError::TypeMismatch(format!(
            "tuple-slice [{start_u}..{}] out of bounds (input len={})",
            start_u.saturating_add(length_u),
            arr.len()
        )));
    }
    Ok(Value::Array(arr[start_u..start_u + length_u].to_vec()))
}

fn eval_vector_slice(
    state: &mut InterpState<'_>,
    value: &Expression,
    start: &Expression,
    length: &IntLit,
) -> Result<Value> {
    // Like TupleSlice but `start` is a runtime Expression.
    let v = eval_expression(state, value)?;
    let arr = v
        .as_array()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("vector-slice on non-array: {v}")))?;
    let start_v = eval_expression(state, start)?;
    let start_u = super::descriptor::json_as_u128(&start_v)? as usize;
    let length_u = length.as_u32().ok_or_else(|| {
        IrDriverError::InvalidIr(format!("vector-slice length out of u32: {length}"))
    })? as usize;
    if start_u
        .checked_add(length_u)
        .is_none_or(|end| end > arr.len())
    {
        return Err(IrDriverError::TypeMismatch(format!(
            "vector-slice [{start_u}..{}] out of bounds (input len={})",
            start_u.saturating_add(length_u),
            arr.len()
        )));
    }
    Ok(Value::Array(arr[start_u..start_u + length_u].to_vec()))
}

fn eval_bytes_slice(
    state: &mut InterpState<'_>,
    value: &Expression,
    start: &Expression,
    length: &IntLit,
) -> Result<Value> {
    // Slice a byte buffer. Returns `length` bytes starting at
    // byte index `start`.
    let v = eval_expression(state, value)?;
    let bytes = v.as_bytes().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("bytes-slice on non-bytes value: {v}"))
    })?;
    let start_v = eval_expression(state, start)?;
    let start_u = super::descriptor::json_as_u128(&start_v)? as usize;
    let length_u = length.as_u32().ok_or_else(|| {
        IrDriverError::InvalidIr(format!("bytes-slice length out of u32: {length}"))
    })? as usize;
    if start_u
        .checked_add(length_u)
        .is_none_or(|end| end > bytes.len())
    {
        return Err(IrDriverError::TypeMismatch(format!(
            "bytes-slice [{start_u}..{}] out of bounds (input len={})",
            start_u.saturating_add(length_u),
            bytes.len()
        )));
    }
    Ok(Value::Bytes(bytes[start_u..start_u + length_u].to_vec()))
}

fn eval_tuple_ref(
    state: &mut InterpState<'_>,
    value: &Expression,
    index: &IntLit,
) -> Result<Value> {
    let v = eval_expression(state, value)?;
    let arr = v
        .as_array()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("tuple-ref on non-array: {v}")))?;
    let idx = index
        .as_u32()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("tuple-ref index out of u32: {index}")))?
        as usize;
    arr.get(idx).cloned().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "tuple-ref index {idx} out of bounds (len={})",
            arr.len()
        ))
    })
}

fn eval_vector_ref(
    state: &mut InterpState<'_>,
    value: &Expression,
    index: &Expression,
) -> Result<Value> {
    // Like TupleRef but `index` is itself an Expression
    // (computed at runtime). Same indexing semantics.
    let v = eval_expression(state, value)?;
    let arr = v
        .as_array()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("vector-ref on non-array: {v}")))?;
    let idx_v = eval_expression(state, index)?;
    let idx = super::descriptor::json_as_u128(&idx_v)? as usize;
    arr.get(idx).cloned().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "vector-ref index {idx} out of bounds (len={})",
            arr.len()
        ))
    })
}

fn eval_if(
    state: &mut InterpState<'_>,
    expr: &Expression,
    cond: &Expression,
    then: &Expression,
    r#else: &Expression,
) -> Result<Value> {
    let c = eval_expression(state, cond)?;
    let cb = value_as_bool(&c)
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("if cond not bool: {c}")))?;
    if let Some(cov) = state.coverage.as_deref_mut() {
        cov.record_expr_if(expr, cb);
    }
    if cb {
        eval_expression(state, then)
    } else {
        eval_expression(state, r#else)
    }
}

fn eval_and(state: &mut InterpState<'_>, left: &Expression, right: &Expression) -> Result<Value> {
    let l = eval_expression(state, left)?
        .as_bool()
        .ok_or_else(|| IrDriverError::TypeMismatch("and lhs not bool".into()))?;
    if !l {
        return Ok(Value::Bool(false));
    }
    let r = eval_expression(state, right)?
        .as_bool()
        .ok_or_else(|| IrDriverError::TypeMismatch("and rhs not bool".into()))?;
    Ok(Value::Bool(r))
}

fn eval_or(state: &mut InterpState<'_>, left: &Expression, right: &Expression) -> Result<Value> {
    let l = eval_expression(state, left)?
        .as_bool()
        .ok_or_else(|| IrDriverError::TypeMismatch("or lhs not bool".into()))?;
    if l {
        return Ok(Value::Bool(true));
    }
    let r = eval_expression(state, right)?
        .as_bool()
        .ok_or_else(|| IrDriverError::TypeMismatch("or rhs not bool".into()))?;
    Ok(Value::Bool(r))
}

fn eval_assert(
    state: &mut InterpState<'_>,
    expr: &Expression,
    cond: &Expression,
    message: &str,
) -> Result<Value> {
    let c = eval_expression(state, cond)?;
    let cb = value_as_bool(&c)
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("assert cond not bool: {c}")))?;
    if let Some(cov) = state.coverage.as_deref_mut() {
        cov.record_assert(expr, cb);
    }
    if !cb {
        if let Some(trace) = state.trace.as_deref_mut() {
            trace.push(crate::trace::TraceEvent::AssertFailed {
                contract: state.contract_label.clone(),
                circuit: state.circuit_name.clone(),
                message: message.to_owned(),
                depth: state.trace_depth,
            });
        }
        return Err(IrDriverError::AssertionFailed(message.to_owned()));
    }
    // The assert returns a unit (empty tuple). Use null to
    // surface "no value" — every consumer ignores asserts'
    // return values.
    Ok(Value::Null)
}

fn eval_downcast_unsigned(
    state: &mut InterpState<'_>,
    value: &Expression,
    to_bits: &IntLit,
) -> Result<Value> {
    // Verify the runtime value fits within the target inclusive upper bound.
    // Note: despite the historical IR field name `to-bits`, both `compactc`
    // and `compact-lift` emit the inclusive `maxval` (e.g. `65535` for
    // `Uint<16>`, `4294967295` for `Uint<32>`, `18446744073709551615` for
    // `Uint<64>`, or arbitrary `M` for `Uint<0..M>`).
    let v = eval_expression(state, value)?;
    let n = super::curve::value_as_u256(&v, "downcast-unsigned operand")?;
    let max = to_bits.as_u256().ok_or_else(|| {
        IrDriverError::InvalidIr(format!("downcast-unsigned bound is negative: {to_bits}"))
    })?;
    if n > max {
        return Err(IrDriverError::TypeMismatch(format!(
            "downcast to max {max} overflows: {n}"
        )));
    }
    Ok(v)
}

fn eval_field_to_bytes(
    state: &mut InterpState<'_>,
    length: u32,
    field_type: Option<FieldType>,
    value: &Expression,
) -> Result<Value> {
    // Compact's `field->bytes`: take a field element, write it
    // little-endian as N bytes, error if it exceeds N. Mirrors
    // `compact-runtime/dist/casts.js::convertFieldToBytes`.
    //
    // `value_as_u256` covers every shape a field value arrives
    // in — the canonical 32-byte LE form, a small integer, and
    // the decimal string arithmetic promotes to past `u128`.
    // The secp fields exceed `u128` routinely, so the width has
    // to be 256-bit here regardless of `field_type`.
    let v = eval_expression(state, value)?;
    let n = length as usize;
    let what = field_type.map_or("field->bytes", |_| "field->bytes operand");
    let bytes = super::curve::value_as_u256(&v, what)?
        .to_le_bytes()
        .to_vec();
    // Verify the value fits in N bytes (any non-zero high bytes are an overflow).
    for (i, &byte) in bytes.iter().enumerate() {
        if i >= n && byte != 0 {
            return Err(IrDriverError::VmOp(format!(
                "field->bytes: value 0x{} does not fit in {n} bytes",
                hex::encode(&bytes)
            )));
        }
    }
    let mut out = vec![0u8; n];
    let copy_len = bytes.len().min(n);
    out[..copy_len].copy_from_slice(&bytes[..copy_len]);
    Ok(Value::Bytes(out))
}

fn eval_cast_from_field(
    state: &mut InterpState<'_>,
    maxval: &IntLit,
    value: &Expression,
) -> Result<Value> {
    let v = eval_expression(state, value)?;
    let n = super::curve::value_as_u256(&v, "cast-from-field operand")?;
    let max = maxval.as_u256().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("cast-from-field maxval is negative: {maxval}"))
    })?;
    if n > max {
        return Err(IrDriverError::VmOp(format!(
            "cast from Field or Uint value to smaller Uint value failed: \
             {n} is greater than {max}"
        )));
    }
    Ok(super::descriptor::uint_value_u256(n))
}

fn eval_adt_op_tracked(
    state: &mut InterpState<'_>,
    expr: &Expression,
    invocation: &AdtOpInvocation,
) -> Result<Value> {
    let val = execute_adt_op(state, invocation)?;
    if let Some(cov) = state.coverage.as_deref_mut() {
        cov.record_adt_op(expr);
    }
    Ok(val)
}

fn eval_emit(
    state: &mut InterpState<'_>,
    expr: &Expression,
    payload: &Expression,
    payload_length: u32,
    vm_ops: &[VmInstr],
    event_version: u32,
    event_tag: u32,
) -> Result<Value> {
    let payload_value = eval_expression(state, payload)?;
    let encoded = super::curve::value_as_u256(&payload_value, "emit payload")
        .map(|n| n.to_le_bytes().to_vec())
        .or_else(|_| {
            payload_value.as_bytes().map(<[u8]>::to_vec).ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "emit payload is neither bytes nor numeric: {payload_value}"
                ))
            })
        })?;
    let n = payload_length as usize;
    if encoded.len() < n {
        return Err(IrDriverError::TypeMismatch(format!(
            "emit payload is {} bytes, declared {n}",
            encoded.len()
        )));
    }
    let shadowed = state
        .locals
        .insert(moonproof_ir::EMIT_PAYLOAD_VAR.to_owned(), payload_value);
    let events = run_vm_ops(state, vm_ops);
    match shadowed {
        Some(v) => state
            .locals
            .insert(moonproof_ir::EMIT_PAYLOAD_VAR.to_owned(), v),
        None => state.locals.remove(moonproof_ir::EMIT_PAYLOAD_VAR),
    };
    let events = events.map_err(|e| {
        IrDriverError::VmOp(format!(
            "emit (version {event_version}, tag {event_tag}) vm-ops failed: {e}"
        ))
    })?;
    for ev in events {
        if let GatherEvent::Log(item) = ev {
            state.emitted_events.push(EmittedEvent {
                contract_address: state.contract_address,
                version: event_version,
                tag: event_tag,
                value: item.data.clone(),
            });
            if let Some(trace) = state.trace.as_deref_mut() {
                trace.push(crate::trace::TraceEvent::EmitEvent {
                    contract: state.contract_label.clone(),
                    version: event_version,
                    tag: event_tag,
                    depth: state.trace_depth,
                });
            }
        }
    }
    if let Some(cov) = state.coverage.as_deref_mut() {
        cov.record_emit(expr);
    }
    // `emit` is a statement in Compact — its value is unit.
    Ok(Value::Array(Vec::new()))
}

fn eval_vector_to_bytes(
    state: &mut InterpState<'_>,
    length: u32,
    value: &Expression,
) -> Result<Value> {
    // Compact's `vector->bytes` packs `Vector<N, Uint<8>>`
    // elements into a single `Bytes<N>` byte buffer.
    let v = eval_expression(state, value)?;
    let arr = v.as_array().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("vector->bytes input not array: {v}"))
    })?;
    let n = length as usize;
    if arr.len() != n {
        return Err(IrDriverError::TypeMismatch(format!(
            "vector->bytes expected {n} elements, got {}",
            arr.len()
        )));
    }
    let mut out = Vec::with_capacity(n);
    for elt in arr {
        let byte = elt
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| {
                IrDriverError::TypeMismatch(format!("vector->bytes element not u8: {elt}"))
            })?;
        out.push(byte);
    }
    Ok(Value::Bytes(out))
}

fn eval_bytes_to_vector(
    state: &mut InterpState<'_>,
    length: u32,
    value: &Expression,
) -> Result<Value> {
    // Inverse of VectorToBytes: split a Bytes<N> buffer into
    // N u8 elements.
    let v = eval_expression(state, value)?;
    let bytes = v.as_bytes().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("bytes->vector input not bytes: {v}"))
    })?;
    let n = length as usize;
    if bytes.len() != n {
        return Err(IrDriverError::TypeMismatch(format!(
            "bytes->vector expected {n} bytes, got {}",
            bytes.len()
        )));
    }
    Ok(Value::Array(
        bytes.iter().map(|&b| Value::Int(i128::from(b))).collect(),
    ))
}

fn eval_cast_from_enum(
    state: &mut InterpState<'_>,
    from_desc: &TypeDescriptor,
    to: &TypeDescriptor,
    value: &Expression,
) -> Result<Value> {
    // `(e as Uint<N>)` — convert an enum variant to its
    // numeric tag. The enum descriptor's `elements` order is
    // canonical: variant `i` maps to numeric `i`. The IR's
    // JSON shape for an enum variant is `Value::String(name)`;
    // resolve it back to the index by walking the source
    // enum's element list.
    let v = eval_expression(state, value)?;
    // The enum's element list is read from the IR-driver's typed
    // `from` field (`from_desc` below), not re-derived from the
    // inner `value` expression.
    let variant = v.as_str().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("cast-from-enum input not a string: {v}"))
    })?;
    // Look up the variant in the enclosing IR's enum
    // declarations. The IR caries the source enum on the
    // expression's `from` field, but our typed mirror only
    // exposes the descriptor's `elements` list directly.
    let elements = match from_desc {
        TypeDescriptor::Enum { elements, .. } => elements,
        other => {
            return Err(IrDriverError::TypeMismatch(format!(
                "cast-from-enum 'from' descriptor not an Enum: {other:?}"
            )));
        }
    };
    let idx = elements.iter().position(|e| e == variant).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "cast-from-enum: variant '{variant}' not in enum {elements:?}"
        ))
    })?;
    // Bound-check against the target Uint's max value.
    if let TypeDescriptor::Uint { maxval, .. } = to {
        if let Some(max) = maxval.as_u128() {
            if (idx as u128) > max {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-enum: variant index {idx} exceeds Uint maxval {max}"
                )));
            }
        }
    }
    if matches!(to, TypeDescriptor::Uint { .. }) {
        Ok(Value::Int(i128::from(idx as u64)))
    } else {
        // A field holds its value as 32 little-endian bytes.
        Ok(Value::Bytes(
            ethnum::U256::from(idx as u64).to_le_bytes().to_vec(),
        ))
    }
}

fn eval_cast_to_enum(
    state: &mut InterpState<'_>,
    to: &TypeDescriptor,
    value: &Expression,
) -> Result<Value> {
    // `(u as MyEnum)` — convert a numeric tag back to the
    // matching enum variant. The Compact runtime emits a
    // bounds check at the source level; we mirror that here.
    let v = eval_expression(state, value)?;
    let tag = super::curve::value_as_u256(&v, "cast-to-enum")?;
    let idx = usize::try_from(tag).unwrap_or(usize::MAX);
    let elements = match to {
        TypeDescriptor::Enum { elements, .. } => elements,
        other => {
            return Err(IrDriverError::TypeMismatch(format!(
                "cast-to-enum 'to' descriptor not an Enum: {other:?}"
            )));
        }
    };
    let variant = elements.get(idx).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "cast-to-enum: tag {idx} out of range for enum (variants={})",
            elements.len()
        ))
    })?;
    Ok(Value::String(variant.clone()))
}

fn eval_bytes_ref(
    state: &mut InterpState<'_>,
    value: &Expression,
    index: &Expression,
) -> Result<Value> {
    // Indexed read into a Bytes<N> — returns a single Uint<8>.
    let v = eval_expression(state, value)?;
    let bytes = v
        .as_bytes()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("bytes-ref input not bytes: {v}")))?;
    let idx_v = eval_expression(state, index)?;
    let idx = super::descriptor::json_as_u128(&idx_v)? as usize;
    let byte = *bytes.get(idx).ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "bytes-ref index {idx} out of bounds (len={})",
            bytes.len()
        ))
    })?;
    Ok(Value::Int(i128::from(byte)))
}

fn eval_assign(state: &mut InterpState<'_>, name: &str, value: &Expression) -> Result<Value> {
    // Compact `name = expr` — re-bind the local. Used inside
    // `Expression::Seq` to fold computation into a previously
    // forward-declared `Statement::ConstDestructure` binding,
    // or to mutate a regular local. The expression's value is
    // the assigned value, so e.g. `(assign t = x; assert (>= t
    // y); t - y)` works.
    let v = eval_expression(state, value)?;
    state.locals.insert(name.to_owned(), v.clone());
    Ok(v)
}

fn eval_enum_ref(of_type: &TypeDescriptor, variant: &str) -> Result<Value> {
    // Variant strings are produced as JSON strings; the type
    // descriptor is carried so encoders can re-resolve to a
    // u8 atom on the wire.
    match of_type {
        TypeDescriptor::Enum { elements, name } => {
            if !elements.iter().any(|v| v == variant) {
                return Err(IrDriverError::TypeMismatch(format!(
                    "enum {name} has no variant '{variant}' (variants: {elements:?})"
                )));
            }
            Ok(Value::String(variant.to_owned()))
        }
        other => Err(IrDriverError::TypeMismatch(format!(
            "enum-ref descriptor not an Enum: {other:?}"
        ))),
    }
}

/// Evaluate `Expression::CastFromBytes` for any target type that the
/// JS runtime's `casts.js` supports: `Field`, `Uint<bits>`, and
/// `Bytes<L>` (no-op).
///
/// Bytes are read **little-endian** per
/// `compact-runtime/dist/casts.js::convertBytesTo*`. The input
/// expression's evaluated JSON form must be a hex-encoded byte string
/// of exactly `length` bytes.
fn eval_cast_from_bytes(
    state: &mut InterpState<'_>,
    to: &TypeDescriptor,
    length: u32,
    value: &Expression,
) -> Result<Value> {
    let v = eval_expression(state, value)?;
    let bytes: Vec<u8> = v
        .as_bytes()
        .ok_or_else(|| {
            IrDriverError::TypeMismatch(format!("cast-from-bytes input not bytes: {v}"))
        })?
        .to_vec();
    let length_u = length as usize;
    if bytes.len() != length_u {
        return Err(IrDriverError::TypeMismatch(format!(
            "cast-from-bytes Bytes<{length_u}> received {} bytes",
            bytes.len()
        )));
    }
    match to {
        TypeDescriptor::Field => {
            // Zero-pad to 32 bytes (Fr's LE repr length); validate.
            let mut buf = bytes;
            buf.resize(32, 0);
            if moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&buf).is_none() {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes: value 0x{} exceeds Fr modulus",
                    hex::encode(&buf)
                )));
            }
            Ok(Value::Bytes(buf))
        }
        TypeDescriptor::Uint { maxval, .. } => {
            // Per `convertBytesToUint`: read LE, verify ≤ maxval.
            let max = maxval.as_u256().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes Uint maxval is negative: {maxval}"
                ))
            })?;
            let n = super::curve::value_as_u256(&Value::Bytes(bytes), "cast-from-bytes")?;
            if n > max {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes: value {n} exceeds Uint maxval {max}"
                )));
            }
            Ok(super::descriptor::uint_value_u256(n))
        }
        TypeDescriptor::Bytes { length: target_len } => {
            // Bytes<N> -> Bytes<M> is a width re-tag (N must equal M
            // since the source descriptor enforces exact length). We
            // already validated the input length above.
            if *target_len != length {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes Bytes<{length}> -> Bytes<{target_len}> width mismatch"
                )));
            }
            Ok(v)
        }
        TypeDescriptor::Alias { of, .. } => eval_cast_from_bytes(state, of, length, value),
        TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => {
            use moonproof_ledger::foreign_curve::{self as fc, ForeignCurve};
            let curve = match to {
                TypeDescriptor::Secp256k1Point => ForeignCurve::Secp256k1,
                TypeDescriptor::Secp256r1Point => ForeignCurve::Secp256r1,
                _ => ForeignCurve::Curve25519,
            };
            let pt = fc::from_bytes(curve, &bytes)
                .map_err(|e| IrDriverError::VmOp(format!("cast-from-bytes to {to:?}: {e}")))?;
            Ok(super::curve::affine_to_value(curve, &pt))
        }
        // `convertBytesToField`: a byte vector of any length, read
        // little-endian and reduced modulo the field. Only `Field`
        // itself refuses an out-of-range value, above.
        other => {
            let modulus = FieldType::of_descriptor(other)
                .and_then(super::curve::modulus_of)
                .ok_or_else(|| {
                    IrDriverError::unimplemented(format!("cast-from-bytes target type {other:?}"))
                })?;
            let m = num_bigint::BigUint::from_bytes_le(&modulus.to_le_bytes());
            let mut reduced = (num_bigint::BigUint::from_bytes_le(&bytes) % m).to_bytes_le();
            reduced.resize(32, 0);
            Ok(Value::Bytes(reduced))
        }
    }
}

/// Evaluate a `Expression::Binop`. Compact's binops cover seven ops:
/// `+`, `-`, `*` (arithmetic), and `<`, `<=`, `>`, `>=` (comparison).
/// Equality is `Expression::Eq` / `Expression::Neq`, not a binop.
///
/// Both operands must be u128-shaped (the IR's `IntLit` / Uint
/// descriptor surface). Arithmetic uses `checked_*` so an overflow
/// surfaces as a `VmOp` error — matching Compact's semantics where
/// `Uint<N>` overflow is a runtime failure (the JS path's
/// `_descriptor_N` checks bounds at `toValue`).
/// Compare two runtime values for equality. When the IR carries the
/// shared static type (`of_type`), encode both sides through that
/// descriptor first so a Field returned from `Map.lookup` (decoded as
/// 32-byte LE bytes) compares equal to a Field literal expressed as
/// `SafeCast(Int(n))`. Without typed normalization the structural
/// `RuntimeValue` `PartialEq` treats `Bytes(...)` and `Int(_)` as
/// distinct even when they encode the same Field element.
fn value_to_fr_fast(value: &Value) -> Option<moonproof_ledger::transient_crypto::curve::Fr> {
    use moonproof_ledger::transient_crypto::curve::Fr;
    if let Some(b) = value.as_bytes() {
        Fr::from_le_bytes(b)
    } else if let Some(n) = value.as_u128() {
        Some(Fr::from(n))
    } else if let Some(s) = value.as_str() {
        s.parse::<u128>().ok().map(Fr::from)
    } else {
        None
    }
}

fn values_equal_typed(
    of_type: Option<&TypeDescriptor>,
    left: &Value,
    right: &Value,
) -> Result<bool> {
    let Some(mut ty) = of_type else {
        return Ok(left == right);
    };
    while let TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } = ty {
        ty = of;
    }
    match ty {
        TypeDescriptor::Boolean => {
            if let (Value::Bool(a), Value::Bool(b)) = (left, right) {
                return Ok(a == b);
            }
        }
        TypeDescriptor::Uint { maxval, .. } => {
            if let Some(max) = maxval.as_u128() {
                if let (Ok(l), Ok(r)) = (
                    super::descriptor::json_as_u128(left),
                    super::descriptor::json_as_u128(right),
                ) {
                    if l <= max && r <= max {
                        return Ok(l == r);
                    }
                }
            }
        }
        TypeDescriptor::Counter => {
            if let (Ok(l), Ok(r)) = (
                super::descriptor::json_as_u128(left),
                super::descriptor::json_as_u128(right),
            ) {
                if l <= u128::from(u64::MAX) && r <= u128::from(u64::MAX) {
                    return Ok(l == r);
                }
            }
        }
        TypeDescriptor::Bytes { length } => {
            let expected = *length as usize;
            if let (Value::Bytes(a), Value::Bytes(b)) = (left, right) {
                if a.len() == expected && b.len() == expected {
                    return Ok(a == b);
                }
            }
        }
        TypeDescriptor::Field => {
            if let (Value::Int(a), Value::Int(b)) = (left, right) {
                if *a >= 0 && *b >= 0 {
                    return Ok(a == b);
                }
            }
            if let (Some(lf), Some(rf)) = (value_to_fr_fast(left), value_to_fr_fast(right)) {
                return Ok(lf == rf);
            }
        }
        TypeDescriptor::Enum { elements, .. } => {
            if let (Value::String(a), Value::String(b)) = (left, right) {
                if a == b {
                    if let Some(idx) = elements.iter().position(|v| v == a) {
                        if u8::try_from(idx).is_ok() {
                            return Ok(true);
                        }
                    }
                } else if let (Some(ia), Some(ib)) = (
                    elements.iter().position(|v| v == a),
                    elements.iter().position(|v| v == b),
                ) {
                    if u8::try_from(ia).is_ok() && u8::try_from(ib).is_ok() {
                        return Ok(ia == ib);
                    }
                }
            }
        }
        _ => {}
    }
    let l_av = super::descriptor::encode_literal(ty, left)?;
    let r_av = super::descriptor::encode_literal(ty, right)?;
    Ok(l_av == r_av)
}

/// Arithmetic in a field is modular, never a checked overflow —
/// `built-ins.ts` implements `+`, `-` and `*` as `addField` / `subField`
/// / `mulField` and their secp counterparts, each reducing by the
/// field's modulus. Only `Uint<N>` treats overflow as a failure.
fn eval_field_binop(field_type: FieldType, op: &str, left: &Value, right: &Value) -> Result<Value> {
    let l = super::curve::value_as_u256(left, "field binop lhs")?;
    let r = super::curve::value_as_u256(right, "field binop rhs")?;

    match super::curve::modulus_of(field_type) {
        // The native field reduces through `Fr` itself, so no modulus
        // is restated here.
        None => {
            use moonproof_ledger::transient_crypto::curve::Fr;
            let to_fr = |n: ethnum::U256, side: &str| -> Result<Fr> {
                Fr::from_le_bytes(&n.to_le_bytes()).ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!("Field binop {side} out of range: {n}"))
                })
            };
            let lf = to_fr(l, "lhs")?;
            let rf = to_fr(r, "rhs")?;
            let out = match op {
                "+" => lf + rf,
                "-" => lf - rf,
                "*" => lf * rf,
                other => {
                    return Err(IrDriverError::unimplemented(format!(
                        "Field binop '{other}' (expected +, - or *)"
                    )))
                }
            };
            Ok(Value::Bytes(out.as_le_bytes()))
        }
        Some(modulus) => {
            let out = super::curve::modular_binop(modulus, op, l, r)?;
            Ok(Value::Bytes(out.to_le_bytes().to_vec()))
        }
    }
}

/// JSON safe-integer range — a number up to `u64`, a decimal string above.
fn uint_value(n: u128) -> Value {
    match u64::try_from(n) {
        Ok(n) => Value::Int(i128::from(n)),
        Err(_) => Value::String(n.to_string()),
    }
}

fn eval_binop(
    op: &str,
    of_type: Option<&TypeDescriptor>,
    left: &Value,
    right: &Value,
) -> Result<Value> {
    // Since 0.33 the arithmetic ops carry their operand type. When it
    // names a field, the operation is modular in that field.
    if let Some(t) = of_type {
        if let Some(field) = FieldType::of_descriptor(t) {
            return eval_field_binop(field, op, left, right);
        }
    }
    let l = super::descriptor::json_as_u128(left).map_err(|e| {
        IrDriverError::TypeMismatch(format!("binop '{op}' lhs not u128: {left} ({e})"))
    })?;
    let r = super::descriptor::json_as_u128(right).map_err(|e| {
        IrDriverError::TypeMismatch(format!("binop '{op}' rhs not u128: {right} ({e})"))
    })?;
    let arith = |out: Option<u128>, sym: &str| -> Result<Value> {
        let v = out
            .ok_or_else(|| IrDriverError::VmOp(format!("binop '{sym}' overflow: {l} {sym} {r}")))?;
        Ok(uint_value(v))
    };
    match op {
        "+" => arith(l.checked_add(r), "+"),
        "-" => arith(l.checked_sub(r), "-"),
        "*" => arith(l.checked_mul(r), "*"),
        "<" => Ok(Value::Bool(l < r)),
        "<=" => Ok(Value::Bool(l <= r)),
        ">" => Ok(Value::Bool(l > r)),
        ">=" => Ok(Value::Bool(l >= r)),
        other => Err(IrDriverError::unimplemented(format!(
            "Binop op '{other}' (expected one of +, -, *, <, <=, >, >=)"
        ))),
    }
}

/// Build a JSON-shape default value for any `TypeDescriptor`.
/// Mirrors `encode_default` in the descriptor module — primitives
/// produce zero, structs/tuples produce nested defaults, enums pick
/// the first variant.
fn default_value_for_descriptor(descriptor: &TypeDescriptor) -> Result<Value> {
    match descriptor {
        TypeDescriptor::Boolean => Ok(Value::Bool(false)),
        TypeDescriptor::Uint { .. } | TypeDescriptor::Counter => Ok(Value::Int(0)),
        TypeDescriptor::Bytes { length } => Ok(Value::Bytes(vec![0u8; *length as usize])),
        TypeDescriptor::Field => Ok(Value::Bytes(vec![0u8; 32])),
        TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => {
            default_value_for_descriptor(of)
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = std::collections::BTreeMap::<String, Value>::new();
            for f in elements {
                obj.insert(f.name.clone(), default_value_for_descriptor(&f.field_type)?);
            }
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Tuple { types } => {
            let mut arr = Vec::with_capacity(types.len());
            for t in types {
                arr.push(default_value_for_descriptor(t)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Vector { elt_type, length } => {
            let mut arr = Vec::with_capacity(*length as usize);
            for _ in 0..*length {
                arr.push(default_value_for_descriptor(elt_type)?);
            }
            Ok(Value::Array(arr))
        }
        TypeDescriptor::Enum { elements, .. } => {
            // First variant is the default. (Compact convention —
            // matches what `_descriptor_N.alignment().toBytes(default)`
            // produces in the JS emit.)
            elements
                .first()
                .map(|s| Value::String(s.clone()))
                .ok_or_else(|| IrDriverError::InvalidIr("enum descriptor has no variants".into()))
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(Value::String(String::new())),
            "Uint8Array" => Ok(Value::Bytes(Vec::new())),
            other => Err(IrDriverError::unimplemented(format!(
                "default_value for Opaque<{other}>"
            ))),
        },
        // Curve fields and points: the decoded wire default, so the
        // value is whatever `encode_default` puts on the wire (zero, and
        // each curve's identity point).
        TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar
        | TypeDescriptor::JubjubPoint
        | TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => {
            let av = super::descriptor::encode_default(descriptor)?;
            super::descriptor::decode_aligned_value(descriptor, &av.value.0, &mut 0)
        }
        other => Err(IrDriverError::unimplemented(format!(
            "default_value for descriptor {other:?}"
        ))),
    }
}

/// Evaluate `Expression::New` — construct a struct/tuple/vector
/// from positional arguments. Compact's `new` operator carries a
/// descriptor + a list of arg expressions whose order matches the
/// type's field order.
fn eval_new(
    state: &mut InterpState<'_>,
    of_type: &TypeDescriptor,
    arguments: &[Expression],
) -> Result<Value> {
    let arg_values = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect::<Result<Vec<Value>>>()?;
    construct(of_type, arg_values)
}

/// The value `new T(args)` builds from already-evaluated arguments: a
/// struct is an object keyed by field name, a tuple or vector an array.
pub(crate) fn construct(of_type: &TypeDescriptor, arg_values: Vec<Value>) -> Result<Value> {
    match of_type {
        TypeDescriptor::Struct { elements, name } => {
            if arg_values.len() != elements.len() {
                return Err(IrDriverError::ArgCount {
                    context: format!("new {name}"),
                    expected: elements.len(),
                    got: arg_values.len(),
                });
            }
            let mut obj = std::collections::BTreeMap::<String, Value>::new();
            for (field, v) in elements.iter().zip(arg_values) {
                obj.insert(field.name.clone(), v);
            }
            Ok(Value::Object(obj))
        }
        TypeDescriptor::Tuple { types } => {
            if arg_values.len() != types.len() {
                return Err(IrDriverError::ArgCount {
                    context: "new tuple".into(),
                    expected: types.len(),
                    got: arg_values.len(),
                });
            }
            Ok(Value::Array(arg_values))
        }
        TypeDescriptor::Vector { length, .. } => {
            if arg_values.len() != *length as usize {
                return Err(IrDriverError::ArgCount {
                    context: "new vector".into(),
                    expected: *length as usize,
                    got: arg_values.len(),
                });
            }
            Ok(Value::Array(arg_values))
        }
        TypeDescriptor::Alias { of, .. } => construct(of, arg_values),
        other => Err(IrDriverError::unimplemented(format!(
            "Expression::New for descriptor {other:?}"
        ))),
    }
}

/// Pre-parsed function target for [`eval_fold`] / [`eval_map`].
///
/// Decoded **once** before the loop begins so multi-iteration folds (such
/// as depth-8 Merkle path roots) never re-deserialize the lambda AST or
/// clone a `CircuitBody` per iteration.
enum PreparedFunction<'ir> {
    Fref(&'ir CircuitBody),
    Lambda {
        arg_names: Vec<&'ir str>,
        body: Box<Statement>,
    },
}

fn prepare_function<'ir>(
    ir: &'ir MoonIr,
    index: Option<&IrIndex>,
    function: &'ir Value,
) -> Result<PreparedFunction<'ir>> {
    let obj = function
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("function not an object: {function}")))?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| IrDriverError::InvalidIr(format!("function missing 'kind': {function}")))?;
    match kind {
        "fref" => {
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| IrDriverError::InvalidIr("fref function missing 'name'".into()))?;
            let uniq = obj
                .get("uniq")
                .and_then(Value::as_i128)
                .and_then(|u| u64::try_from(u).ok());
            let by_uniq = uniq.and_then(|u| {
                index
                    .and_then(|idx| idx.circuit_by_uniq(ir, u))
                    .or_else(|| ir.circuits.iter().find(|c| c.internal_uniq == Some(u)))
                    .filter(|c| c.name == name)
            });
            let callee = by_uniq
                .or_else(|| index.and_then(|idx| idx.first_circuit(ir, name)))
                .or_else(|| ir.circuits.iter().find(|c| c.name == name))
                .ok_or_else(|| {
                    IrDriverError::unimplemented(format!("fref '{name}' not found in circuits[]"))
                })?;
            Ok(PreparedFunction::Fref(callee))
        }
        "lambda" => {
            let arg_defs = obj
                .get("arguments")
                .and_then(Value::as_array)
                .ok_or_else(|| IrDriverError::InvalidIr("lambda missing 'arguments'".into()))?;
            let mut arg_names = Vec::with_capacity(arg_defs.len());
            for def in arg_defs {
                let name = def
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| IrDriverError::InvalidIr("lambda arg missing 'name'".into()))?;
                arg_names.push(name);
            }
            let body_v = obj
                .get("body")
                .ok_or_else(|| IrDriverError::InvalidIr("lambda missing 'body'".into()))?;
            let body: Statement = decode_value_as::<Statement>(body_v)
                .map_err(|e| IrDriverError::InvalidIr(format!("lambda body deserialize: {e}")))?;
            Ok(PreparedFunction::Lambda {
                arg_names,
                body: Box::new(body),
            })
        }
        other => Err(IrDriverError::unimplemented(format!(
            "function kind '{other}'"
        ))),
    }
}

/// Evaluate `Expression::Fold`: reduce a parallel zip of input vectors
/// using the supplied function with the running accumulator.
///
/// Semantics (matches Compact's `for (const v of vec) { ... }` lowering):
/// 1. Evaluate `initial.value` → accumulator.
/// 2. Evaluate each `arguments[k].value` → input array of length `length`.
/// 3. For each `i` in `0..length`: invoke `function(acc, arr1[i], ..., argN[i])`,
///    take the result as the new accumulator.
/// 4. Return the final accumulator.
fn eval_fold(
    state: &mut InterpState<'_>,
    length: &moonproof_ir::ir::IntLit,
    function: &Value,
    initial: &Value,
    arguments: &[Value],
) -> Result<Value> {
    let len = length
        .as_u32()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("fold length not u32: {length}")))?
        as usize;
    let init_obj = initial
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("fold.initial not object: {initial}")))?;
    let init_value_expr = init_obj
        .get("value")
        .ok_or_else(|| IrDriverError::InvalidIr("fold.initial missing 'value'".into()))?;
    let init_expr: Expression = decode_value_as::<Expression>(init_value_expr)
        .map_err(|e| IrDriverError::InvalidIr(format!("fold.initial.value deserialize: {e}")))?;
    let mut acc = eval_expression(state, &init_expr)?;
    let arg_arrays = eval_map_arguments(state, arguments)?;
    if len == 0 {
        return Ok(acc);
    }
    let prepared = prepare_function(state.ir, state.index, function)?;
    match prepared {
        PreparedFunction::Fref(callee) => {
            let mut call_args: Vec<Value> = Vec::with_capacity(1 + arg_arrays.len());
            for i in 0..len {
                call_args.clear();
                call_args.push(acc);
                for arr in &arg_arrays {
                    let elt = arr.get(i).cloned().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "fold input array shorter than length {len} at index {i}"
                        ))
                    })?;
                    call_args.push(elt);
                }
                acc = eval_circuit_call(state, callee, &call_args)?;
            }
            Ok(acc)
        }
        PreparedFunction::Lambda { arg_names, body } => {
            let expected_arity = 1 + arg_arrays.len();
            if arg_names.len() != expected_arity {
                return Err(IrDriverError::ArgCount {
                    context: "lambda invocation".into(),
                    expected: arg_names.len(),
                    got: expected_arity,
                });
            }
            // The body runs in its enclosing scope, so it reads captured
            // variables; its parameters shadow, and are restored after.
            let shadowed = shadow_args(state, &arg_names);
            let mut run_res: Result<()> = Ok(());
            for i in 0..len {
                state.args.insert(
                    arg_names[0].to_owned(),
                    std::mem::replace(&mut acc, Value::Null),
                );
                for (name, arr) in arg_names[1..].iter().zip(&arg_arrays) {
                    let Some(elt) = arr.get(i) else {
                        run_res = Err(IrDriverError::TypeMismatch(format!(
                            "fold input array shorter than length {len} at index {i}"
                        )));
                        acc = Value::Null;
                        break;
                    };
                    state.args.insert((*name).to_owned(), elt.clone());
                }
                if run_res.is_err() {
                    break;
                }
                match run_statement(state, &body) {
                    Ok(v) => acc = v,
                    Err(e) => {
                        run_res = Err(e);
                        acc = Value::Null;
                        break;
                    }
                }
            }
            restore_args(state, shadowed);
            run_res.map(|()| acc)
        }
    }
}

/// The current values of `names` in `state.args`, which a lambda's
/// parameters shadow while it runs.
fn shadow_args(state: &InterpState<'_>, names: &[&str]) -> Vec<(String, Option<Value>)> {
    names
        .iter()
        .map(|n| ((*n).to_owned(), state.args.get(*n).cloned()))
        .collect()
}

fn restore_args(state: &mut InterpState<'_>, shadowed: Vec<(String, Option<Value>)>) {
    for (name, value) in shadowed {
        match value {
            Some(v) => state.args.insert(name, v),
            None => state.args.remove(&name),
        };
    }
}

/// Evaluate `Expression::Map`: zip-apply the function over input
/// vectors, collecting results into a fresh array.
fn eval_map(
    state: &mut InterpState<'_>,
    length: &moonproof_ir::ir::IntLit,
    function: &Value,
    arguments: &[Value],
) -> Result<Value> {
    let len = length
        .as_u32()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("map length not u32: {length}")))?
        as usize;
    let arg_arrays = eval_map_arguments(state, arguments)?;
    let mut out: Vec<Value> = Vec::with_capacity(len);
    if len == 0 {
        return Ok(Value::Array(out));
    }
    let prepared = prepare_function(state.ir, state.index, function)?;
    match prepared {
        PreparedFunction::Fref(callee) => {
            let mut call_args: Vec<Value> = Vec::with_capacity(arg_arrays.len());
            for i in 0..len {
                call_args.clear();
                for arr in &arg_arrays {
                    let elt = arr.get(i).cloned().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "map input array shorter than length {len} at index {i}"
                        ))
                    })?;
                    call_args.push(elt);
                }
                out.push(eval_circuit_call(state, callee, &call_args)?);
            }
            Ok(Value::Array(out))
        }
        PreparedFunction::Lambda { arg_names, body } => {
            let expected_arity = arg_arrays.len();
            if arg_names.len() != expected_arity {
                return Err(IrDriverError::ArgCount {
                    context: "lambda invocation".into(),
                    expected: arg_names.len(),
                    got: expected_arity,
                });
            }
            let shadowed = shadow_args(state, &arg_names);
            let mut run_res: Result<()> = Ok(());
            for i in 0..len {
                for (name, arr) in arg_names.iter().zip(&arg_arrays) {
                    let Some(elt) = arr.get(i) else {
                        run_res = Err(IrDriverError::TypeMismatch(format!(
                            "map input array shorter than length {len} at index {i}"
                        )));
                        break;
                    };
                    state.args.insert((*name).to_owned(), elt.clone());
                }
                if run_res.is_err() {
                    break;
                }
                match run_statement(state, &body) {
                    Ok(v) => out.push(v),
                    Err(e) => {
                        run_res = Err(e);
                        break;
                    }
                }
            }
            restore_args(state, shadowed);
            run_res.map(|()| Value::Array(out))
        }
    }
}

/// Deserialize a `RuntimeValue` (typically holding a nested IR-fragment
/// as `Object`/`Array`/`Bytes`) into any typed `serde::Deserialize`
/// target, straight off the in-memory tree.
///
/// Byte-string fidelity is preserved without a CBOR detour: the
/// [`from_runtime_value`](moonproof_ir::from_runtime_value)
/// deserializer drives `Bytes` through `visit_bytes`, so a
/// `RuntimeValue::Bytes` reaches the target as bytes (not the
/// `hex::encode` string the JSON bridge would force). This replaced a
/// `ciborium` serialize+parse round-trip that ran on every vm-op `ref`
/// decode, lambda-body decode, and fold/map argument.
pub(crate) fn decode_value_as<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T> {
    moonproof_ir::from_runtime_value(v)
        .map_err(|e| IrDriverError::InvalidIr(format!("RuntimeValue → typed decode: {e}")))
}

/// Helper for [`eval_fold`] / [`eval_map`]: evaluate each
/// `MapArgument`'s `value` Expression to an array. Each `MapArgument`
/// JSON has `{value: <expr>, type: <descriptor>, cast-to: <descriptor>}`;
/// today we evaluate only `value` (the cast-to descriptor is
/// type-system metadata that doesn't change runtime semantics in our
/// JSON-typed interpretation).
fn eval_map_arguments(state: &mut InterpState<'_>, arguments: &[Value]) -> Result<Vec<Vec<Value>>> {
    let mut arrs: Vec<Vec<Value>> = Vec::with_capacity(arguments.len());
    for arg in arguments {
        let obj = arg.as_object().ok_or_else(|| {
            IrDriverError::InvalidIr(format!("map/fold argument not object: {arg}"))
        })?;
        let value_v = obj
            .get("value")
            .ok_or_else(|| IrDriverError::InvalidIr("map/fold argument missing 'value'".into()))?;
        let value_expr: Expression = decode_value_as::<Expression>(value_v)
            .map_err(|e| IrDriverError::InvalidIr(format!("map/fold argument deserialize: {e}")))?;
        let v = eval_expression(state, &value_expr)?;
        let arr = match v {
            Value::Array(a) => a,
            Value::Bytes(b) => b
                .into_iter()
                .map(|byte| Value::Int(i128::from(byte)))
                .collect(),
            other => {
                return Err(IrDriverError::TypeMismatch(format!(
                    "map/fold argument value not array: {other}"
                )));
            }
        };
        arrs.push(arr);
    }
    Ok(arrs)
}

/// Evaluate a Call expression. Routes to:
///
/// 1. Contract `witnesses[]` entries — the host callback,
///    appending the observed value to the private transcript and
///    rotating private state.
/// 2. `natives[]` with `class=witness` — also routed through the
///    host callback (e.g. `ownPublicKey`); the IR places these in
///    `natives` rather than `witnesses` because they're host-side
///    builtins, not contract-defined witnesses, but the binding
///    mechanism is identical.
/// 3. `natives[]` with `class=circuit` — pure host functions
///    (`persistentHash`, `transientHash`, etc.). Implemented
///    directly in [`eval_native_circuit`].
/// 4. Entries in `circuits[]` — non-exported helpers like
///    `left()`, `assertOnlyOwner()`. Recursively walks the body
///    with a fresh local scope; effects on contract state and
///    private state propagate to the caller.
fn eval_call(
    state: &mut InterpState<'_>,
    function: &str,
    function_uniq: Option<u64>,
    arguments: &[Expression],
) -> Result<Value> {
    let arg_values: Result<Vec<Value>> = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect();
    let arg_values = arg_values?;

    // Contract witness — appears in `witnesses[]`. Witnesses trait
    // takes RuntimeValue end-to-end; no JSON intermediate. The
    // `Value::Array` wrapper is built only on the witness paths that
    // actually pass it to the host callback — circuit-helper and
    // native-circuit calls (the common case) skip the clone.
    let witness_entry = if let Some(idx) = state.index.filter(|idx| idx.matches_ir(state.ir)) {
        idx.witness_with_plan(state.ir, function)
    } else {
        state
            .ir
            .witnesses
            .iter()
            .find(|w| w.name == function)
            .map(|w| (w, None))
    };
    if let Some((witness_def, result_plan)) = witness_entry {
        let args_json = Value::Array(arg_values.clone());
        let result = state
            .witnesses
            .invoke(function, &args_json, &state.private_state)?;
        if state.trace_level.includes_details() {
            if let Some(trace) = state.trace.as_deref_mut() {
                trace.push(crate::trace::TraceEvent::WitnessCall {
                    contract: state.contract_label.clone(),
                    circuit: state.circuit_name.clone(),
                    witness: function.to_owned(),
                    args: args_json,
                    observed: result.observed.clone(),
                    depth: state.trace_depth,
                });
            }
        }
        let observed_av =
            encode_with_plan(result_plan, &witness_def.result_type, &result.observed)?;
        state.private_transcript_outputs.push(observed_av);
        state.private_state = result.next_private_state;
        bridge_zswap_kernel_witness(state, function, &witness_def.arguments, &arg_values)?;
        return Ok(result.observed);
    }

    if let Some(native_def) =
        select_native(state.ir, state.index, function, function_uniq, &arg_values)?
    {
        return eval_native_call(state, function, native_def, &arg_values);
    }
    if let Some(circuit) = select_circuit(
        state.ir,
        state.index,
        function,
        function_uniq,
        arg_values.len(),
    )? {
        return eval_circuit_call(state, circuit, &arg_values);
    }

    Err(IrDriverError::unimplemented(format!(
        "Call to unknown function '{function}' (not in witnesses, natives, or circuits)"
    )))
}

/// The `natives[]` entry a call names, if any.
///
/// Compactc emits one `natives[]` entry per generic instantiation
/// of the same source-level native (e.g. `persistentCommit<Bytes<13>>`
/// and `persistentCommit<RoundPreimage>` both register as
/// `name: "persistentCommit"`). Since the IR's `Expression::Call`
/// carries only the source name, we resolve the right
/// instantiation by structural argument match: try each candidate
/// and pick the first one whose declared `arg_type`s successfully
/// encode the runtime values via `encode_literal`. This matches
/// what the JS path does with separate monomorphized helpers
/// (e.g. `_persistentCommit_0` / `_persistentCommit_1`).
fn select_native<'ir>(
    ir: &'ir MoonIr,
    index: Option<&IrIndex>,
    function: &str,
    function_uniq: Option<u64>,
    arg_values: &[Value],
) -> Result<Option<&'ir moonproof_ir::ir::Native>> {
    if let Some(idx) = index.filter(|idx| idx.matches_ir(ir)) {
        if let Some(uniq) = function_uniq {
            if let Some(def) = idx.native_by_uniq(ir, uniq) {
                if def.name == function {
                    return Ok(Some(def));
                }
            }
        }
        let Some(indices) = idx.native_indices_by_name(ir, function) else {
            return Ok(None);
        };
        if indices.len() == 1 {
            return Ok(Some(&ir.natives[indices[0]]));
        }
        return indices
            .iter()
            .map(|&i| &ir.natives[i])
            .find(|cand| {
                cand.arguments.len() == arg_values.len()
                    && cand
                        .arguments
                        .iter()
                        .zip(arg_values.iter())
                        .all(|(arg_def, v)| encode_literal(&arg_def.arg_type, v).is_ok())
            })
            .map(Some)
            .ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "no native '{function}' matches {} runtime arg(s); \
                     {} candidates rejected on encode",
                    arg_values.len(),
                    indices.len()
                ))
            });
    }

    let native_candidates: Vec<&moonproof_ir::ir::Native> =
        ir.natives.iter().filter(|n| n.name == function).collect();
    if native_candidates.is_empty() {
        return Ok(None);
    }
    let by_uniq = function_uniq.and_then(|uniq| {
        native_candidates
            .iter()
            .copied()
            .find(|n| n.internal_uniq == Some(uniq))
    });
    let native_def = if let Some(def) = by_uniq {
        def
    } else if native_candidates.len() == 1 {
        native_candidates[0]
    } else {
        // Multiple monomorphized entries — pick the one whose
        // argument descriptors match the runtime values.
        native_candidates
            .iter()
            .copied()
            .find(|cand| {
                cand.arguments.len() == arg_values.len()
                    && cand
                        .arguments
                        .iter()
                        .zip(arg_values.iter())
                        .all(|(arg_def, v)| encode_literal(&arg_def.arg_type, v).is_ok())
            })
            .ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "no native '{function}' matches {} runtime arg(s); \
                     {} candidates rejected on encode",
                    arg_values.len(),
                    native_candidates.len()
                ))
            })?
    };
    Ok(Some(native_def))
}

#[inline]
fn encode_with_plan(
    plan: Option<&FabPlan>,
    descriptor: &TypeDescriptor,
    value: &Value,
) -> Result<AlignedValue> {
    if let Some(plan) = plan {
        plan.encode(value)
    } else {
        encode_literal(descriptor, value)
    }
}

/// Dispatch a call to a native by its canonical intrinsic name and class.
fn eval_native_call(
    state: &mut InterpState<'_>,
    function: &str,
    native_def: &moonproof_ir::ir::Native,
    arg_values: &[Value],
) -> Result<Value> {
    let resolved = native_def.resolve_intrinsic();
    let intrinsic = if resolved.is_empty() {
        moonproof_ir::canonical_intrinsic_name(function)
    } else {
        moonproof_ir::canonical_intrinsic_name(resolved)
    };
    let plans = state
        .index
        .and_then(|idx| idx.native_plans(state.ir, native_def));
    let result_plan = plans.and_then(|p| p.result.as_ref());

    // Check runtime-provided witness intrinsics first (regardless of whether
    // the frontend tagged them as `class: "witness"` or a semantic class such
    // as `"context"` / `"zswap"`).
    //
    // `ownPublicKey` reads the caller's coin public key from the call context,
    // as compact-runtime's does; the contract's witnesses have no say in it.
    if intrinsic == "ownPublicKey" {
        let mut key = std::collections::BTreeMap::new();
        key.insert(
            "bytes".to_owned(),
            Value::Bytes(state.next_zswap_local_state.coin_public_key.0.to_vec()),
        );
        let observed = Value::Object(key);
        let observed_av = encode_with_plan(result_plan, &native_def.result_type, &observed)?;
        state.private_transcript_outputs.push(observed_av);
        return Ok(observed);
    }
    // Kernel witnesses (`createZswapOutput` / `createZswapInput`) are
    // runtime-side primitives: they observe `[]` (empty tuple), the host
    // side-effect is recorded by `bridge_zswap_kernel_witness`, and the
    // user's Witnesses backend has nothing to contribute.
    if matches!(intrinsic, "createZswapOutput" | "createZswapInput") {
        let observed = Value::Array(Vec::new());
        let observed_av = encode_with_plan(result_plan, &native_def.result_type, &observed)?;
        state.private_transcript_outputs.push(observed_av);
        bridge_zswap_kernel_witness(state, intrinsic, &native_def.arguments, arg_values)?;
        return Ok(observed);
    }

    match native_def.class.as_str() {
        "witness" => {
            let args_json = Value::Array(arg_values.to_vec());
            let result = state
                .witnesses
                .invoke(function, &args_json, &state.private_state)?;
            let observed_av =
                encode_with_plan(result_plan, &native_def.result_type, &result.observed)?;
            state.private_transcript_outputs.push(observed_av);
            state.private_state = result.next_private_state;
            bridge_zswap_kernel_witness(state, function, &native_def.arguments, arg_values)?;
            Ok(result.observed)
        }
        "circuit" | "hash" | "commit" | "crypto" | "curve" | "pure" => eval_native_circuit(
            intrinsic,
            arg_values,
            &native_def.arguments,
            plans,
            &native_def.result_type,
        ),
        other => Err(IrDriverError::unimplemented(format!(
            "native class '{other}' for '{function}'"
        ))),
    }
}

/// The non-exported circuit helper a call names, if any.
///
/// Compactc emits one `circuits[]` entry per generic instantiation
/// of the same source-level circuit (e.g. `none<Opaque<string>>`,
/// `none<ShieldedCoinInfo>`, `none<ZswapCoinPublicKey>` all share
/// `name: "none"`). `MoonIr` carries `internal-uniq` on each
/// definition and `function-uniq` on each call site to disambiguate.
/// When `function_uniq` is present, prefer the candidate whose
/// `internal_uniq` matches; otherwise take the first match by name.
fn select_circuit<'ir>(
    ir: &'ir MoonIr,
    index: Option<&IrIndex>,
    function: &str,
    function_uniq: Option<u64>,
    arity: usize,
) -> Result<Option<&'ir CircuitBody>> {
    if let Some(idx) = index.filter(|idx| idx.matches_ir(ir)) {
        if let Some(uniq) = function_uniq {
            if let Some(c) = idx.circuit_by_uniq(ir, uniq) {
                if c.name == function {
                    return Ok(Some(c));
                }
            }
            let Some(indices) = idx.circuit_indices_by_name(ir, function) else {
                return Ok(None);
            };
            return Err(IrDriverError::TypeMismatch(format!(
                "no circuit '{function}' with uniq {uniq} \
                 (got {} candidates with uniqs {:?})",
                indices.len(),
                indices
                    .iter()
                    .map(|&i| ir.circuits[i].internal_uniq)
                    .collect::<Vec<_>>()
            )));
        }
        let Some(indices) = idx.circuit_indices_by_name(ir, function) else {
            return Ok(None);
        };
        if indices.len() == 1 {
            return Ok(Some(&ir.circuits[indices[0]]));
        }
        let mut by_arity = indices
            .iter()
            .map(|&i| &ir.circuits[i])
            .filter(|c| c.arguments.len() == arity);
        let chosen = if let (Some(only), None) = (by_arity.next(), by_arity.next()) {
            only
        } else {
            &ir.circuits[indices[0]]
        };
        return Ok(Some(chosen));
    }

    let circuit_candidates: Vec<&CircuitBody> =
        ir.circuits.iter().filter(|c| c.name == function).collect();
    if circuit_candidates.is_empty() {
        return Ok(None);
    }
    let circuit = if let Some(uniq) = function_uniq {
        circuit_candidates
            .iter()
            .copied()
            .find(|c| c.internal_uniq == Some(uniq))
            .ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "no circuit '{function}' with uniq {uniq} \
                     (got {} candidates with uniqs {:?})",
                    circuit_candidates.len(),
                    circuit_candidates
                        .iter()
                        .map(|c| c.internal_uniq)
                        .collect::<Vec<_>>()
                ))
            })?
    } else {
        // No call-site uniq (e.g. a lifted IR whose producer
        // doesn't thread `function-uniq`). For an overloaded
        // name, prefer the unique candidate whose arity matches
        // this call; fall back to the first by name when arity
        // doesn't pin exactly one (single candidate, or
        // same-arity overloads).
        let mut by_arity = circuit_candidates
            .iter()
            .copied()
            .filter(|c| c.arguments.len() == arity);
        if let (Some(only), None) = (by_arity.next(), by_arity.next()) {
            only
        } else {
            circuit_candidates[0]
        }
    };
    Ok(Some(circuit))
}

/// Recursively run another circuit's body. The callee shares the
/// caller's contract state, address, and witnesses (so its ADT-ops
/// affect the caller's state and its witness calls rotate the
/// caller's private state) but gets a fresh `locals` map and a
/// fresh `args` map seeded from this call's arguments.
fn eval_circuit_call(
    caller: &mut InterpState<'_>,
    circuit: &CircuitBody,
    arg_values: &[Value],
) -> Result<Value> {
    if arg_values.len() != circuit.arguments.len() {
        return Err(IrDriverError::ArgCount {
            context: format!("circuit call '{}'", circuit.name),
            expected: circuit.arguments.len(),
            got: arg_values.len(),
        });
    }
    let mut callee_args = VarMap::with_capacity_and_hasher(circuit.arguments.len(), FxBuildHasher);
    for (def, v) in circuit.arguments.iter().zip(arg_values.iter()) {
        callee_args.insert(def.name.clone(), v.clone());
    }
    // Swap only `args` and `locals` in place: every other field
    // (`contract_state`, `private_state`, transcripts, `effects`,
    // `witnesses`, `coin_commitments`, `call_tree`) is shared
    // mutably with the helper call and needs zero cloning.
    if let Some(cov) = caller.coverage.as_deref_mut() {
        cov.record_circuit(circuit);
    }
    let saved_args = std::mem::replace(&mut caller.args, callee_args);
    let saved_locals = std::mem::take(&mut caller.locals);
    let result = run_statement(caller, &circuit.body);
    caller.args = saved_args;
    caller.locals = saved_locals;
    result
}

/// A call to a circuit of another contract, made as compact-runtime's
/// `crossContractCall` makes it: the callee runs against its own state
/// with no witnesses, then the caller takes the callee's result and a
/// fresh commitment randomness as private transcript outputs and claims
/// the call.
fn eval_contract_call(
    state: &mut InterpState<'_>,
    circuit: &str,
    address: &Expression,
    address_type: &TypeDescriptor,
    arguments: &[Expression],
) -> Result<Value> {
    let address_value = eval_expression(state, address)?;
    let arg_values = arguments
        .iter()
        .map(|e| eval_expression(state, e))
        .collect::<Result<Vec<_>>>()?;
    eval_contract_call_values(state, circuit, &address_value, address_type, arg_values)
}

pub(crate) fn eval_contract_call_values(
    state: &mut InterpState<'_>,
    circuit: &str,
    address_value: &Value,
    address_type: &TypeDescriptor,
    arg_values: Vec<Value>,
) -> Result<Value> {
    let callee_address = contract_address_of(address_value)?;
    let own_address = state.contract_address;
    let (interface, declared) = declared_contract_type(address_type)?;
    let describe = || {
        format!(
            "call from {} to '{circuit}' at {} through contract type '{interface}'",
            crate::state::contract_address_to_hex(&own_address),
            crate::state::contract_address_to_hex(&callee_address),
        )
    };
    check_contract_call(declared, circuit, callee_address, &describe)?;
    let Some(run) = state.call_tree.as_deref_mut() else {
        return Err(IrDriverError::CrossContract(format!(
            "{}: the circuit was run on its own; run it with \
             MoonVm::execute_call_tree so its callees can be resolved",
            describe()
        )));
    };
    if run.active.contains(&callee_address) {
        return Err(IrDriverError::CrossContract(format!(
            "{}: the callee is already executing on the call stack, and re-entrant \
             cross-contract calls are not supported",
            describe()
        )));
    }
    let Some(callee) = run.callees.get(&callee_address).cloned() else {
        run.required = Some(callee_address);
        return Err(IrDriverError::CrossContract(format!(
            "{}: the callee is not bound yet",
            describe()
        )));
    };
    let callee_index = run.callee_indices.get(&callee_address).cloned();
    crate::cross_contract::check_conformance(declared, &callee.ir, &describe)?;
    crate::cross_contract::check_implementation(&callee, circuit, &describe)?;
    let body = find_exported_callee_circuit(&callee.ir, callee_index.as_deref(), circuit)?;
    let trace_args = state
        .trace
        .as_ref()
        .map(|_| Value::Array(arg_values.clone()));
    let args = bind_callee_args(body, arg_values, &describe)?;

    let callee_label = state.trace.as_ref().map_or_else(String::new, |_| {
        format!(
            "{interface}@{}",
            crate::trace::short_address(&callee_address)
        )
    });
    let callee_depth = state.trace_depth + 1;
    let trace_level = state.trace_level;
    record_cross_contract_enter(
        state.trace.as_deref_mut(),
        &state.contract_label,
        &callee_label,
        circuit,
        trace_args,
        state.trace_depth,
    );
    let (result, finished) = execute_callee_frame(
        run,
        &callee,
        callee_index.as_deref(),
        body,
        callee_address,
        own_address,
        args,
        state.next_zswap_local_state.coin_public_key,
        std::mem::take(&mut state.emitted_events),
        state.tblock,
        callee_label,
        circuit,
        state.trace.as_deref_mut(),
        trace_level,
        callee_depth,
        &describe,
    )?;
    state.emitted_events = finished.emitted_events;
    state.private_transcript_outputs.push(finished.output);
    state
        .private_transcript_outputs
        .push(AlignedValue::from(finished.rand));
    run_ops(
        state,
        claim_contract_call_ops(callee_address, circuit, finished.comm)?,
    )
    .map_err(|e| IrDriverError::CrossContract(format!("{}: claiming the call: {e}", describe())))?;
    Ok(result)
}

fn find_exported_callee_circuit<'ir>(
    ir: &'ir MoonIr,
    index: Option<&IrIndex>,
    circuit: &str,
) -> Result<&'ir CircuitBody> {
    index
        .and_then(|idx| idx.exported_circuit(ir, circuit))
        .or_else(|| ir.circuits.iter().find(|c| c.exported && c.name == circuit))
        .ok_or_else(|| IrDriverError::UnknownCircuit(circuit.to_owned()))
}

#[allow(clippy::too_many_arguments)]
fn execute_callee_frame(
    run: &mut CallTreeRun,
    callee: &crate::cross_contract::CalleeContract,
    callee_index: Option<&IrIndex>,
    body: &CircuitBody,
    callee_address: ContractAddress,
    own_address: ContractAddress,
    args: VarMap,
    coin_public_key: crate::types::CoinPublicKey,
    emitted_events: Vec<EmittedEvent>,
    tblock: Timestamp,
    callee_label: String,
    circuit: &str,
    trace: Option<&mut crate::trace::ExecutionTrace>,
    trace_level: crate::trace::TraceLevel,
    callee_depth: usize,
    describe: &dyn Fn() -> String,
) -> Result<(Value, FinishedCall)> {
    // A second call to the same callee sees what the first left behind.
    let initial_contract_state = run
        .states
        .get(&callee_address)
        .cloned()
        .unwrap_or_else(|| callee.state.clone());
    let zswap = run
        .zswap
        .remove(&callee_address)
        .unwrap_or_else(|| CompactZswapLocalState::empty(coin_public_key));
    run.active.push(callee_address);
    let effects = empty_effects();
    let tracing_active = trace.is_some();
    let circuit_label = if tracing_active {
        circuit.to_owned()
    } else {
        String::new()
    };
    let transcript_cap =
        callee_index.map_or(0, |idx| idx.estimated_transcript_ops(&callee.ir, body));
    let mut callee_state = InterpState {
        ir: &callee.ir,
        index: callee_index,
        contract_state: initial_contract_state.clone(),
        contract_address: callee_address,
        private_state: Value::Null,
        locals: VarMap::default(),
        args,
        public_transcript: Vec::with_capacity(transcript_cap),
        private_transcript_outputs: Vec::new(),
        popeq_read_results: Vec::new(),
        witnesses: Arc::new(crate::cross_contract::CalleeWitnesses {
            callee: callee_address,
        }),
        coin_commitments: Vec::new(),
        next_zswap_local_state: zswap,
        emitted_events,
        tblock,
        caller: Some(own_address),
        call_tree: Some(run),
        effects,
        vm_session: None,
        contract_label: callee_label,
        circuit_name: circuit_label,
        trace,
        trace_level,
        trace_depth: callee_depth,
        coverage: None,
    };
    let run_result = run_statement(&mut callee_state, &body.body);
    // Always pop this callee from `run.active` before propagating any error so
    // the active call stack stays balanced even when `execute_callee_frame` fails.
    if let Some(active_run) = callee_state.call_tree.as_deref_mut() {
        active_run.active.pop();
    }
    let result = run_result?;
    callee_state.try_sync_from_query_context()?;
    if let Some(t) = callee_state.trace.as_deref_mut() {
        t.push(crate::trace::TraceEvent::CircuitExit {
            contract: std::mem::take(&mut callee_state.contract_label),
            circuit: std::mem::take(&mut callee_state.circuit_name),
            result: result.clone(),
            depth: callee_depth,
        });
    }
    let finished = finish_callee_run(
        callee_state,
        body,
        &result,
        own_address,
        initial_contract_state,
        describe,
    )?;
    Ok((result, finished))
}

fn record_cross_contract_enter(
    trace: Option<&mut crate::trace::ExecutionTrace>,
    caller: &str,
    target: &str,
    circuit: &str,
    args: Option<Value>,
    caller_depth: usize,
) {
    if let (Some(trace), Some(traced_args)) = (trace, args) {
        trace.push(crate::trace::TraceEvent::CrossContractCall {
            caller: caller.to_owned(),
            callee: target.to_owned(),
            circuit: circuit.to_owned(),
            args: traced_args.clone(),
            depth: caller_depth,
        });
        trace.push(crate::trace::TraceEvent::CircuitEnter {
            contract: target.to_owned(),
            circuit: circuit.to_owned(),
            args: traced_args,
            depth: caller_depth + 1,
        });
    }
}

/// The interface name and declared circuits of a contract type, seen
/// through any aliases.
fn declared_contract_type(
    address_type: &TypeDescriptor,
) -> Result<(&str, &[moonproof_ir::ir::ContractCircuitSig])> {
    let mut declared_type = address_type;
    while let TypeDescriptor::Alias { of, .. } = declared_type {
        declared_type = of;
    }
    let TypeDescriptor::Contract {
        name: interface,
        circuits: declared,
    } = declared_type
    else {
        return Err(IrDriverError::InvalidIr(format!(
            "contract-call through a value of type {address_type:?}"
        )));
    };
    Ok((interface, declared))
}

fn check_contract_call(
    declared: &[moonproof_ir::ir::ContractCircuitSig],
    circuit: &str,
    callee_address: ContractAddress,
    describe: &dyn Fn() -> String,
) -> Result<()> {
    if !declared.iter().any(|c| c.name == circuit) {
        return Err(IrDriverError::InvalidIr(format!(
            "{}: the contract type declares no such circuit",
            describe()
        )));
    }
    if callee_address == ContractAddress::default() {
        return Err(IrDriverError::CrossContract(format!(
            "{}: the callee is the default contract address",
            describe()
        )));
    }
    Ok(())
}

fn bind_callee_args(
    body: &CircuitBody,
    arg_values: Vec<Value>,
    describe: &dyn Fn() -> String,
) -> Result<VarMap> {
    let got = arg_values.len();
    let mut args = VarMap::with_capacity_and_hasher(body.arguments.len(), FxBuildHasher);
    for (a, v) in body.arguments.iter().zip(arg_values) {
        args.insert(a.name.clone(), v);
    }
    if args.len() != body.arguments.len() {
        return Err(IrDriverError::ArgCount {
            context: describe(),
            expected: body.arguments.len(),
            got,
        });
    }
    Ok(args)
}

/// What the caller takes from a finished callee run.
struct FinishedCall {
    output: AlignedValue,
    rand: moonproof_ledger::transient_crypto::curve::Fr,
    comm: moonproof_ledger::transient_crypto::curve::Fr,
    emitted_events: Vec<EmittedEvent>,
}

/// Record a finished callee run on its call tree: the callee's final
/// state and zswap outputs, and the call itself with its commitment.
fn finish_callee_run(
    mut callee_state: InterpState<'_>,
    body: &CircuitBody,
    result: &Value,
    caller_address: ContractAddress,
    initial_contract_state: ContractState<InMemoryDB>,
    describe: &dyn Fn() -> String,
) -> Result<FinishedCall> {
    callee_state.sync_from_query_context();
    let input = encode_input_with_index(
        callee_state.ir,
        callee_state.index,
        body,
        &callee_state.args,
    )?;
    let output = encode_output_with_index(callee_state.ir, callee_state.index, body, result)?;
    let InterpState {
        contract_state: next_contract_state,
        contract_address,
        public_transcript,
        popeq_read_results,
        private_transcript_outputs,
        next_zswap_local_state,
        emitted_events,
        call_tree,
        effects: callee_effects,
        ..
    } = callee_state;
    let run = call_tree.ok_or_else(|| {
        IrDriverError::CrossContract(format!("{}: the call tree was lost", describe()))
    })?;
    let rand: moonproof_ledger::transient_crypto::curve::Fr = rand::Rng::r#gen(&mut run.rng);
    run.states
        .insert(contract_address, next_contract_state.clone());
    run.zswap
        .insert(contract_address, next_zswap_local_state.clone());
    let comm = moonproof_ledger::onchain_runtime::communication_commitment(
        input.clone(),
        output.clone(),
        rand,
    );
    run.calls.push(crate::cross_contract::CalleeCall {
        contract_address,
        caller: caller_address,
        circuit_id: body.name.clone(),
        initial_contract_state,
        next_contract_state,
        input,
        output: output.clone(),
        public_transcript,
        popeq_read_results,
        private_transcript_outputs,
        zswap_local_state: next_zswap_local_state,
        communication_commitment_rand: rand,
        effects: callee_effects,
    });
    Ok(FinishedCall {
        output,
        rand,
        comm,
        emitted_events,
    })
}

/// The address a value of a contract type holds.
fn contract_address_of(value: &Value) -> Result<ContractAddress> {
    let bytes = value
        .as_object()
        .and_then(|obj| obj.get("bytes"))
        .and_then(Value::as_bytes)
        .ok_or_else(|| {
            IrDriverError::TypeMismatch(format!("contract value is not a ContractAddress: {value}"))
        })?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
        IrDriverError::TypeMismatch(format!(
            "contract address has {} bytes, not 32",
            bytes.len()
        ))
    })?;
    Ok(ContractAddress(HashOutput(bytes)))
}

/// `kernel.claimContractCall(address, entryPointHash, commitment)`, as
/// compactc emits it and compact-runtime's `kernelClaimContractCall`
/// spells it by hand: insert `(seq, address, ep_hash, comm)` into the
/// claimed-calls set, `seq` being the set's size.
fn claim_contract_call_ops(
    callee: ContractAddress,
    circuit: &str,
    comm: moonproof_ledger::transient_crypto::curve::Fr,
) -> Result<Vec<Op<ResultModeGather, InMemoryDB>>> {
    use moonproof_ledger::onchain_runtime::ops::Key;
    use moonproof_ledger::onchain_runtime::state::{EntryPointBuf, StateValue};
    use moonproof_ledger::storage::arena::Sp;
    use moonproof_ledger::storage::storage::Array as StorageArray;

    let bytes32 = TypeDescriptor::Bytes { length: 32 };
    let entry_point: EntryPointBuf = circuit.as_bytes().into();
    let address = encode_literal(&bytes32, &Value::Bytes(callee.0 .0.to_vec()))?;
    let ep_hash = encode_literal(&bytes32, &Value::Bytes(entry_point.ep_hash().0.to_vec()))?;
    let claim = AlignedValue::concat([&address, &ep_hash, &AlignedValue::from(comm)]);
    let claimed_contract_calls = super::vm_decode::checked_key(AlignedValue::from(3u8))?;
    Ok(vec![
        Op::Swap { n: 0 },
        Op::Idx {
            cached: true,
            push_path: true,
            path: StorageArray::from(vec![Key::Value(claimed_contract_calls)]),
        },
        Op::Dup { n: 0 },
        Op::Size,
        Op::Push {
            storage: false,
            value: super::vm_decode::checked_state_value(&StateValue::Cell(Sp::new(claim)))?,
        },
        Op::Concat {
            cached: true,
            n: 160,
        },
        Op::Push {
            storage: false,
            value: super::vm_decode::checked_state_value(&StateValue::Null)?,
        },
        Op::Ins { cached: true, n: 2 },
        Op::Swap { n: 0 },
    ])
}

/// Implement the host-side natives Compact contracts call directly.
/// These are pure functions (no side effects, no host capability
/// needed) that the IR would otherwise require a sidecar to compute.
///
/// **persistentHash**: matches the WASM-exposed
/// `persistentHash(alignment, value)` from
/// `onchain-runtime-wasm/src/primitives.rs`: encode the input via
/// its declared descriptor into an `AlignedValue`, then run
/// `ValueReprAlignedValue::binary_repr` through a
/// `PersistentHashWriter` (which is SHA-256 underneath).
#[inline]
fn encode_native_arg(
    plans: Option<&NativeFabPlans>,
    arg_defs: &[moonproof_ir::ir::Argument],
    arg_values: &[Value],
    idx: usize,
) -> Result<AlignedValue> {
    let plan = plans.and_then(|p| p.args.get(idx)).and_then(Option::as_ref);
    encode_with_plan(plan, &arg_defs[idx].arg_type, &arg_values[idx])
}

pub(crate) fn eval_native_circuit(
    function: &str,
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
    _result_type: &TypeDescriptor,
) -> Result<Value> {
    match function {
        "persistentHash" => native_persistent_hash(arg_values, arg_defs, plans),
        // `transientHash(value) -> Field` — Poseidon hash of the
        // value's `field_vec()` representation. Mirrors
        // `transient-crypto/src/hash.rs:76`.
        "transientHash" => native_transient_hash(arg_values, arg_defs, plans),
        // `transientCommit(value, opening) -> Field` — commits to a
        // value with a Field opening via Poseidon. Mirrors
        // `transient-crypto/src/hash.rs:84`: prepend `opening` to the
        // value's field-repr, then `transient_hash`.
        "transientCommit" => native_transient_commit(arg_values, arg_defs, plans),
        // `degradeToTransient(persistent) -> Field` — extracts the
        // 2nd field-element of a 32-byte `HashOutput`'s `field_vec`
        // representation. Mirrors `transient-crypto/src/hash.rs:71`.
        "degradeToTransient" => native_degrade_to_transient(arg_values, arg_defs, plans),
        // `upgradeFromTransient(transient) -> Bytes<32>` — converts a
        // Field to a 32-byte HashOutput by taking its LE byte repr.
        // Mirrors `transient-crypto/src/hash.rs:64`.
        "upgradeFromTransient" => native_upgrade_from_transient(arg_values, arg_defs),
        // `persistentCommit(value, opening) -> Bytes<32>` mirrors the
        // canonical Rust impl at
        // `midnight-ledger/base-crypto/src/hash.rs:98`: write the
        // opening hash, then the value's binary_repr, into a SHA-256
        // PersistentHashWriter. Used by Compact's `_tokenType_0`
        // helper to derive a per-contract token color.
        "persistentCommit" => native_persistent_commit(arg_values, arg_defs, plans),
        // `coinCommitment(coin: ShieldedCoinInfo, recipient: Either<...>) -> Bytes<32>`
        // — direct-call form of the `coin-commit` VM wrapper. Same
        // logic as the wrapper: build the typed CoinInfo + Recipient
        // and call `info.commitment(&recipient)`. Mirrors
        // `onchain-runtime-wasm/src/primitives.rs:135`'s
        // `runtimeCoinCommitment` and the closed `coin-commit` VM
        // wrapper at `vm_decode.rs::coin-commit`.
        "coinCommitment" => native_coin_commitment(arg_values, arg_defs, plans),
        // `tokenType(domain_sep: Bytes<32>, contractAddress: ContractAddress) -> Bytes<32>`
        // — derive the per-contract custom token type. Mirrors
        // `ContractAddress::custom_shielded_token_type(domain_sep)` —
        // a SHA-256 commit over `b"midnight:custom-token-type[v1]"
        // + domain_sep + contract_address.0`.
        "tokenType" => native_token_type(arg_values, arg_defs, plans),
        // ---------------------------- JubJub primitives ----------------------------
        //
        // `JubjubPoint` is `Opaque<'JubjubPoint'>` at source but is laid out as two
        // Field atoms at the AlignedValue layer (see upstream
        // `runtime/src/compact-types.ts::CompactTypeJubjubPoint`). The RuntimeValue
        // representation mirrors the TS struct: `Object { x: Bytes, y: Bytes }`,
        // each value a 32-byte little-endian Fr.
        "jubjubPointX" => native_jubjub_point_x(arg_values),
        "jubjubPointY" => native_jubjub_point_y(arg_values),
        "constructJubjubPoint" => native_construct_jubjub_point(arg_values),
        "ecAdd" => native_ec_add(arg_values),
        "ecMul" => native_ec_mul(arg_values),
        "ecMulGenerator" => native_ec_mul_generator(arg_values),
        "hashToCurve" => native_hash_to_curve(arg_values, arg_defs, plans),
        // compact-runtime's host function is `reduceModJubjubOrder`;
        // IR lifted from emitted JS names it by its Compact name.
        "jubjubScalarFromNative" | "reduceModJubjubOrder" => {
            native_reduce_mod_jubjub_order(arg_values)
        }
        "keccak256" | "sha512" => native_digest(function, arg_values, arg_defs, plans),
        // Jubjub is a twisted Edwards curve, so `-(x, y) = (-x, y)`.
        // compact-runtime negates the coordinate without checking the
        // point, and so does this.
        "ecNeg" => native_ec_neg(arg_values),
        "ed25519Verify" => native_ed25519_verify(arg_values, arg_defs, plans),
        "secp256r1EcdsaVerify" => native_ecdsa_verify(
            "secp256r1EcdsaVerify",
            moonproof_ledger::foreign_curve::ForeignCurve::Secp256r1,
            arg_values,
            arg_defs,
        ),
        "secp256k1EcdsaVerify" => native_ecdsa_verify(
            "secp256k1EcdsaVerify",
            moonproof_ledger::foreign_curve::ForeignCurve::Secp256k1,
            arg_values,
            arg_defs,
        ),
        other => {
            if let Some((field_type, op)) = foreign_field_native(other) {
                return eval_foreign_field_native(other, field_type, op, arg_values);
            }
            if let Some((curve, op)) = foreign_curve_native(other) {
                return eval_foreign_curve_native(other, curve, op, arg_values);
            }
            Err(IrDriverError::unimplemented(format!(
                "native circuit '{other}'"
            )))
        }
    }
}

fn native_persistent_hash(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use moonproof_ledger::base_crypto::hash::PersistentHashWriter;
    use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "persistentHash".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    // Replicate the WASM impl: feed `binary_repr` of the
    // (value, alignment) pair into a SHA-256 sink.
    let mut hasher = PersistentHashWriter::default();
    ValueReprAlignedValue(av).binary_repr(&mut hasher);
    let HashOutput(bytes) = hasher.finalize();
    Ok(Value::Bytes(bytes.to_vec()))
}

fn native_transient_hash(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    use moonproof_ledger::transient_crypto::repr::FieldRepr;
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "transientHash".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let repr = ValueReprAlignedValue(av).field_vec();
    let fr = moonproof_ledger::transient_crypto::hash::transient_hash(&repr);
    Ok(Value::Bytes(fr.as_le_bytes().clone()))
}

fn native_transient_commit(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    use moonproof_ledger::transient_crypto::repr::FieldRepr;
    if arg_values.len() != 2 || arg_defs.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "transientCommit".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    let value_av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let opening_av = encode_native_arg(plans, arg_defs, arg_values, 1)?;
    // The opening AlignedValue is a Field — decode back to Fr.
    let opening_atom = opening_av.value.0.first().ok_or_else(|| {
        IrDriverError::TypeMismatch("transientCommit opening AlignedValue empty".into())
    })?;
    let mut opening_buf = opening_atom.0.clone();
    opening_buf.resize(32, 0);
    let opening_fr = moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&opening_buf)
        .ok_or_else(|| {
            IrDriverError::TypeMismatch("transientCommit opening not a valid Fr".into())
        })?;
    let mut preimage = vec![opening_fr];
    ValueReprAlignedValue(value_av).field_repr(&mut preimage);
    let fr = moonproof_ledger::transient_crypto::hash::transient_hash(&preimage);
    Ok(Value::Bytes(fr.as_le_bytes().clone()))
}

fn native_degrade_to_transient(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "degradeToTransient".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    // Input is `Bytes<32>`. Decode to HashOutput.
    let av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let atom = av.value.0.first().ok_or_else(|| {
        IrDriverError::TypeMismatch("degradeToTransient input AlignedValue empty".into())
    })?;
    let mut buf = atom.0.clone();
    buf.resize(32, 0);
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&buf);
    let fr = moonproof_ledger::transient_crypto::hash::degrade_to_transient(HashOutput(arr));
    Ok(Value::Bytes(fr.as_le_bytes().clone()))
}

fn native_upgrade_from_transient(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
) -> Result<Value> {
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "upgradeFromTransient".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let bytes = arg_values[0].as_bytes().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "upgradeFromTransient input not bytes: {}",
            arg_values[0]
        ))
    })?;
    let fr =
        moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(bytes).ok_or_else(|| {
            IrDriverError::TypeMismatch("upgradeFromTransient: input not a valid Fr".into())
        })?;
    let HashOutput(out) = moonproof_ledger::transient_crypto::hash::upgrade_from_transient(fr);
    Ok(Value::Bytes(out.to_vec()))
}

fn native_persistent_commit(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use moonproof_ledger::base_crypto::hash::persistent_commit;
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    if arg_values.len() != 2 || arg_defs.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "persistentCommit".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    let value_av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let opening_av = encode_native_arg(plans, arg_defs, arg_values, 1)?;
    // Decode the opening AlignedValue back to a 32-byte
    // HashOutput. The IR's `rand` arg is `Bytes<32>`.
    let opening_bytes = opening_av
        .value
        .0
        .first()
        .ok_or_else(|| {
            IrDriverError::TypeMismatch("persistentCommit opening AlignedValue is empty".into())
        })?
        .0
        .clone();
    if opening_bytes.len() > 32 {
        return Err(IrDriverError::TypeMismatch(format!(
            "persistentCommit opening must be ≤32 bytes, got {}",
            opening_bytes.len()
        )));
    }
    let mut opening_arr = [0u8; 32];
    opening_arr[..opening_bytes.len()].copy_from_slice(&opening_bytes);
    let HashOutput(bytes) =
        persistent_commit(&ValueReprAlignedValue(value_av), HashOutput(opening_arr));
    Ok(Value::Bytes(bytes.to_vec()))
}

fn native_coin_commitment(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    if arg_values.len() != 2 || arg_defs.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "coinCommitment".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    let coin_av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let recipient_av = encode_native_arg(plans, arg_defs, arg_values, 1)?;
    let coin: moonproof_ledger::coin_structure::coin::Info =
        moonproof_ledger::coin_structure::coin::Info::try_from(&**AsRef::<
            moonproof_ledger::base_crypto::fab::Value,
        >::as_ref(&coin_av))
        .map_err(|e| {
            IrDriverError::TypeMismatch(format!("coinCommitment coin → CoinInfo: {e:?}"))
        })?;
    let recipient: moonproof_ledger::coin_structure::transfer::Recipient =
        moonproof_ledger::coin_structure::transfer::Recipient::try_from(&**AsRef::<
            moonproof_ledger::base_crypto::fab::Value,
        >::as_ref(
            &recipient_av
        ))
        .map_err(|e| {
            IrDriverError::TypeMismatch(format!("coinCommitment recipient → Recipient: {e:?}"))
        })?;
    let HashOutput(bytes) = coin.commitment(&recipient).0;
    Ok(Value::Bytes(bytes.to_vec()))
}

fn native_token_type(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    if arg_values.len() != 2 || arg_defs.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "tokenType".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    // domain_sep: Bytes<32>
    let domain_av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let domain_atom = domain_av.value.0.first().ok_or_else(|| {
        IrDriverError::TypeMismatch("tokenType domain_sep AlignedValue empty".into())
    })?;
    let mut domain_buf = domain_atom.0.clone();
    domain_buf.resize(32, 0);
    let mut domain_arr = [0u8; 32];
    domain_arr.copy_from_slice(&domain_buf);
    // contractAddress: Struct ContractAddress { bytes: Bytes<32> }
    let addr_av = encode_native_arg(plans, arg_defs, arg_values, 1)?;
    let addr_atom = addr_av.value.0.first().ok_or_else(|| {
        IrDriverError::TypeMismatch("tokenType contractAddress AlignedValue empty".into())
    })?;
    let mut addr_buf = addr_atom.0.clone();
    addr_buf.resize(32, 0);
    let mut addr_arr = [0u8; 32];
    addr_arr.copy_from_slice(&addr_buf);
    let addr = moonproof_ledger::coin_structure::contract::ContractAddress(HashOutput(addr_arr));
    let moonproof_ledger::coin_structure::coin::ShieldedTokenType(HashOutput(bytes)) =
        addr.custom_shielded_token_type(HashOutput(domain_arr));
    Ok(Value::Bytes(bytes.to_vec()))
}

fn native_jubjub_point_x(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "jubjubPointX".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let p = decode_jubjub_point(&arg_values[0])?;
    let x = p
        .x()
        .unwrap_or_else(|| moonproof_ledger::transient_crypto::curve::Fr::from(0u64));
    Ok(encode_fr_value(&x))
}

fn native_jubjub_point_y(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "jubjubPointY".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let p = decode_jubjub_point(&arg_values[0])?;
    let y = p
        .y()
        .unwrap_or_else(|| moonproof_ledger::transient_crypto::curve::Fr::from(0u64));
    Ok(encode_fr_value(&y))
}

fn native_construct_jubjub_point(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "constructJubjubPoint".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    // compact-runtime builds the coordinate pair as given; a point off the
    // curve fails only where an operation decodes it.
    let x = decode_fr_value("constructJubjubPoint.x", &arg_values[0])?;
    let y = decode_fr_value("constructJubjubPoint.y", &arg_values[1])?;
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("x".to_owned(), encode_fr_value(&x));
    obj.insert("y".to_owned(), encode_fr_value(&y));
    Ok(Value::Object(obj))
}

fn native_ec_add(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "ecAdd".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    let p = decode_jubjub_point(&arg_values[0])?;
    let q = decode_jubjub_point(&arg_values[1])?;
    Ok(encode_jubjub_point(&(p + q)))
}

fn native_ec_mul(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 2 {
        return Err(IrDriverError::ArgCount {
            context: "ecMul".into(),
            expected: 2,
            got: arg_values.len(),
        });
    }
    let p = decode_jubjub_point(&arg_values[0])?;
    let s = decode_fr_value("ecMul.scalar", &arg_values[1])?;
    // `Mul<Fr>` is implemented on EmbeddedGroupAffine — reduces `s`
    // modulo the embedded scalar field order internally.
    Ok(encode_jubjub_point(&(p * s)))
}

fn native_ec_mul_generator(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "ecMulGenerator".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let s = decode_fr_value("ecMulGenerator.scalar", &arg_values[0])?;
    let g = moonproof_ledger::transient_crypto::curve::EmbeddedGroupAffine::generator();
    Ok(encode_jubjub_point(&(g * s)))
}

fn native_hash_to_curve(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "hashToCurve".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let p = moonproof_ledger::transient_crypto::hash::hash_to_curve(&ValueReprAlignedValue(av));
    Ok(encode_jubjub_point(&p))
}

fn native_reduce_mod_jubjub_order(arg_values: &[Value]) -> Result<Value> {
    // Reduce a base-field element (Fr) modulo the embedded scalar field
    // order. Mirrors upstream `runtime/src/built-ins.ts::reduceModJubjubOrder`
    // — `EmbeddedFr::from_le_bytes_wide` performs the modular reduction;
    // we then widen the result back to Fr so downstream arithmetic in the
    // base field continues to work.
    if arg_values.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "jubjubScalarFromNative".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let fr = decode_fr_value("jubjubScalarFromNative.x", &arg_values[0])?;
    let efr = moonproof_ledger::transient_crypto::curve::EmbeddedFr::from_le_bytes_wide(
        &fr.as_le_bytes(),
    )
    .ok_or_else(|| {
        IrDriverError::TypeMismatch(
            "jubjubScalarFromNative: input did not reduce to embedded scalar".into(),
        )
    })?;
    let reduced = moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&efr.as_le_bytes())
        .ok_or_else(|| {
            IrDriverError::TypeMismatch(
                "jubjubScalarFromNative: reduced scalar does not fit in Fr".into(),
            )
        })?;
    Ok(encode_fr_value(&reduced))
}

fn native_digest(
    function: &str,
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    if arg_values.len() != 1 || arg_defs.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: function.into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let bytes = super::curve::binary_repr(&av)?;
    Ok(Value::Bytes(if function == "keccak256" {
        use sha3::Digest;
        sha3::Keccak256::digest(&bytes).to_vec()
    } else {
        use sha2::Digest;
        sha2::Sha512::digest(&bytes).to_vec()
    }))
}

fn native_ec_neg(arg_values: &[Value]) -> Result<Value> {
    if arg_values.len() != 1 {
        return Err(IrDriverError::ArgCount {
            context: "ecNeg".into(),
            expected: 1,
            got: arg_values.len(),
        });
    }
    let obj = arg_values[0].as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "expected object {{ x, y }} for JubjubPoint, got {}",
            arg_values[0]
        ))
    })?;
    let coordinate = |name: &str| {
        obj.get(name).ok_or_else(|| {
            IrDriverError::TypeMismatch(format!("JubjubPoint missing field '{name}'"))
        })
    };
    let x = decode_fr_value("ecNeg.x", coordinate("x")?)?;
    let y = decode_fr_value("ecNeg.y", coordinate("y")?)?;
    let mut out = std::collections::BTreeMap::new();
    out.insert("x".to_owned(), encode_fr_value(&-x));
    out.insert("y".to_owned(), encode_fr_value(&y));
    Ok(Value::Object(out))
}

/// `<curve><Base|Scalar><Neg|Inv>`, compact-runtime's per-field
/// negation and inversion.
fn foreign_field_native(host: &str) -> Option<(FieldType, &'static str)> {
    let fields = [
        ("secp256k1Base", FieldType::Secp256k1Base),
        ("secp256k1Scalar", FieldType::Secp256k1Scalar),
        ("secp256r1Base", FieldType::Secp256r1Base),
        ("secp256r1Scalar", FieldType::Secp256r1Scalar),
        ("curve25519Base", FieldType::Curve25519Base),
        ("curve25519Scalar", FieldType::Curve25519Scalar),
    ];
    fields
        .iter()
        .find_map(|(prefix, field_type)| match host.strip_prefix(prefix)? {
            "Neg" => Some((*field_type, "Neg")),
            "Inv" => Some((*field_type, "Inv")),
            _ => None,
        })
}

fn eval_foreign_field_native(
    host: &str,
    field_type: FieldType,
    op: &str,
    arg_values: &[Value],
) -> Result<Value> {
    let [x] = arg_values else {
        return Err(IrDriverError::ArgCount {
            context: host.into(),
            expected: 1,
            got: arg_values.len(),
        });
    };
    let x = super::curve::value_as_u256(x, host)?;
    let out = if op == "Neg" {
        super::curve::field_neg(field_type, x)?
    } else {
        super::curve::field_inv(field_type, x)?
    };
    Ok(Value::Bytes(out.to_le_bytes().to_vec()))
}

/// `<curve>{PointX,PointY,Add,Mul,MulGenerator}`, compact-runtime's
/// per-curve point natives.
fn foreign_curve_native(
    host: &str,
) -> Option<(moonproof_ledger::foreign_curve::ForeignCurve, &str)> {
    use moonproof_ledger::foreign_curve::ForeignCurve;
    let curves = [
        ("secp256k1", ForeignCurve::Secp256k1),
        ("secp256r1", ForeignCurve::Secp256r1),
        ("curve25519", ForeignCurve::Curve25519),
    ];
    curves.iter().find_map(|(prefix, curve)| {
        let op = host.strip_prefix(prefix)?;
        matches!(op, "PointX" | "PointY" | "Add" | "Mul" | "MulGenerator").then_some((*curve, op))
    })
}

fn eval_foreign_curve_native(
    host: &str,
    curve: moonproof_ledger::foreign_curve::ForeignCurve,
    op: &str,
    arg_values: &[Value],
) -> Result<Value> {
    use super::curve::{affine_to_value, point_to_affine, value_as_u256};
    use moonproof_ledger::foreign_curve as fc;

    let expected = match op {
        "Add" | "Mul" => 2,
        _ => 1,
    };
    if arg_values.len() != expected {
        return Err(IrDriverError::ArgCount {
            context: host.into(),
            expected,
            got: arg_values.len(),
        });
    }
    let curve_err = |e: fc::ForeignCurveError| IrDriverError::VmOp(format!("{host}: {e}"));
    let scalar = |v: &Value| value_as_u256(v, host).map(ethnum::U256::to_le_bytes);
    let point = match op {
        "PointX" | "PointY" => {
            let p = point_to_affine(curve, &arg_values[0], host)?;
            let Some((x, y)) = p else {
                return Err(IrDriverError::VmOp(format!(
                    "cannot extract the {} of the {curve:?} identity point",
                    if op == "PointX" {
                        "x-coordinate"
                    } else {
                        "y-coordinate"
                    }
                )));
            };
            return Ok(Value::Bytes(if op == "PointX" { x } else { y }.to_vec()));
        }
        "Add" => fc::add(
            curve,
            &point_to_affine(curve, &arg_values[0], host)?,
            &point_to_affine(curve, &arg_values[1], host)?,
        )
        .map_err(curve_err)?,
        "Mul" => fc::mul(
            curve,
            &point_to_affine(curve, &arg_values[0], host)?,
            &scalar(&arg_values[1])?,
        )
        .map_err(curve_err)?,
        _ => fc::mul_generator(curve, &scalar(&arg_values[0])?).map_err(curve_err)?,
    };
    Ok(affine_to_value(curve, &point))
}

fn unwrap_alias_descriptor(mut td: &TypeDescriptor) -> &TypeDescriptor {
    while let TypeDescriptor::Alias { of, .. } = td {
        td = of;
    }
    td
}

fn exact_bytes32(value: &Value, what: &str) -> Result<[u8; 32]> {
    let bytes = value.as_bytes().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!("{what} expects Bytes<32>, got {value}"))
    })?;
    bytes.try_into().map_err(|_| {
        IrDriverError::TypeMismatch(format!(
            "{what} expects exactly 32 bytes, got {}",
            bytes.len()
        ))
    })
}

/// Standard Ed25519 verification `ed25519Verify(msg, sig, pk) -> Boolean`:
/// verifies `[s]B == R + [SHA512(R || A || msg) mod L]A` and rejects
/// non-canonical scalars (`s >= L`) or invalid compressed point encodings.
fn native_ed25519_verify(
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
    plans: Option<&NativeFabPlans>,
) -> Result<Value> {
    use ethnum::U256;
    use moonproof_ledger::foreign_curve::{self as fc, AffinePoint, ForeignCurve};
    use sha2::Digest;

    if arg_values.len() != 3 || arg_defs.len() != 3 {
        return Err(IrDriverError::ArgCount {
            context: "ed25519Verify".into(),
            expected: 3,
            got: arg_values.len(),
        });
    }

    let msg_av = encode_native_arg(plans, arg_defs, arg_values, 0)?;
    let msg_bytes = super::curve::binary_repr(&msg_av)?;

    let (r_pt, s_u256): (AffinePoint, U256) = if let Some(b) = arg_values[1].as_bytes() {
        if b.len() != 64 {
            return Err(IrDriverError::TypeMismatch(format!(
                "ed25519Verify.sig expects Bytes<64>, got {} bytes",
                b.len()
            )));
        }
        let Ok(r_pt) = fc::from_bytes(ForeignCurve::Curve25519, &b[..32]) else {
            return Ok(Value::Bool(false));
        };
        let s_bytes: [u8; 32] = b[32..64]
            .try_into()
            .map_err(|_| IrDriverError::TypeMismatch("ed25519Verify.sig.s slice len".into()))?;
        (r_pt, U256::from_le_bytes(s_bytes))
    } else if let Some(obj) = arg_values[1].as_object() {
        let r_val = obj.get("r").ok_or_else(|| {
            IrDriverError::TypeMismatch("ed25519Verify.sig missing field 'r'".into())
        })?;
        let s_val = obj.get("s").ok_or_else(|| {
            IrDriverError::TypeMismatch("ed25519Verify.sig missing field 's'".into())
        })?;
        if r_val.as_object().is_some() {
            let r_pt = super::curve::point_to_affine(
                ForeignCurve::Curve25519,
                r_val,
                "ed25519Verify.sig.r",
            )?;
            let s_u256 = super::curve::value_as_u256(s_val, "ed25519Verify.sig.s")?;
            (r_pt, s_u256)
        } else {
            let r_bytes = exact_bytes32(r_val, "ed25519Verify.sig.r")?;
            let s_bytes = exact_bytes32(s_val, "ed25519Verify.sig.s")?;
            let Ok(r_pt) = fc::from_bytes(ForeignCurve::Curve25519, &r_bytes) else {
                return Ok(Value::Bool(false));
            };
            (r_pt, U256::from_le_bytes(s_bytes))
        }
    } else {
        return Err(IrDriverError::TypeMismatch(format!(
            "ed25519Verify.sig expects Bytes<64> or struct {{ r, s }}, got {}",
            arg_values[1]
        )));
    };

    if s_u256 >= super::curve::CURVE25519_SCALAR_MODULUS {
        return Ok(Value::Bool(false));
    }

    let a_pt: AffinePoint = if arg_values[2].as_object().is_some() {
        super::curve::point_to_affine(ForeignCurve::Curve25519, &arg_values[2], "ed25519Verify.pk")?
    } else {
        let pk_bytes = exact_bytes32(&arg_values[2], "ed25519Verify.pk")?;
        let Ok(a_pt) = fc::from_bytes(ForeignCurve::Curve25519, &pk_bytes) else {
            return Ok(Value::Bool(false));
        };
        a_pt
    };

    let curve_err = |e: fc::ForeignCurveError| IrDriverError::VmOp(format!("ed25519Verify: {e}"));
    let r_enc = fc::to_bytes(ForeignCurve::Curve25519, &r_pt).map_err(curve_err)?;
    let a_enc = fc::to_bytes(ForeignCurve::Curve25519, &a_pt).map_err(curve_err)?;

    let mut hasher = sha2::Sha512::new();
    hasher.update(&r_enc);
    hasher.update(&a_enc);
    hasher.update(&msg_bytes);
    let digest: [u8; 64] = hasher.finalize().into();

    let l =
        num_bigint::BigUint::from_bytes_le(&super::curve::CURVE25519_SCALAR_MODULUS.to_le_bytes());
    let mut k_le = (num_bigint::BigUint::from_bytes_le(&digest) % &l).to_bytes_le();
    k_le.resize(32, 0);
    let k_bytes: [u8; 32] = k_le.try_into().map_err(|_| {
        IrDriverError::VmOp("ed25519Verify: reduced challenge exceeded 32 bytes".into())
    })?;

    let lhs =
        fc::mul_generator(ForeignCurve::Curve25519, &s_u256.to_le_bytes()).map_err(curve_err)?;
    let ka = fc::mul(ForeignCurve::Curve25519, &a_pt, &k_bytes).map_err(curve_err)?;
    let rhs = fc::add(ForeignCurve::Curve25519, &r_pt, &ka).map_err(curve_err)?;

    Ok(Value::Bool(lhs == rhs))
}

fn decode_ecdsa_sig(
    host: &str,
    sig_val: &Value,
    sig_ty: &TypeDescriptor,
    scalar_desc: &TypeDescriptor,
) -> Result<(ethnum::U256, ethnum::U256)> {
    use ethnum::U256;

    if let Some(bytes) = sig_val.as_bytes() {
        if bytes.len() != 64 {
            return Err(IrDriverError::TypeMismatch(format!(
                "{host}.sig expects Bytes<64>, got {} bytes",
                bytes.len()
            )));
        }
        let r_be: [u8; 32] = bytes[..32]
            .try_into()
            .map_err(|_| IrDriverError::TypeMismatch(format!("{host}.sig.r slice len")))?;
        let s_be: [u8; 32] = bytes[32..64]
            .try_into()
            .map_err(|_| IrDriverError::TypeMismatch(format!("{host}.sig.s slice len")))?;
        return Ok((U256::from_be_bytes(r_be), U256::from_be_bytes(s_be)));
    }

    let obj = sig_val.as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "{host}.sig expects Bytes<64> or struct {{ r, s }}, got {sig_val}"
        ))
    })?;
    let r_val = obj
        .get("r")
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("{host}.sig missing field 'r'")))?;
    let s_val = obj
        .get("s")
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("{host}.sig missing field 's'")))?;
    let is_scalar_struct = matches!(
        unwrap_alias_descriptor(sig_ty),
        TypeDescriptor::Struct { elements, .. }
            if elements.len() == 2
                && unwrap_alias_descriptor(&elements[0].field_type) == scalar_desc
                && unwrap_alias_descriptor(&elements[1].field_type) == scalar_desc
    );
    if is_scalar_struct {
        Ok((
            super::curve::value_as_u256(r_val, &format!("{host}.sig.r"))?,
            super::curve::value_as_u256(s_val, &format!("{host}.sig.s"))?,
        ))
    } else {
        let r_be = exact_bytes32(r_val, &format!("{host}.sig.r"))?;
        let s_be = exact_bytes32(s_val, &format!("{host}.sig.s"))?;
        Ok((U256::from_be_bytes(r_be), U256::from_be_bytes(s_be)))
    }
}

/// ECDSA verification over secp256r1 (P-256) or secp256k1:
/// `verify(msg_hash: Bytes<32>, sig, pk) -> Boolean`.
/// Matches ZKIR lowering semantics: big-endian 32-byte `msg_hash` reduced
/// mod `n`, canonical non-zero `0 < r, s < n`, identity rejection on `pk`
/// and `u1*G + u2*pk`, and `(u1*G + u2*pk).x mod n == r`.
fn native_ecdsa_verify(
    host: &str,
    curve: moonproof_ledger::foreign_curve::ForeignCurve,
    arg_values: &[Value],
    arg_defs: &[moonproof_ir::ir::Argument],
) -> Result<Value> {
    use ethnum::U256;
    use moonproof_ledger::foreign_curve::{self as fc, AffinePoint, ForeignCurve};

    if arg_values.len() != 3 || arg_defs.len() != 3 {
        return Err(IrDriverError::ArgCount {
            context: host.into(),
            expected: 3,
            got: arg_values.len(),
        });
    }

    let (scalar_field, scalar_desc, modulus) = match curve {
        ForeignCurve::Secp256r1 => (
            FieldType::Secp256r1Scalar,
            TypeDescriptor::Secp256r1Scalar,
            super::curve::SECP256R1_SCALAR_MODULUS,
        ),
        ForeignCurve::Secp256k1 => (
            FieldType::Secp256k1Scalar,
            TypeDescriptor::Secp256k1Scalar,
            super::curve::SECP256K1_SCALAR_MODULUS,
        ),
        ForeignCurve::Curve25519 => {
            return Err(IrDriverError::TypeMismatch(format!(
                "{host}: ECDSA is only defined on Weierstrass curves"
            )));
        }
    };

    let h_be = exact_bytes32(&arg_values[0], &format!("{host}.msg_hash"))?;
    let msg_scalar = U256::from_be_bytes(h_be) % modulus;

    let (sig_r, sig_s) =
        decode_ecdsa_sig(host, &arg_values[1], &arg_defs[1].arg_type, &scalar_desc)?;
    if sig_r == U256::ZERO || sig_s == U256::ZERO || sig_r >= modulus || sig_s >= modulus {
        return Ok(Value::Bool(false));
    }

    let pk_pt: AffinePoint = if arg_values[2].as_object().is_some() {
        super::curve::point_to_affine(curve, &arg_values[2], &format!("{host}.pk"))?
    } else if let Some(bytes) = arg_values[2].as_bytes() {
        let Ok(pt) = fc::from_bytes(curve, bytes) else {
            return Ok(Value::Bool(false));
        };
        pt
    } else {
        return Err(IrDriverError::TypeMismatch(format!(
            "{host}.pk expects curve point or compressed bytes, got {}",
            arg_values[2]
        )));
    };

    if pk_pt.is_none() {
        return Ok(Value::Bool(false));
    }

    let curve_err = |e: fc::ForeignCurveError| IrDriverError::VmOp(format!("{host}: {e}"));
    let s_inv = super::curve::field_inv(scalar_field, sig_s)?;
    let u1 = super::curve::modular_binop(modulus, "*", msg_scalar, s_inv)?;
    let u2 = super::curve::modular_binop(modulus, "*", sig_r, s_inv)?;

    let p1 = fc::mul_generator(curve, &u1.to_le_bytes()).map_err(curve_err)?;
    let p2 = fc::mul(curve, &pk_pt, &u2.to_le_bytes()).map_err(curve_err)?;
    let pt = fc::add(curve, &p1, &p2).map_err(curve_err)?;

    let Some((x_le, _y_le)) = pt else {
        return Ok(Value::Bool(false));
    };
    let x_mod_n = U256::from_le_bytes(x_le) % modulus;
    Ok(Value::Bool(x_mod_n == sig_r))
}

/// Decode a `RuntimeValue::Bytes` (or numeric form) into a base-field `Fr`.
/// Accepts 32-byte LE, smaller buffers (zero-padded right), and integer forms
/// matching `encode_field`'s tolerated inputs.
fn decode_fr_value(
    context: &str,
    value: &Value,
) -> Result<moonproof_ledger::transient_crypto::curve::Fr> {
    if let Some(b) = value.as_bytes() {
        let mut buf = b.to_vec();
        if buf.len() < 32 {
            buf.resize(32, 0);
        }
        moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&buf).ok_or_else(|| {
            IrDriverError::TypeMismatch(format!("{context}: {} bytes does not fit in Fr", b.len()))
        })
    } else if let Some(n) = value.as_u128() {
        Ok(moonproof_ledger::transient_crypto::curve::Fr::from(n))
    } else if let Some(s) = value.as_str() {
        let n: u128 = s.parse().map_err(|e| {
            IrDriverError::TypeMismatch(format!(
                "{context}: decimal-string parse failed: '{s}' ({e})"
            ))
        })?;
        Ok(moonproof_ledger::transient_crypto::curve::Fr::from(n))
    } else {
        Err(IrDriverError::TypeMismatch(format!(
            "{context}: expected Field (bytes / int / decimal-string), got {value}"
        )))
    }
}

/// Encode a base-field `Fr` into a `RuntimeValue::Bytes` (32-byte LE).
fn encode_fr_value(fr: &moonproof_ledger::transient_crypto::curve::Fr) -> Value {
    Value::Bytes(fr.as_le_bytes())
}

/// Decode `Object { x: Bytes, y: Bytes }` into an `EmbeddedGroupAffine`.
/// Mirrors the layout produced by `CompactTypeJubjubPoint.fromValue` upstream.
fn decode_jubjub_point(
    value: &Value,
) -> Result<moonproof_ledger::transient_crypto::curve::EmbeddedGroupAffine> {
    let obj = value.as_object().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "expected object {{ x, y }} for JubjubPoint, got {value}"
        ))
    })?;
    let x = obj
        .get("x")
        .ok_or_else(|| IrDriverError::TypeMismatch("JubjubPoint missing field 'x'".into()))?;
    let y = obj
        .get("y")
        .ok_or_else(|| IrDriverError::TypeMismatch("JubjubPoint missing field 'y'".into()))?;
    let x_fr = decode_fr_value("JubjubPoint.x", x)?;
    let y_fr = decode_fr_value("JubjubPoint.y", y)?;
    // Identity is represented as `(0, 0)` in the alignment-level encoding (see
    // `transient-crypto/src/fab.rs::TryFrom<&ValueSlice> for EmbeddedGroupAffine`).
    let zero = moonproof_ledger::transient_crypto::curve::Fr::from(0u64);
    if x_fr == zero && y_fr == zero {
        return Ok(moonproof_ledger::transient_crypto::curve::EmbeddedGroupAffine::identity());
    }
    moonproof_ledger::transient_crypto::curve::EmbeddedGroupAffine::new(x_fr, y_fr).ok_or_else(
        || IrDriverError::TypeMismatch("JubjubPoint: (x, y) is not on the embedded curve".into()),
    )
}

/// Encode an `EmbeddedGroupAffine` back into `Object { x: Bytes, y: Bytes }`.
fn encode_jubjub_point(
    p: &moonproof_ledger::transient_crypto::curve::EmbeddedGroupAffine,
) -> Value {
    let zero = moonproof_ledger::transient_crypto::curve::Fr::from(0u64);
    let x = p.x().unwrap_or(zero);
    let y = p.y().unwrap_or(zero);
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("x".to_owned(), encode_fr_value(&x));
    obj.insert("y".to_owned(), encode_fr_value(&y));
    Value::Object(obj)
}

/// Bridge `createZswapOutput` / `createZswapInput` kernel witness
/// invocations into [`InterpState::next_zswap_local_state`]. Both
/// witnesses observe a unit value (`[]`) — their semantic effect is
/// recording the coin move on the host side, which the call-tx
/// pipeline reads out of the local state to materialize the
/// `Offer<ProofPreimage>` attached to the resulting `Transaction`.
///
/// `createZswapOutput(coin: ShieldedCoinInfo, recipient: Either<ZswapCoinPublicKey, ContractAddress>)`
/// — pushes a `CompactZswapOutput { coin_info, recipient }` onto
/// `state.next_zswap_local_state.outputs`.
///
/// `createZswapInput(coin: QualifiedShieldedCoinInfo)` — pushes a
/// `QualifiedInfo` onto `state.next_zswap_local_state.inputs`.
///
/// Other witnesses are no-ops here.
fn bridge_zswap_kernel_witness(
    state: &mut InterpState<'_>,
    function: &str,
    arg_defs: &[moonproof_ir::ir::Argument],
    arg_values: &[Value],
) -> Result<()> {
    bridge_zswap_kernel_witness_local(
        &mut state.next_zswap_local_state,
        function,
        arg_defs,
        arg_values,
    )
}

pub(crate) fn bridge_zswap_kernel_witness_local(
    zswap_local: &mut CompactZswapLocalState,
    function: &str,
    arg_defs: &[moonproof_ir::ir::Argument],
    arg_values: &[Value],
) -> Result<()> {
    use moonproof_ledger::base_crypto::fab::Value as FabValue;
    use moonproof_ledger::coin_structure::coin::{
        Info as CoinInfo, QualifiedInfo as QualifiedCoinInfo,
    };
    use moonproof_ledger::coin_structure::transfer::Recipient;
    match function {
        "createZswapOutput" => {
            if arg_values.len() != 2 || arg_defs.len() != 2 {
                return Err(IrDriverError::ArgCount {
                    context: "createZswapOutput".into(),
                    expected: 2,
                    got: arg_values.len(),
                });
            }
            let coin_av = encode_literal(&arg_defs[0].arg_type, &arg_values[0])?;
            let recipient_av = encode_literal(&arg_defs[1].arg_type, &arg_values[1])?;
            let coin: CoinInfo = CoinInfo::try_from(&**AsRef::<FabValue>::as_ref(&coin_av))
                .map_err(|e| {
                    IrDriverError::TypeMismatch(format!("createZswapOutput coin → CoinInfo: {e:?}"))
                })?;
            let recipient: Recipient =
                Recipient::try_from(&**AsRef::<FabValue>::as_ref(&recipient_av)).map_err(|e| {
                    IrDriverError::TypeMismatch(format!(
                        "createZswapOutput recipient → Recipient: {e:?}"
                    ))
                })?;
            zswap_local.outputs.push(CompactZswapOutput {
                coin_info: coin,
                recipient,
            });
            zswap_local.current_index = zswap_local.current_index.saturating_add(1);
        }
        "createZswapInput" => {
            if arg_values.is_empty() || arg_defs.is_empty() {
                return Err(IrDriverError::ArgCount {
                    context: "createZswapInput".into(),
                    expected: 1,
                    got: arg_values.len(),
                });
            }
            let qcoin_av = encode_literal(&arg_defs[0].arg_type, &arg_values[0])?;
            let qcoin: QualifiedCoinInfo = QualifiedCoinInfo::try_from(
                &**AsRef::<FabValue>::as_ref(&qcoin_av),
            )
            .map_err(|e| {
                IrDriverError::TypeMismatch(format!("createZswapInput coin → QualifiedInfo: {e:?}"))
            })?;
            zswap_local.inputs.push(qcoin);
        }
        _ => {}
    }
    Ok(())
}

/// Run an ADT-Op invocation: decode the IR's pre-expanded vm-ops into
/// typed Op<ResultModeGather>, execute against a `QueryContext` seeded
/// from the current contract state, fold the resulting state back in,
/// append the executed ops to the `public_transcript`.
///
/// Returns the JSON-decoded read result if the op produced one
/// (Cell.read, Map.lookup, Map.member, etc.). Pure-write ops (like
/// Cell.write) return `Value::Null`. The decoder picks between these
/// modes by inspecting the `result-type` descriptor — an empty Tuple
/// means no return value.
/// Decode and run a bare vm-op sequence against the contract state,
/// returning the events it gathered. Used by `emit`, whose ops are a
/// `queryLedgerState` sequence with no ADT context and no popeq reads.
fn run_ops_slice(
    state: &mut InterpState<'_>,
    ops: &[Op<ResultModeGather, InMemoryDB>],
    flags: QueryFlags,
    err_context: impl FnOnce() -> String,
) -> Result<Vec<GatherEvent<InMemoryDB>>> {
    let mut session = state
        .vm_session
        .take()
        .unwrap_or_else(|| VmSession::from_interp_state(state));
    if flags.reads_context {
        session.ensure_context(
            &state.contract_state,
            state.contract_address,
            state.tblock,
            &state.coin_commitments,
            state.caller,
        );
    }
    let result = session.run_ops(ops, flags, err_context);
    state.vm_session = Some(session);
    result
}

fn run_vm_ops(
    state: &mut InterpState<'_>,
    vm_ops: &[moonproof_ir::ir::VmInstr],
) -> Result<Vec<GatherEvent<InMemoryDB>>> {
    if let Some(compiled) = state
        .index
        .and_then(|idx| idx.compiled_query(state.ir, vm_ops))
    {
        let flags = compiled.flags;
        return match &compiled.body {
            CompiledQueryBody::Static(ops) => {
                let events = run_ops_slice(state, ops, flags, || "vm-op exec".to_owned())?;
                state.public_transcript.extend_from_slice(ops);
                Ok(events)
            }
            CompiledQueryBody::Dynamic(compiled_ops) => {
                let scope = EvalScope {
                    ir: state.ir,
                    locals: &state.locals,
                    args: &state.args,
                };
                let ops = CompiledLedgerQuery::materialize_dynamic(compiled_ops, &scope)?;
                run_ops_with_flags(state, ops, flags)
            }
        };
    }
    let scope = EvalScope {
        ir: state.ir,
        locals: &state.locals,
        args: &state.args,
    };
    let mut ops = Vec::with_capacity(vm_ops.len());
    for i in vm_ops {
        ops.push(decode_op(i, &scope)?);
    }
    run_ops(state, ops)
}

fn run_ops_with_flags(
    state: &mut InterpState<'_>,
    ops: Vec<Op<ResultModeGather, InMemoryDB>>,
    flags: QueryFlags,
) -> Result<Vec<GatherEvent<InMemoryDB>>> {
    let events = run_ops_slice(state, &ops, flags, || "vm-op exec".to_owned())?;
    state.public_transcript.extend(ops);
    Ok(events)
}

fn run_ops(
    state: &mut InterpState<'_>,
    ops: Vec<Op<ResultModeGather, InMemoryDB>>,
) -> Result<Vec<GatherEvent<InMemoryDB>>> {
    let flags = analyze_ops(&ops);
    run_ops_with_flags(state, ops, flags)
}

fn execute_adt_op(state: &mut InterpState<'_>, invocation: &AdtOpInvocation) -> Result<Value> {
    let (vm_op_count, events) = if let Some(compiled) = state
        .index
        .and_then(|idx| idx.compiled_query(state.ir, &invocation.vm_ops))
    {
        let flags = compiled.flags;
        match &compiled.body {
            CompiledQueryBody::Static(ops) => {
                let events = run_ops_slice(state, ops, flags, || {
                    format!("{}.{} VM exec", invocation.adt, invocation.operation)
                })?;
                state.public_transcript.extend_from_slice(ops);
                (ops.len(), events)
            }
            CompiledQueryBody::Dynamic(compiled_ops) => {
                let scope = EvalScope {
                    ir: state.ir,
                    locals: &state.locals,
                    args: &state.args,
                };
                let ops = CompiledLedgerQuery::materialize_dynamic(compiled_ops, &scope)?;
                let count = ops.len();
                let events = run_ops_slice(state, &ops, flags, || {
                    format!("{}.{} VM exec", invocation.adt, invocation.operation)
                })?;
                state.public_transcript.extend(ops);
                (count, events)
            }
        }
    } else {
        let scope = EvalScope {
            ir: state.ir,
            locals: &state.locals,
            args: &state.args,
        };
        let mut ops = Vec::with_capacity(invocation.vm_ops.len());
        for i in &invocation.vm_ops {
            ops.push(decode_op(i, &scope)?);
        }
        let flags = analyze_ops(&ops);
        let count = ops.len();
        let events = run_ops_slice(state, &ops, flags, || {
            format!("{}.{} VM exec", invocation.adt, invocation.operation)
        })?;
        state.public_transcript.extend(ops);
        (count, events)
    };

    // Each `popeq` op fires a `GatherEvent::Read(av)` carrying the
    // value that landed at the top of the stack. Push reads directly
    // into `popeq_read_results` without an intermediate Vec or clone.
    let reads_start = state.popeq_read_results.len();
    for event in events {
        if let GatherEvent::Read(av) = event {
            state.popeq_read_results.push(av);
        }
    }

    let return_is_unit = matches!(
        &invocation.result_type,
        TypeDescriptor::Tuple { types } if types.is_empty()
    );
    if return_is_unit {
        if state.trace_level.includes_details() {
            if let Some(trace) = state.trace.as_deref_mut() {
                trace.push(crate::trace::TraceEvent::LedgerOp {
                    contract: state.contract_label.clone(),
                    adt: invocation.adt.clone(),
                    operation: invocation.operation.clone(),
                    vm_op_count,
                    result: None,
                    depth: state.trace_depth,
                });
            }
        }
        return Ok(Value::Null);
    }
    if state.popeq_read_results.len() == reads_start {
        return Err(IrDriverError::VmOp(format!(
            "{}.{} declared a non-unit return-type {:?} but produced no popeq read",
            invocation.adt, invocation.operation, invocation.result_type
        )));
    }
    let av = ledger_op_result(&state.popeq_read_results[reads_start..]);
    let decoded = decode_aligned_value_full(&invocation.result_type, &av)?;
    if state.trace_level.includes_details() {
        if let Some(trace) = state.trace.as_deref_mut() {
            trace.push(crate::trace::TraceEvent::LedgerOp {
                contract: state.contract_label.clone(),
                adt: invocation.adt.clone(),
                operation: invocation.operation.clone(),
                vm_op_count,
                result: Some(decoded.clone()),
                depth: state.trace_depth,
            });
        }
    }
    Ok(decoded)
}

/// The value a ledger operation returns: its `popeq` reads concatenated
/// in the order they fired, as `queryLedgerState` in compact-runtime
/// builds it. An operation with a structured result (`caller`'s
/// `is_some` and `value`) pops each field separately.
pub(crate) fn ledger_op_result(reads: &[AlignedValue]) -> std::borrow::Cow<'_, AlignedValue> {
    match reads {
        [single] => std::borrow::Cow::Borrowed(single),
        many => std::borrow::Cow::Owned(AlignedValue::concat(many)),
    }
}

/// Encode the circuit's input arguments as a single concatenated
/// `AlignedValue` (matching the JS-emit
/// `partialProofData.input = _descriptor_N.toValue(arg)` shape).
pub fn encode_input<S: std::hash::BuildHasher>(
    circuit: &CircuitBody,
    args: &HashMap<String, Value, S>,
) -> Result<AlignedValue> {
    if circuit.arguments.is_empty() {
        return Ok(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }
    let avs: Result<Vec<AlignedValue>> = circuit
        .arguments
        .iter()
        .map(|arg| {
            let v = args.get(&arg.name).ok_or_else(|| IrDriverError::ArgCount {
                context: format!("circuit '{}' arg '{}'", circuit.name, arg.name),
                expected: circuit.arguments.len(),
                got: args.len(),
            })?;
            encode_literal(&arg.arg_type, v)
        })
        .collect();
    let avs = avs?;
    let refs: Vec<&AlignedValue> = avs.iter().collect();
    Ok(AlignedValue::concat(refs))
}

/// Encode circuit inputs using a pre-compiled [`CircuitInputPlan`](super::descriptor::CircuitInputPlan)
/// from `index` when available, falling back to [`encode_input`].
pub(crate) fn encode_input_with_index<S: std::hash::BuildHasher>(
    ir: &MoonIr,
    index: Option<&IrIndex>,
    circuit: &CircuitBody,
    args: &HashMap<String, Value, S>,
) -> Result<AlignedValue> {
    if let Some(plan) = index
        .and_then(|idx| idx.circuit_io_plan(ir, circuit))
        .and_then(|io| io.input.as_ref())
    {
        return plan.encode(&circuit.name, args);
    }
    encode_input(circuit, args)
}

/// Encode the circuit's result value as an `AlignedValue`.
pub fn encode_output(result_type: &TypeDescriptor, result: &Value) -> Result<AlignedValue> {
    if matches!(result_type, TypeDescriptor::Tuple { types } if types.is_empty()) {
        return Ok(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }
    encode_literal(result_type, result)
}

/// Encode a circuit result using a pre-compiled [`FabPlan`] from `index`
/// when available, falling back to [`encode_output`].
pub(crate) fn encode_output_with_index(
    ir: &MoonIr,
    index: Option<&IrIndex>,
    circuit: &CircuitBody,
    result: &Value,
) -> Result<AlignedValue> {
    if matches!(&circuit.result_type, TypeDescriptor::Tuple { types } if types.is_empty()) {
        return Ok(AlignedValue::concat(std::iter::empty::<&AlignedValue>()));
    }
    if let Some(plan) = index
        .and_then(|idx| idx.circuit_io_plan(ir, circuit))
        .and_then(|io| io.output.as_ref())
    {
        return plan.encode(result);
    }
    encode_literal(&circuit.result_type, result)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use moonproof_ir::ir::{
        Argument, BindingTarget, Constructor, Native, StateValue as IrStateValue, StructField,
    };
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;

    use super::*;
    use crate::{CircuitCallContext, CoinPublicKey, ConstructorContext, MoonVm, NoWitnesses};

    fn make_ctx(state: ContractState<InMemoryDB>, coin_pk: CoinPublicKey) -> CircuitCallContext {
        CircuitCallContext {
            contract_address: ContractAddress(HashOutput([0x44u8; 32])),
            contract_state: state,
            private_state: Value::Null,
            ledger_parameters: INITIAL_PARAMETERS,
            coin_public_key: coin_pk,
            tblock: Timestamp::from_secs(100),
        }
    }

    async fn init_empty(
        ir: MoonIr,
        coin_pk: CoinPublicKey,
    ) -> (MoonVm<NoWitnesses>, ContractState<InMemoryDB>) {
        let exec = MoonVm::new(Arc::new(ir), Arc::new(NoWitnesses));
        let signing_key = moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32]).unwrap();
        let init = exec
            .initialize(
                ConstructorContext {
                    initial_private_state: Value::Null,
                    initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
                    coin_public_key: coin_pk,
                    signing_key,
                    time: Some(Timestamp::from_secs(0)),
                },
                Value::Null,
            )
            .await
            .unwrap();
        (exec, init.initial_contract_state)
    }

    fn ir_calling_native(
        native: Native,
        call_args: Vec<Expression>,
        circuit_args: Vec<Argument>,
        result_type: TypeDescriptor,
    ) -> MoonIr {
        let fn_name = native.name.clone();
        let mut ir = MoonIr::new("test", "0.33", "0.14").with_constructor(Constructor {
            arguments: Vec::new(),
            initial_state: IrStateValue::Array { items: Vec::new() },
            init_ops: Vec::new(),
            register_operations: vec!["run".to_owned()],
            body: Statement::Noop,
        });
        ir.add_native(native);
        ir.add_circuit(CircuitBody {
            name: "run".to_owned(),
            internal_name: "run".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: true,
            proof: true,
            arguments: circuit_args,
            result_type,
            body: Statement::Expr {
                value: Expression::Call {
                    function: fn_name,
                    function_uniq: None,
                    arguments: call_args,
                    span: None,
                },
            },
        });
        ir
    }

    async fn run_native_ir(
        native: Native,
        call_args: Vec<Expression>,
        circuit_args: Vec<Argument>,
        result_type: TypeDescriptor,
        input: Value,
        coin_pk: CoinPublicKey,
    ) -> crate::ExecuteCircuitResult {
        let ir = ir_calling_native(native, call_args, circuit_args, result_type);
        let (exec, state) = init_empty(ir, coin_pk).await;
        exec.execute_circuit("run", make_ctx(state, coin_pk), input)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn intrinsic_dispatch_matches_compact_runtime_persistent_and_transient_hash() {
        let coin_pk = CoinPublicKey([0x7au8; 32]);
        let bytes32 = TypeDescriptor::Bytes { length: 32 };
        let byte_arg = vec![Argument {
            name: "x".to_owned(),
            arg_type: bytes32.clone(),
        }];
        let var_x = vec![Expression::Var {
            name: "x".to_owned(),
        }];

        let persistent_natives = [
            Native {
                name: "persistentHash".to_owned(),
                internal_uniq: None,
                host_symbol: "__compactRuntime.persistentHash".to_owned(),
                intrinsic: None,
                class: "circuit".to_owned(),
                arguments: byte_arg.clone(),
                result_type: bytes32.clone(),
            },
            Native::new_intrinsic(
                "persistentHash",
                "persistentHash",
                "circuit",
                byte_arg.clone(),
                bytes32.clone(),
            ),
            Native::new_intrinsic(
                "hash_bytes",
                "mp:hash/persistent",
                "circuit",
                byte_arg.clone(),
                bytes32.clone(),
            ),
        ];
        let mut persistent_out = Vec::new();
        for native in persistent_natives {
            let res = run_native_ir(
                native,
                var_x.clone(),
                byte_arg.clone(),
                bytes32.clone(),
                Value::Bytes(vec![0x5cu8; 32]),
                coin_pk,
            )
            .await;
            persistent_out.push((res.result, res.output));
        }
        assert_eq!(persistent_out[0], persistent_out[1]);
        assert_eq!(persistent_out[0], persistent_out[2]);

        let field_arg = vec![Argument {
            name: "x".to_owned(),
            arg_type: TypeDescriptor::Field,
        }];
        let transient_natives = [
            Native {
                name: "transientHash".to_owned(),
                internal_uniq: None,
                host_symbol: "__compactRuntime.transientHash".to_owned(),
                intrinsic: None,
                class: "circuit".to_owned(),
                arguments: field_arg.clone(),
                result_type: TypeDescriptor::Field,
            },
            Native::new_intrinsic(
                "poseidon",
                "mp:hash/transient",
                "circuit",
                field_arg.clone(),
                TypeDescriptor::Field,
            ),
        ];
        let mut transient_out = Vec::new();
        for native in transient_natives {
            let res = run_native_ir(
                native,
                var_x.clone(),
                field_arg.clone(),
                TypeDescriptor::Field,
                Value::Int(12345),
                coin_pk,
            )
            .await;
            transient_out.push((res.result, res.output));
        }
        assert_eq!(transient_out[0], transient_out[1]);
    }

    #[tokio::test]
    async fn intrinsic_dispatch_matches_compact_runtime_own_public_key() {
        let coin_pk = CoinPublicKey([0x7au8; 32]);
        let pk_struct = TypeDescriptor::Struct {
            name: "ZswapCoinPublicKey".to_owned(),
            elements: vec![StructField {
                name: "bytes".to_owned(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            }],
        };
        let natives = [
            Native {
                name: "ownPublicKey".to_owned(),
                internal_uniq: None,
                host_symbol: "__compactRuntime.ownPublicKey".to_owned(),
                intrinsic: None,
                class: "witness".to_owned(),
                arguments: Vec::new(),
                result_type: pk_struct.clone(),
            },
            Native::new_intrinsic(
                "ownPublicKey",
                "ownPublicKey",
                "witness",
                Vec::new(),
                pk_struct.clone(),
            ),
            Native::new_intrinsic(
                "caller_pk",
                "mp:context/own-public-key",
                "witness",
                Vec::new(),
                pk_struct.clone(),
            ),
        ];
        let mut outputs = Vec::new();
        for native in natives {
            let res = run_native_ir(
                native,
                Vec::new(),
                Vec::new(),
                pk_struct.clone(),
                Value::Null,
                coin_pk,
            )
            .await;
            outputs.push((res.result, res.private_transcript_outputs));
        }
        assert_eq!(outputs[0], outputs[1]);
        assert_eq!(outputs[0], outputs[2]);
    }

    fn vm_instr(pairs: Vec<(&str, Value)>) -> VmInstr {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.to_owned(), v);
        }
        VmInstr(map)
    }

    fn vm_obj(pairs: Vec<(&str, Value)>) -> Value {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.to_owned(), v);
        }
        Value::Object(map)
    }

    fn idx_op(slot: u64, push_path: bool) -> VmInstr {
        vm_instr(vec![
            ("op", Value::String("idx".to_owned())),
            ("cached", Value::Bool(false)),
            ("pushPath", Value::Bool(push_path)),
            (
                "path",
                Value::Array(vec![vm_obj(vec![
                    ("vm", Value::String("align".to_owned())),
                    ("value", Value::Int(i128::from(slot))),
                    ("bytes", Value::Int(1)),
                ])]),
            ),
        ])
    }

    fn push_cell_align(storage: bool, val: i128, bytes: i128) -> VmInstr {
        vm_instr(vec![
            ("op", Value::String("push".to_owned())),
            ("storage", Value::Bool(storage)),
            (
                "value",
                vm_obj(vec![
                    ("vm", Value::String("state-value".to_owned())),
                    ("kind", Value::String("cell".to_owned())),
                    (
                        "value",
                        vm_obj(vec![
                            ("vm", Value::String("align".to_owned())),
                            ("value", Value::Int(val)),
                            ("bytes", Value::Int(bytes)),
                        ]),
                    ),
                ]),
            ),
        ])
    }

    fn adt_expr(
        adt: &str,
        operation: &str,
        op_class: &str,
        field: &str,
        result_type: TypeDescriptor,
        vm_ops: Vec<VmInstr>,
    ) -> Expression {
        Expression::AdtOp(AdtOpInvocation {
            adt: adt.to_owned(),
            operation: operation.to_owned(),
            op_class: op_class.to_owned(),
            op_class_coin_index: None,
            op_class_recipient_index: None,
            field: Some(field.to_owned()),
            field_path: Vec::new(),
            arguments: Vec::new(),
            result_type,
            vm_ops,
            span: None,
        })
    }

    fn read_slot_expr(
        adt: &str,
        field: &str,
        slot: u64,
        result_type: TypeDescriptor,
    ) -> Expression {
        adt_expr(
            adt,
            "read",
            "read",
            field,
            result_type,
            vec![
                vm_instr(vec![
                    ("op", Value::String("dup".to_owned())),
                    ("n", Value::Int(0)),
                ]),
                idx_op(slot, false),
                vm_instr(vec![
                    ("op", Value::String("popeq".to_owned())),
                    ("cached", Value::Bool(false)),
                ]),
            ],
        )
    }

    fn ins_op(n: i128) -> VmInstr {
        vm_instr(vec![
            ("op", Value::String("ins".to_owned())),
            ("cached", Value::Bool(false)),
            ("n", Value::Int(n)),
        ])
    }

    fn var_expr_obj(name: &str) -> Value {
        vm_obj(vec![
            ("expr", Value::String("var".to_owned())),
            ("name", Value::String(name.to_owned())),
        ])
    }

    fn build_multi_op_writes(
        unit_ty: &TypeDescriptor,
    ) -> (Expression, Expression, Expression, Expression) {
        let init_counter = adt_expr(
            "Counter",
            "resetToDefault",
            "write",
            "count",
            unit_ty.clone(),
            vec![
                push_cell_align(false, 0, 1),
                push_cell_align(true, 10, 8),
                ins_op(1),
            ],
        );
        let inc_static = adt_expr(
            "Counter",
            "increment",
            "write",
            "count",
            unit_ty.clone(),
            vec![
                idx_op(0, true),
                vm_instr(vec![
                    ("op", Value::String("addi".to_owned())),
                    ("immediate", Value::Int(5)),
                ]),
                ins_op(1),
            ],
        );
        let write_cell_dynamic = adt_expr(
            "Cell",
            "write",
            "write",
            "tag",
            unit_ty.clone(),
            vec![
                push_cell_align(false, 1, 1),
                vm_instr(vec![
                    ("op", Value::String("push".to_owned())),
                    ("storage", Value::Bool(true)),
                    (
                        "value",
                        vm_obj(vec![
                            ("vm", Value::String("state-value".to_owned())),
                            ("kind", Value::String("cell".to_owned())),
                            (
                                "value",
                                vm_obj(vec![
                                    ("vm", Value::String("ref".to_owned())),
                                    (
                                        "type",
                                        vm_obj(vec![
                                            ("type-name", Value::String("Bytes".to_owned())),
                                            ("length", Value::Int(32)),
                                        ]),
                                    ),
                                    ("value", var_expr_obj("tag")),
                                ]),
                            ),
                        ]),
                    ),
                ]),
                ins_op(1),
            ],
        );
        let inc_dynamic = adt_expr(
            "Counter",
            "increment",
            "write",
            "count",
            unit_ty.clone(),
            vec![
                idx_op(0, true),
                vm_instr(vec![
                    ("op", Value::String("addi".to_owned())),
                    (
                        "immediate",
                        vm_obj(vec![
                            ("vm", Value::String("ref".to_owned())),
                            ("value", var_expr_obj("delta")),
                        ]),
                    ),
                ]),
                ins_op(1),
            ],
        );
        (init_counter, inc_static, write_cell_dynamic, inc_dynamic)
    }

    fn build_multi_op_ir() -> MoonIr {
        let u64_ty = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(u128::from(u64::MAX)),
            alignment_bytes: None,
        };
        let bytes32_ty = TypeDescriptor::Bytes { length: 32 };
        let unit_ty = TypeDescriptor::Tuple { types: Vec::new() };
        let (init_counter, inc_static, write_cell_dynamic, inc_dynamic) =
            build_multi_op_writes(&unit_ty);

        let tuple_var = |name: &str| TupleItem {
            kind: "single".to_owned(),
            length: None,
            value: Expression::Var {
                name: name.to_owned(),
            },
        };
        let mut ir = MoonIr::new("test", "0.33", "0.14").with_constructor(Constructor {
            arguments: Vec::new(),
            initial_state: IrStateValue::Array {
                items: vec![IrStateValue::Null, IrStateValue::Null],
            },
            init_ops: vec![init_counter],
            register_operations: vec!["multi".to_owned()],
            body: Statement::Noop,
        });
        ir.add_circuit(CircuitBody {
            name: "multi".to_owned(),
            internal_name: "multi".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: false,
            proof: true,
            arguments: vec![
                Argument {
                    name: "tag".to_owned(),
                    arg_type: bytes32_ty.clone(),
                },
                Argument {
                    name: "delta".to_owned(),
                    arg_type: u64_ty.clone(),
                },
            ],
            result_type: TypeDescriptor::Tuple {
                types: vec![u64_ty.clone(), u64_ty.clone(), bytes32_ty.clone()],
            },
            body: Statement::Seq {
                items: vec![
                    Statement::Expr { value: inc_static },
                    Statement::Expr {
                        value: write_cell_dynamic,
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "c1".to_owned(),
                            binding_type: u64_ty.clone(),
                        },
                        value: read_slot_expr("Counter", "count", 0, u64_ty.clone()),
                    },
                    Statement::Expr { value: inc_dynamic },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "t".to_owned(),
                            binding_type: bytes32_ty.clone(),
                        },
                        value: read_slot_expr("Cell", "tag", 1, bytes32_ty),
                    },
                    Statement::Const {
                        binding: BindingTarget {
                            name: "c2".to_owned(),
                            binding_type: u64_ty.clone(),
                        },
                        value: read_slot_expr("Counter", "count", 0, u64_ty),
                    },
                    Statement::Expr {
                        value: Expression::Tuple {
                            items: vec![tuple_var("c1"), tuple_var("c2"), tuple_var("t")],
                        },
                    },
                ],
            },
        });
        ir
    }

    #[tokio::test]
    async fn precompiled_queries_and_persistent_query_context_match_uncached_baseline() {
        let ir_arc = Arc::new(build_multi_op_ir());
        let idx = IrIndex::build(&ir_arc);
        // 1 init op + 6 circuit adt ops = 7 pre-compiled queries cached
        assert_eq!(idx.compiled_query_count(), 7);

        let coin_pk = CoinPublicKey([0x12u8; 32]);
        let exec = MoonVm::new(ir_arc.clone(), Arc::new(NoWitnesses));
        let signing_key = moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32]).unwrap();
        let init = exec
            .initialize(
                ConstructorContext {
                    initial_private_state: Value::Null,
                    initial_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
                    coin_public_key: coin_pk,
                    signing_key,
                    time: Some(Timestamp::from_secs(0)),
                },
                Value::Null,
            )
            .await
            .unwrap();

        let tag_bytes = vec![0x9au8; 32];
        let args = Value::Array(vec![Value::Bytes(tag_bytes.clone()), Value::Int(7)]);

        let fast = exec
            .execute_circuit(
                "multi",
                make_ctx(init.initial_contract_state.clone(), coin_pk),
                args,
            )
            .await
            .unwrap();
        assert_eq!(
            fast.result,
            Value::Array(vec![
                Value::Int(15),
                Value::Int(22),
                Value::Bytes(tag_bytes.clone()),
            ])
        );
        assert_eq!(fast.popeq_read_results.len(), 3);

        let mut baseline_args = VarMap::default();
        baseline_args.insert("tag".to_owned(), Value::Bytes(tag_bytes));
        baseline_args.insert("delta".to_owned(), Value::Int(7));
        let mut baseline_state = InterpState {
            ir: &ir_arc,
            index: None,
            contract_state: init.initial_contract_state,
            contract_address: ContractAddress(HashOutput([0x44u8; 32])),
            private_state: Value::Null,
            locals: VarMap::default(),
            args: baseline_args,
            public_transcript: Vec::new(),
            private_transcript_outputs: Vec::new(),
            popeq_read_results: Vec::new(),
            witnesses: Arc::new(NoWitnesses),
            coin_commitments: Vec::new(),
            next_zswap_local_state: CompactZswapLocalState::empty(coin_pk),
            emitted_events: Vec::new(),
            tblock: Timestamp::from_secs(100),
            caller: None,
            call_tree: None,
            effects: moonproof_ledger::onchain_runtime::context::Effects::default(),
            vm_session: None,
            contract_label: String::new(),
            circuit_name: String::new(),
            trace: None,
            trace_level: crate::trace::TraceLevel::Off,
            trace_depth: 0,
            coverage: None,
        };
        let baseline_result = run_statement(&mut baseline_state, &ir_arc.circuits[0].body).unwrap();
        baseline_state.sync_from_query_context();

        assert_eq!(fast.result, baseline_result);
        assert_eq!(fast.popeq_read_results, baseline_state.popeq_read_results);
        assert_eq!(fast.public_transcript, baseline_state.public_transcript);

        let mut fast_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&fast.next_contract_state, &mut fast_bytes)
            .unwrap();
        let mut base_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(
            &baseline_state.contract_state,
            &mut base_bytes,
        )
        .unwrap();
        assert_eq!(fast_bytes, base_bytes);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn fast_scalar_equality_matches_aligned_value_encoding_across_edge_cases() {
        let check = |ty: &TypeDescriptor, l: &Value, r: &Value| {
            let fast = values_equal_typed(Some(ty), l, r);
            let ref_eq =
                encode_literal(ty, l).and_then(|la| encode_literal(ty, r).map(|ra| la == ra));
            match (fast, ref_eq) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "equality mismatch for {ty:?}: {l:?} vs {r:?}"),
                (Err(_), Err(_)) => {}
                (f, s) => {
                    panic!("result mismatch for {ty:?} ({l:?} vs {r:?}): fast={f:?}, slow={s:?}")
                }
            }
        };

        // Bool
        for (l, r) in [
            (Value::Bool(true), Value::Bool(true)),
            (Value::Bool(true), Value::Bool(false)),
            (Value::Bool(false), Value::Bool(false)),
            (Value::Bool(false), Value::Int(0)),
        ] {
            check(&TypeDescriptor::Boolean, &l, &r);
        }

        // Uint (u8, u64, u128, string vs int, overflow, negative)
        let u8_ty = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(255),
            alignment_bytes: None,
        };
        let u128_ty = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(u128::MAX),
            alignment_bytes: None,
        };
        for (ty, l, r) in [
            (&u8_ty, Value::Int(0), Value::Int(0)),
            (&u8_ty, Value::Int(255), Value::String("255".to_owned())),
            (&u8_ty, Value::Int(10), Value::Int(11)),
            (&u8_ty, Value::Int(256), Value::Int(256)),
            (&u8_ty, Value::Int(-1), Value::Int(0)),
            (
                &u128_ty,
                Value::String(u128::MAX.to_string()),
                Value::String(u128::MAX.to_string()),
            ),
            (
                &u128_ty,
                Value::String(u128::MAX.to_string()),
                Value::Int(0),
            ),
            (
                &TypeDescriptor::Counter,
                Value::Int(42),
                Value::String("42".to_owned()),
            ),
            (
                &TypeDescriptor::Counter,
                Value::String((u128::from(u64::MAX) + 1).to_string()),
                Value::Int(0),
            ),
        ] {
            check(ty, &l, &r);
        }

        // Field (int vs 32-byte LE bytes vs decimal string, out-of-range)
        let mut le_258 = vec![0u8; 32];
        le_258[0] = 2;
        le_258[1] = 1;
        for (l, r) in [
            (Value::Int(0), Value::Bytes(vec![0u8; 32])),
            (Value::Int(258), Value::Bytes(le_258.clone())),
            (
                Value::String("258".to_owned()),
                Value::Bytes(le_258.clone()),
            ),
            (Value::Int(258), Value::Int(259)),
            (Value::Bytes(vec![0xff; 32]), Value::Bytes(vec![0xff; 32])),
            (Value::Int(-5), Value::Int(-5)),
        ] {
            check(&TypeDescriptor::Field, &l, &r);
        }

        // Bytes (equal, trailing zeros, distinct, hex string, wrong length)
        let b4 = TypeDescriptor::Bytes { length: 4 };
        for (l, r) in [
            (
                Value::Bytes(vec![0, 0, 0, 0]),
                Value::Bytes(vec![0, 0, 0, 0]),
            ),
            (
                Value::Bytes(vec![1, 2, 0, 0]),
                Value::Bytes(vec![1, 2, 0, 0]),
            ),
            (
                Value::Bytes(vec![1, 2, 0, 0]),
                Value::Bytes(vec![1, 2, 0, 1]),
            ),
            (
                Value::Bytes(vec![0xaa, 0xbb, 0xcc, 0xdd]),
                Value::String("aabbccdd".to_owned()),
            ),
            (Value::Bytes(vec![1, 2, 3]), Value::Bytes(vec![1, 2, 3])),
        ] {
            check(&b4, &l, &r);
        }

        // Enum (valid equal, valid distinct, invalid variant error parity)
        let enum_ty = TypeDescriptor::Enum {
            name: "Mode".to_owned(),
            elements: vec!["A".to_owned(), "B".to_owned()],
        };
        for (l, r) in [
            (Value::String("A".to_owned()), Value::String("A".to_owned())),
            (Value::String("A".to_owned()), Value::String("B".to_owned())),
            (
                Value::String("Invalid".to_owned()),
                Value::String("Invalid".to_owned()),
            ),
        ] {
            check(&enum_ty, &l, &r);
        }

        // Alias wrapping a primitive
        let aliased = TypeDescriptor::Alias {
            name: "MyField".to_owned(),
            of: Box::new(TypeDescriptor::Field),
        };
        check(&aliased, &Value::Int(258), &Value::Bytes(le_258));
    }

    #[tokio::test]
    async fn pure_native_classes_route_to_eval_native_circuit() {
        let coin_pk = CoinPublicKey([0x33u8; 32]);
        let bytes32 = TypeDescriptor::Bytes { length: 32 };
        let byte_arg = vec![Argument {
            name: "x".to_owned(),
            arg_type: bytes32.clone(),
        }];
        let var_x = vec![Expression::Var {
            name: "x".to_owned(),
        }];
        let input = Value::Bytes(vec![0x42u8; 32]);

        let baseline = run_native_ir(
            Native::new_intrinsic(
                "persistentHash",
                "persistentHash",
                "circuit",
                byte_arg.clone(),
                bytes32.clone(),
            ),
            var_x.clone(),
            byte_arg.clone(),
            bytes32.clone(),
            input.clone(),
            coin_pk,
        )
        .await;

        for class in ["hash", "commit", "crypto", "curve", "pure"] {
            let res = run_native_ir(
                Native::new_intrinsic(
                    "zk_hash",
                    "mp:hash/persistent",
                    class,
                    byte_arg.clone(),
                    bytes32.clone(),
                ),
                var_x.clone(),
                byte_arg.clone(),
                bytes32.clone(),
                input.clone(),
                coin_pk,
            )
            .await;
            assert_eq!(
                res.result, baseline.result,
                "class '{class}' must match baseline persistentHash"
            );
            assert_eq!(res.output, baseline.output);
        }
    }

    #[test]
    fn ir_index_guards_lookups_on_ir_pointer_identity() {
        let mut ir_a = MoonIr::new("0.1.0", "0.1.0", "0.1.0");
        ir_a.add_circuit(CircuitBody {
            name: "foo".to_owned(),
            internal_name: "foo".to_owned(),
            internal_uniq: Some(1),
            exported: true,
            pure: true,
            proof: false,
            arguments: Vec::new(),
            result_type: TypeDescriptor::Field,
            body: Statement::Expr {
                value: Expression::Literal {
                    value: Value::Int(1),
                },
            },
        });
        let ir_a = Arc::new(ir_a);
        let ir_b = Arc::new((*ir_a).clone());

        let idx = IrIndex::build(&ir_a);
        assert!(idx.matches_ir(&ir_a));
        assert!(!idx.matches_ir(&ir_b));
        assert!(idx.first_circuit(&ir_a, "foo").is_some());
        assert!(idx.first_circuit(&ir_b, "foo").is_none());
        assert!(idx.circuit_io_plan(&ir_a, &ir_a.circuits[0]).is_some());
        assert!(idx.circuit_io_plan(&ir_b, &ir_b.circuits[0]).is_none());
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn native_ed25519_verify_accepts_valid_and_rejects_tampered_or_non_canonical() {
        use ethnum::U256;
        use moonproof_ledger::foreign_curve::{self as fc, ForeignCurve};
        use sha2::Digest;

        // Keypair: sk = 1 -> pk = B (Curve25519 generator); nonce r = 2 -> R = 2*B.
        let b_pt = fc::mul_generator(ForeignCurve::Curve25519, &U256::ONE.to_le_bytes()).unwrap();
        let pk_bytes = fc::to_bytes(ForeignCurve::Curve25519, &b_pt).unwrap();
        let r_pt =
            fc::mul_generator(ForeignCurve::Curve25519, &U256::from(2u64).to_le_bytes()).unwrap();
        let r_bytes = fc::to_bytes(ForeignCurve::Curve25519, &r_pt).unwrap();

        let msg = [0x42u8; 32];
        let mut h = sha2::Sha512::new();
        h.update(&r_bytes);
        h.update(&pk_bytes);
        h.update(msg);
        let digest: [u8; 64] = h.finalize().into();

        let l = num_bigint::BigUint::from_bytes_le(
            &super::super::curve::CURVE25519_SCALAR_MODULUS.to_le_bytes(),
        );
        let mut k_le = (num_bigint::BigUint::from_bytes_le(&digest) % &l).to_bytes_le();
        k_le.resize(32, 0);
        let k_u256 = U256::from_le_bytes(k_le.try_into().unwrap());
        let s_u256 = (U256::from(2u64) + k_u256) % super::super::curve::CURVE25519_SCALAR_MODULUS;

        let mut sig_valid = [0u8; 64];
        sig_valid[..32].copy_from_slice(&r_bytes);
        sig_valid[32..].copy_from_slice(&s_u256.to_le_bytes());

        let coin_pk = CoinPublicKey([0x11u8; 32]);
        let b32 = TypeDescriptor::Bytes { length: 32 };
        let b64 = TypeDescriptor::Bytes { length: 64 };
        let args = vec![
            Argument {
                name: "msg".to_owned(),
                arg_type: b32.clone(),
            },
            Argument {
                name: "sig".to_owned(),
                arg_type: b64.clone(),
            },
            Argument {
                name: "pk".to_owned(),
                arg_type: b32.clone(),
            },
        ];
        let call_args = vec![
            Expression::Var {
                name: "msg".to_owned(),
            },
            Expression::Var {
                name: "sig".to_owned(),
            },
            Expression::Var {
                name: "pk".to_owned(),
            },
        ];
        let ir = ir_calling_native(
            Native::new_intrinsic(
                "ed25519Verify",
                "ed25519Verify",
                "circuit",
                args.clone(),
                TypeDescriptor::Boolean,
            ),
            call_args,
            args,
            TypeDescriptor::Boolean,
        );
        let (exec, state) = init_empty(ir, coin_pk).await;

        // 1. Valid signature -> true
        let ok = exec
            .execute_circuit(
                "run",
                make_ctx(state.clone(), coin_pk),
                Value::Array(vec![
                    Value::Bytes(msg.to_vec()),
                    Value::Bytes(sig_valid.to_vec()),
                    Value::Bytes(pk_bytes.clone()),
                ]),
            )
            .await
            .unwrap();
        assert_eq!(ok.result, Value::Bool(true));

        // 2. Tampered message -> false
        let mut bad_msg = msg;
        bad_msg[0] ^= 0x01;
        let bad_msg_res = exec
            .execute_circuit(
                "run",
                make_ctx(state.clone(), coin_pk),
                Value::Array(vec![
                    Value::Bytes(bad_msg.to_vec()),
                    Value::Bytes(sig_valid.to_vec()),
                    Value::Bytes(pk_bytes.clone()),
                ]),
            )
            .await
            .unwrap();
        assert_eq!(bad_msg_res.result, Value::Bool(false));

        // 3. Tampered scalar -> false
        let mut bad_sig = sig_valid;
        bad_sig[32] ^= 0x01;
        let bad_sig_res = exec
            .execute_circuit(
                "run",
                make_ctx(state.clone(), coin_pk),
                Value::Array(vec![
                    Value::Bytes(msg.to_vec()),
                    Value::Bytes(bad_sig.to_vec()),
                    Value::Bytes(pk_bytes.clone()),
                ]),
            )
            .await
            .unwrap();
        assert_eq!(bad_sig_res.result, Value::Bool(false));

        // 4. Non-canonical malleated scalar s + L -> false
        let s_malleated = s_u256 + super::super::curve::CURVE25519_SCALAR_MODULUS;
        let mut mal_sig = [0u8; 64];
        mal_sig[..32].copy_from_slice(&r_bytes);
        mal_sig[32..].copy_from_slice(&s_malleated.to_le_bytes());
        let mal_res = exec
            .execute_circuit(
                "run",
                make_ctx(state.clone(), coin_pk),
                Value::Array(vec![
                    Value::Bytes(msg.to_vec()),
                    Value::Bytes(mal_sig.to_vec()),
                    Value::Bytes(pk_bytes.clone()),
                ]),
            )
            .await
            .unwrap();
        assert_eq!(mal_res.result, Value::Bool(false));

        // 5. Struct { r: Bytes<32>, s: Bytes<32> } layout (Pact 5 shape) -> true
        let sig_struct_ty = TypeDescriptor::Struct {
            name: "Ed25519Signature".to_owned(),
            elements: vec![
                moonproof_ir::ir::StructField {
                    name: "r".to_owned(),
                    field_type: b32.clone(),
                },
                moonproof_ir::ir::StructField {
                    name: "s".to_owned(),
                    field_type: b32.clone(),
                },
            ],
        };
        let struct_args = vec![
            Argument {
                name: "msg".to_owned(),
                arg_type: b32.clone(),
            },
            Argument {
                name: "sig".to_owned(),
                arg_type: sig_struct_ty,
            },
            Argument {
                name: "pk".to_owned(),
                arg_type: b32,
            },
        ];
        let mut sig_obj = std::collections::BTreeMap::new();
        sig_obj.insert("r".to_owned(), Value::Bytes(r_bytes));
        sig_obj.insert("s".to_owned(), Value::Bytes(s_u256.to_le_bytes().to_vec()));
        let struct_res = run_native_ir(
            Native::new_intrinsic(
                "ed25519Verify",
                "ed25519Verify",
                "circuit",
                struct_args.clone(),
                TypeDescriptor::Boolean,
            ),
            vec![
                Expression::Var {
                    name: "msg".to_owned(),
                },
                Expression::Var {
                    name: "sig".to_owned(),
                },
                Expression::Var {
                    name: "pk".to_owned(),
                },
            ],
            struct_args,
            TypeDescriptor::Boolean,
            Value::Array(vec![
                Value::Bytes(msg.to_vec()),
                Value::Object(sig_obj),
                Value::Bytes(pk_bytes),
            ]),
            coin_pk,
        )
        .await;
        assert_eq!(struct_res.result, Value::Bool(true));
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn native_secp256r1_and_secp256k1_ecdsa_verify_semantics() {
        use ethnum::U256;
        use moonproof_ledger::foreign_curve::{self as fc, ForeignCurve};

        let cases = [
            (
                "secp256r1EcdsaVerify",
                ForeignCurve::Secp256r1,
                TypeDescriptor::Secp256r1Point,
                super::super::curve::SECP256R1_SCALAR_MODULUS,
            ),
            (
                "secp256k1EcdsaVerify",
                ForeignCurve::Secp256k1,
                TypeDescriptor::Secp256k1Point,
                super::super::curve::SECP256K1_SCALAR_MODULUS,
            ),
        ];

        let coin_pk = CoinPublicKey([0x22u8; 32]);
        let b32 = TypeDescriptor::Bytes { length: 32 };
        let b33 = TypeDescriptor::Bytes { length: 33 };
        let sig_struct_ty = TypeDescriptor::Struct {
            name: "EcdsaSig".to_owned(),
            elements: vec![
                moonproof_ir::ir::StructField {
                    name: "r".to_owned(),
                    field_type: b32.clone(),
                },
                moonproof_ir::ir::StructField {
                    name: "s".to_owned(),
                    field_type: b32.clone(),
                },
            ],
        };

        for (intrinsic, curve, point_ty, n) in cases {
            // Valid signature with pk = G (sk = 1), k = 1 -> R = G, r = gx mod n,
            // z = (1 - r) mod n, s = 1 -> u1 = 1 - r, u2 = r -> pt = G -> x mod n == r.
            let g_affine = fc::mul_generator(curve, &U256::ONE.to_le_bytes()).unwrap();
            let (gx_le, _) = g_affine.unwrap();
            let gx_u256 = U256::from_le_bytes(gx_le);
            let r_valid = gx_u256 % n;
            let z_valid = (n + U256::ONE - r_valid) % n;
            let s_valid = U256::ONE;

            let pk_val = super::super::curve::affine_to_value(curve, &g_affine);
            let pk_compressed = fc::to_bytes(curve, &g_affine).unwrap();
            assert_eq!(pk_compressed.len(), 33);

            let sig_obj = |r_u: U256, s_u: U256| {
                let mut m = std::collections::BTreeMap::new();
                m.insert("r".to_owned(), Value::Bytes(r_u.to_be_bytes().to_vec()));
                m.insert("s".to_owned(), Value::Bytes(s_u.to_be_bytes().to_vec()));
                Value::Object(m)
            };

            let native_args = vec![
                Argument {
                    name: "msg_hash".to_owned(),
                    arg_type: b32.clone(),
                },
                Argument {
                    name: "sig".to_owned(),
                    arg_type: sig_struct_ty.clone(),
                },
                Argument {
                    name: "pk".to_owned(),
                    arg_type: point_ty.clone(),
                },
            ];
            let ir = ir_calling_native(
                Native::new_intrinsic(
                    intrinsic,
                    intrinsic,
                    "circuit",
                    native_args.clone(),
                    TypeDescriptor::Boolean,
                ),
                vec![
                    Expression::Var {
                        name: "msg_hash".to_owned(),
                    },
                    Expression::Var {
                        name: "sig".to_owned(),
                    },
                    Expression::Var {
                        name: "pk".to_owned(),
                    },
                ],
                native_args.clone(),
                TypeDescriptor::Boolean,
            );
            let (exec, state) = init_empty(ir, coin_pk).await;

            // 1. Valid signature -> true
            let ok = exec
                .execute_circuit(
                    "run",
                    make_ctx(state.clone(), coin_pk),
                    Value::Array(vec![
                        Value::Bytes(z_valid.to_be_bytes().to_vec()),
                        sig_obj(r_valid, s_valid),
                        pk_val.clone(),
                    ]),
                )
                .await
                .unwrap();
            assert_eq!(ok.result, Value::Bool(true), "{intrinsic} valid sig");

            // 2. Tampered message hash -> false
            let bad_z = exec
                .execute_circuit(
                    "run",
                    make_ctx(state.clone(), coin_pk),
                    Value::Array(vec![
                        Value::Bytes((z_valid + U256::ONE).to_be_bytes().to_vec()),
                        sig_obj(r_valid, s_valid),
                        pk_val.clone(),
                    ]),
                )
                .await
                .unwrap();
            assert_eq!(bad_z.result, Value::Bool(false), "{intrinsic} tampered msg");

            // 3. Tampered signature s -> false
            let bad_s = exec
                .execute_circuit(
                    "run",
                    make_ctx(state.clone(), coin_pk),
                    Value::Array(vec![
                        Value::Bytes(z_valid.to_be_bytes().to_vec()),
                        sig_obj(r_valid, U256::from(2u64)),
                        pk_val.clone(),
                    ]),
                )
                .await
                .unwrap();
            assert_eq!(bad_s.result, Value::Bool(false), "{intrinsic} tampered sig");

            // 4. Non-canonical scalar s = n + 1 -> false
            let non_canon = exec
                .execute_circuit(
                    "run",
                    make_ctx(state.clone(), coin_pk),
                    Value::Array(vec![
                        Value::Bytes(z_valid.to_be_bytes().to_vec()),
                        sig_obj(r_valid, n + U256::ONE),
                        pk_val.clone(),
                    ]),
                )
                .await
                .unwrap();
            assert_eq!(
                non_canon.result,
                Value::Bool(false),
                "{intrinsic} non-canonical s"
            );

            // 5. Identity point pt == O (z = 1, r = n - 1, s = 1 -> G + (-G) = O) -> false
            let id_pt = exec
                .execute_circuit(
                    "run",
                    make_ctx(state.clone(), coin_pk),
                    Value::Array(vec![
                        Value::Bytes(U256::ONE.to_be_bytes().to_vec()),
                        sig_obj(n - U256::ONE, U256::ONE),
                        pk_val.clone(),
                    ]),
                )
                .await
                .unwrap();
            assert_eq!(
                id_pt.result,
                Value::Bool(false),
                "{intrinsic} identity pt == O"
            );

            // 6. CastFromBytes(Bytes<33> -> Point) path (Pact 5 compressed pubkey shape) -> true
            let compressed_circuit_args = vec![
                Argument {
                    name: "msg_hash".to_owned(),
                    arg_type: b32.clone(),
                },
                Argument {
                    name: "sig".to_owned(),
                    arg_type: sig_struct_ty.clone(),
                },
                Argument {
                    name: "pk_bytes".to_owned(),
                    arg_type: b33.clone(),
                },
            ];
            let compressed_res = run_native_ir(
                Native::new_intrinsic(
                    intrinsic,
                    intrinsic,
                    "circuit",
                    native_args,
                    TypeDescriptor::Boolean,
                ),
                vec![
                    Expression::Var {
                        name: "msg_hash".to_owned(),
                    },
                    Expression::Var {
                        name: "sig".to_owned(),
                    },
                    Expression::CastFromBytes {
                        to: point_ty,
                        length: 33,
                        value: Box::new(Expression::Var {
                            name: "pk_bytes".to_owned(),
                        }),
                    },
                ],
                compressed_circuit_args,
                TypeDescriptor::Boolean,
                Value::Array(vec![
                    Value::Bytes(z_valid.to_be_bytes().to_vec()),
                    sig_obj(r_valid, s_valid),
                    Value::Bytes(pk_compressed),
                ]),
                coin_pk,
            )
            .await;
            assert_eq!(
                compressed_res.result,
                Value::Bool(true),
                "{intrinsic} CastFromBytes compressed pk"
            );
        }
    }

    #[tokio::test]
    async fn downcast_unsigned_enforces_maxval_for_uint16_uint32_uint64_and_bounded() {
        let cases: &[(&str, u128, u128)] = &[
            ("u8", u128::from(u8::MAX), u128::from(u64::MAX)),
            ("u16", u128::from(u16::MAX), u128::from(u64::MAX)),
            ("u32", u128::from(u32::MAX), u128::from(u64::MAX)),
            ("u64", u128::from(u64::MAX), u128::MAX),
            ("bounded_100", 100, u128::from(u64::MAX)),
        ];

        let mut ir = moonproof_ir::MoonIr::new("0.36.1", "0.28.0", "0.14.0");
        for &(name, maxval, from_max) in cases {
            ir.add_circuit(moonproof_ir::ir::CircuitBody {
                name: name.to_owned(),
                internal_name: format!("_{name}"),
                internal_uniq: None,
                exported: true,
                pure: true,
                proof: true,
                arguments: vec![moonproof_ir::ir::Argument {
                    name: "x".to_owned(),
                    arg_type: TypeDescriptor::Uint {
                        maxval: IntLit::from_u128(from_max),
                        alignment_bytes: None,
                    },
                }],
                result_type: TypeDescriptor::Uint {
                    maxval: IntLit::from_u128(maxval),
                    alignment_bytes: None,
                },
                body: Statement::Expr {
                    value: Expression::DowncastUnsigned {
                        from_bits: Some(IntLit::from_u128(from_max)),
                        to_bits: IntLit::from_u128(maxval),
                        value: Box::new(Expression::Var {
                            name: "x".to_owned(),
                        }),
                    },
                },
            });
        }

        let coin_pk = crate::types::CoinPublicKey([0x11; 32]);
        let (exec, state) = init_empty(ir, coin_pk).await;

        for &(name, maxval, _) in cases {
            // Untraced and traced runs must both accept `maxval` and
            // reject `maxval + 1`.
            let at_max = uint_value(maxval);
            let over_max = uint_value(maxval + 1);

            let res_vm = exec
                .execute_circuit(name, make_ctx(state.clone(), coin_pk), at_max.clone())
                .await
                .unwrap_or_else(|e| panic!("VM {name} at maxval={maxval} failed: {e}"));
            assert_eq!(res_vm.result, at_max, "VM {name} at maxval");

            let err_vm = exec
                .execute_circuit(name, make_ctx(state.clone(), coin_pk), over_max.clone())
                .await;
            assert!(
                err_vm.is_err(),
                "VM {name} at maxval+1 ({}) must overflow",
                maxval + 1
            );

            // The same through `execute_circuit_traced`.
            let mut trace = crate::trace::ExecutionTrace::default();
            let res_interp = exec
                .execute_circuit_traced(
                    name,
                    make_ctx(state.clone(), coin_pk),
                    at_max.clone(),
                    crate::trace::TraceLevel::Full,
                    Some(&mut trace),
                )
                .await
                .unwrap_or_else(|e| panic!("interp {name} at maxval={maxval} failed: {e}"));
            assert_eq!(res_interp.result, at_max, "interp {name} at maxval");

            let err_interp = exec
                .execute_circuit_traced(
                    name,
                    make_ctx(state.clone(), coin_pk),
                    over_max,
                    crate::trace::TraceLevel::Full,
                    Some(&mut trace),
                )
                .await;
            assert!(
                err_interp.is_err(),
                "interp {name} at maxval+1 ({}) must overflow",
                maxval + 1
            );
        }
    }
}
