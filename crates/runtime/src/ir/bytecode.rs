//! Flat register-slot bytecode compiler and executor for [`MoonIr`].
//!
//! Compiles each [`CircuitBody`] (and constructor body) lazily on first
//! execution into a dense, flat slice of fixed-size register instructions
//! operating over a reusable `Vec<VmVal>` register stack. Eliminates AST
//! recursion, per-variable `FxHashMap<String, RuntimeValue>` lookups,
//! `BTreeMap` struct construction, and `Vec<u8>` allocations for 32-byte
//! hashes and field elements on hot paths.
//!
//! Any unsupported or malformed IR construct causes compilation to return
//! `None`, falling back seamlessly to the AST interpreter in [`super::interp`].

use std::cell::RefCell;
use std::sync::Arc;

use ethnum::U256;
use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::context::Effects;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::{GatherEvent, ResultModeGather};
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_runtime_ir::ir::{
    AdtOpInvocation, Argument, CircuitBody, Constructor, Expression, FieldType, MoonIr, Statement,
    TypeDescriptor, VmInstr,
};
use moonproof_runtime_ir::RuntimeValue as Value;
use rustc_hash::{FxBuildHasher, FxHashMap};

use super::descriptor::{decode_aligned_value_full, encode_literal, FabPlan};
use super::error::{IrDriverError, Result};
use super::index::{IrIndex, NativeFabPlans};
use super::interp::{
    bridge_zswap_kernel_witness_local, decode_value_as, empty_contract_state, empty_effects,
    eval_contract_call_values, eval_native_circuit, run_statement, EmittedEvent, InterpState,
    VarMap, VmSession,
};
use super::vm_decode::{compile_vm_ops, QueryFlags, SlotCompiledQuery, SlotQueryBody};
use super::vm_val::{default_vm_val, VmVal};
use super::witnesses::Witnesses;
use crate::cross_contract::CallTreeRun;
use crate::zswap_local::CompactZswapLocalState;

/// Initial register-stack capacity reserved per thread-local register buffer.
const INITIAL_REG_STACK_CAPACITY: usize = 64;

/// Maximum retained register-stack capacity in the thread-local pool.
const MAX_POOLED_REG_CAPACITY: usize = 512;

std::thread_local! {
    static VM_REG_POOL: RefCell<Vec<VmVal>> = const { RefCell::new(Vec::new()) };
}

fn take_pooled_regs() -> Vec<VmVal> {
    VM_REG_POOL.with(|pool| {
        let mut regs = std::mem::take(&mut *pool.borrow_mut());
        if regs.capacity() == 0 {
            regs.reserve(INITIAL_REG_STACK_CAPACITY);
        }
        regs
    })
}

fn return_pooled_regs(mut regs: Vec<VmVal>) {
    regs.clear();
    if regs.capacity() <= MAX_POOLED_REG_CAPACITY {
        let _ = VM_REG_POOL.try_with(|pool| {
            let mut slot = pool.borrow_mut();
            if slot.capacity() < regs.capacity() {
                *slot = regs;
            }
        });
    }
}

/// RAII wrapper around a thread-local pooled `Vec<VmVal>` register stack.
/// Returns the backing buffer to `VM_REG_POOL` on drop while still allowing
/// callers to move every other field out of [`BytecodeVm`].
pub(crate) struct PooledRegs(Vec<VmVal>);

impl PooledRegs {
    fn take() -> Self {
        Self(take_pooled_regs())
    }
}

impl std::ops::Deref for PooledRegs {
    type Target = Vec<VmVal>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for PooledRegs {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PooledRegs {
    fn drop(&mut self) {
        return_pooled_regs(std::mem::take(&mut self.0));
    }
}

/// Sentinel for `EltRef::field_idx` when no static positional hint is known.
const NO_FIELD_HINT: u16 = u16::MAX;

/// Spread-aware array literal element list `(is_spread, slot)`.
type SpreadItemList = Box<[(bool, u16)]>;

/// Pre-compiled flat register bytecode for a single circuit or constructor.
#[derive(Debug)]
pub(crate) struct CompiledCircuit {
    pub(crate) num_slots: u16,
    code: Box<[Inst]>,
    consts: Box<[VmVal]>,
    arg_lists: Box<[u16]>,
    spread_lists: Box<[SpreadItemList]>,
    struct_shapes: Box<[Box<[Arc<str>]>]>,
    strings: Box<[Arc<str>]>,
    eq_kinds: Box<[EqKind]>,
    casts: Box<[CastKind]>,
    queries: Box<[AdtQuerySite]>,
    emits: Box<[EmitSite]>,
    native_sites: Box<[NativeCallSite]>,
    contract_calls: Box<[ContractCallSite]>,
}

#[derive(Debug, Clone, Copy)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Lt,
    Le,
    Gt,
    Ge,
}

impl BinOp {
    fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "+" => Self::Add,
            "-" => Self::Sub,
            "*" => Self::Mul,
            "<" => Self::Lt,
            "<=" => Self::Le,
            ">" => Self::Gt,
            ">=" => Self::Ge,
            _ => return None,
        })
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Inst {
    LoadConst {
        dst: u16,
        const_idx: u16,
    },
    LoadNull {
        dst: u16,
    },
    LoadBool {
        dst: u16,
        val: bool,
    },
    LoadZeroInt {
        dst: u16,
    },
    Move {
        dst: u16,
        src: u16,
    },
    AssertBoolMove {
        dst: u16,
        src: u16,
        is_or: bool,
    },
    Binop {
        dst: u16,
        op: BinOp,
        field_type: Option<FieldType>,
        lhs: u16,
        rhs: u16,
    },
    Eq {
        dst: u16,
        eq_idx: u16,
        lhs: u16,
        rhs: u16,
        negate: bool,
    },
    Not {
        dst: u16,
        src: u16,
    },
    Jump {
        target: u32,
    },
    JumpIfFalse {
        cond: u16,
        target: u32,
        strict: bool,
    },
    JumpIfTrue {
        cond: u16,
        target: u32,
        strict: bool,
    },
    JumpIfGeU32 {
        idx: u16,
        limit: u32,
        target: u32,
    },
    IncInt {
        slot: u16,
    },
    CheckIterable {
        src: u16,
    },
    IterElem {
        dst: u16,
        src: u16,
        idx: u16,
        expected_len: u32,
        is_map: bool,
    },
    Assert {
        cond: u16,
        msg_idx: u16,
    },
    MakeArray {
        dst: u16,
        arg_start: u32,
        arg_len: u16,
    },
    MakeArraySpread {
        dst: u16,
        spread_idx: u16,
    },
    MakeObject {
        dst: u16,
        shape_idx: u16,
        arg_start: u32,
    },
    EltRef {
        dst: u16,
        obj: u16,
        field_idx: u16,
        name_idx: u16,
    },
    TupleRef {
        dst: u16,
        arr: u16,
        idx: u32,
    },
    VectorRef {
        dst: u16,
        arr: u16,
        idx: u16,
    },
    BytesRef {
        dst: u16,
        bytes: u16,
        idx: u16,
    },
    TupleSlice {
        dst: u16,
        arr: u16,
        start: u32,
        len: u32,
    },
    VectorSlice {
        dst: u16,
        arr: u16,
        start: u16,
        len: u32,
    },
    BytesSlice {
        dst: u16,
        bytes: u16,
        start: u16,
        len: u32,
    },
    Cast {
        dst: u16,
        src: u16,
        cast_idx: u16,
    },
    AdtOp {
        dst: u16,
        query_idx: u16,
    },
    Emit {
        dst: u16,
        emit_idx: u16,
        payload: u16,
    },
    CallCircuit {
        dst: u16,
        circuit_idx: u32,
        arg_start: u32,
        arg_len: u16,
    },
    CallWitness {
        dst: u16,
        witness_idx: u32,
        arg_start: u32,
        arg_len: u16,
    },
    CallNative {
        dst: u16,
        native_site_idx: u16,
        arg_start: u32,
        arg_len: u16,
    },
    ContractCall {
        dst: u16,
        site_idx: u16,
        addr: u16,
        arg_start: u32,
        arg_len: u16,
    },
    BuilderNew {
        cap: u32,
    },
    BuilderPush {
        src: u16,
    },
    BuilderFinish {
        dst: u16,
    },
    Return {
        src: u16,
    },
}

#[derive(Debug)]
enum EqKind {
    Untyped,
    Bool(FabPlan),
    Uint {
        max: u128,
        plan: FabPlan,
    },
    Bytes {
        length: u32,
        plan: FabPlan,
    },
    Field(FabPlan),
    Enum {
        variants: Box<[Arc<str>]>,
        plan: FabPlan,
    },
    Planned(FabPlan),
    Fallback(Box<TypeDescriptor>),
}

#[derive(Debug)]
enum CastKind {
    DowncastUnsigned {
        to_bits: u32,
    },
    FieldToBytes {
        length: u32,
        has_field_type: bool,
    },
    CastToField {
        field_type: FieldType,
    },
    CastFromField {
        max: u128,
    },
    CastFromBytes {
        to: Box<TypeDescriptor>,
        length: u32,
    },
    VectorToBytes {
        length: u32,
    },
    BytesToVector {
        length: u32,
    },
    CastFromEnum {
        variants: Box<[Arc<str>]>,
        max_uint: Option<u128>,
    },
    CastToEnum {
        variants: Box<[Arc<str>]>,
    },
}

#[derive(Debug)]
struct AdtQuerySite {
    query: SlotCompiledQuery,
    adt: Arc<str>,
    operation: Arc<str>,
    return_is_unit: bool,
    result_plan: Option<FabPlan>,
    result_type: TypeDescriptor,
}

#[derive(Debug)]
struct EmitSite {
    query: SlotCompiledQuery,
    event_version: u32,
    event_tag: u32,
    payload_length: u32,
}

#[derive(Debug, Clone, Copy)]
enum NativeKind {
    OwnPublicKey,
    CreateZswapOutput,
    CreateZswapInput,
    WitnessCallback,
    PersistentHash,
    TransientHash,
    TransientCommit,
    DegradeToTransient,
    UpgradeFromTransient,
    PersistentCommit,
    CoinCommitment,
    TokenType,
    HashToCurve,
    Keccak256,
    Sha512,
    FallbackCircuit,
}

#[derive(Debug)]
enum NativeCallSite {
    Resolved {
        native_idx: usize,
        kind: NativeKind,
        name: Arc<str>,
        intrinsic: Arc<str>,
    },
    Overloaded {
        name: Arc<str>,
        candidates: Box<[usize]>,
    },
}

#[derive(Debug)]
struct ContractCallSite {
    circuit: Arc<str>,
    address_type: TypeDescriptor,
}

// ===========================================================================
// Compiler
// ===========================================================================

/// Compile a circuit body into flat register bytecode. Returns `None` if the
/// body uses an unsupported or unresolvable construct so execution falls back
/// to the AST interpreter.
#[must_use]
pub(crate) fn compile_circuit(
    ir: &MoonIr,
    index: &IrIndex,
    circuit: &CircuitBody,
) -> Option<CompiledCircuit> {
    compile_body(ir, index, &circuit.arguments, &circuit.body)
}

/// Compile a constructor body into flat register bytecode.
#[must_use]
pub(crate) fn compile_constructor(
    ir: &MoonIr,
    index: &IrIndex,
    ctor: &Constructor,
) -> Option<CompiledCircuit> {
    compile_body(ir, index, &ctor.arguments, &ctor.body)
}

fn compile_body(
    ir: &MoonIr,
    index: &IrIndex,
    arguments: &[Argument],
    body: &Statement,
) -> Option<CompiledCircuit> {
    let num_args = u16::try_from(arguments.len()).ok()?;
    let mut compiler = Compiler {
        ir,
        index,
        num_slots: num_args,
        arg_slots: FxHashMap::with_capacity_and_hasher(arguments.len(), FxBuildHasher),
        local_slots: FxHashMap::default(),
        has_mutation: stmt_has_mutation(body),
        code: Vec::with_capacity(32),
        consts: Vec::new(),
        arg_lists: Vec::new(),
        spread_lists: Vec::new(),
        struct_shapes: Vec::new(),
        strings: Vec::new(),
        string_dedup: FxHashMap::default(),
        eq_kinds: Vec::new(),
        casts: Vec::new(),
        queries: Vec::new(),
        emits: Vec::new(),
        native_sites: Vec::new(),
        contract_calls: Vec::new(),
    };

    for (i, arg) in arguments.iter().enumerate() {
        let slot = u16::try_from(i).ok()?;
        compiler.arg_slots.insert(arg.name.clone(), slot);
    }

    let ret_slot = compiler.alloc_slot()?;
    compiler.compile_stmt(body, Some(ret_slot))?;
    compiler.code.push(Inst::Return { src: ret_slot });

    Some(CompiledCircuit {
        num_slots: compiler.num_slots,
        code: compiler.code.into_boxed_slice(),
        consts: compiler.consts.into_boxed_slice(),
        arg_lists: compiler.arg_lists.into_boxed_slice(),
        spread_lists: compiler.spread_lists.into_boxed_slice(),
        struct_shapes: compiler.struct_shapes.into_boxed_slice(),
        strings: compiler.strings.into_boxed_slice(),
        eq_kinds: compiler.eq_kinds.into_boxed_slice(),
        casts: compiler.casts.into_boxed_slice(),
        queries: compiler.queries.into_boxed_slice(),
        emits: compiler.emits.into_boxed_slice(),
        native_sites: compiler.native_sites.into_boxed_slice(),
        contract_calls: compiler.contract_calls.into_boxed_slice(),
    })
}

/// Detect whether `stmt` contains any `Assign`, `ConstDestructure`, or
/// re-bound `Const` name in the current lexical scope. When `false`, reading a
/// `Var` can reference its register slot directly without emitting a `Move`.
fn stmt_has_mutation(stmt: &Statement) -> bool {
    let mut seen = rustc_hash::FxHashSet::default();
    stmt_has_mutation_inner(stmt, &mut seen)
}

fn stmt_has_mutation_inner<'a>(
    stmt: &'a Statement,
    seen: &mut rustc_hash::FxHashSet<&'a str>,
) -> bool {
    match stmt {
        Statement::Seq { items } => items.iter().any(|s| stmt_has_mutation_inner(s, seen)),
        Statement::If { cond, then, r#else } => {
            expr_has_assign(cond)
                || stmt_has_mutation_inner(then, seen)
                || r#else
                    .as_deref()
                    .is_some_and(|e| stmt_has_mutation_inner(e, seen))
        }
        Statement::Const { binding, value } => {
            if !seen.insert(binding.name.as_str()) {
                return true;
            }
            expr_has_assign(value)
        }
        Statement::ConstDestructure { .. } => true,
        Statement::Expr { value } => expr_has_assign(value),
        Statement::Unimplemented | Statement::Noop => false,
    }
}

fn expr_has_assign(expr: &Expression) -> bool {
    match expr {
        Expression::Assign { .. } => true,
        Expression::If { cond, then, r#else } => {
            expr_has_assign(cond) || expr_has_assign(then) || expr_has_assign(r#else)
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            items.iter().any(|i| expr_has_assign(&i.value))
        }
        Expression::Seq { items }
        | Expression::Call {
            arguments: items, ..
        }
        | Expression::New {
            arguments: items, ..
        } => items.iter().any(expr_has_assign),
        Expression::ContractCall {
            address, arguments, ..
        } => expr_has_assign(address) || arguments.iter().any(expr_has_assign),
        Expression::Binop { left, right, .. }
        | Expression::Eq { left, right, .. }
        | Expression::Neq { left, right, .. }
        | Expression::And { left, right }
        | Expression::Or { left, right } => expr_has_assign(left) || expr_has_assign(right),
        Expression::VectorRef { value, index, .. } | Expression::BytesRef { value, index, .. } => {
            expr_has_assign(value) || expr_has_assign(index)
        }
        Expression::VectorSlice { value, start, .. }
        | Expression::BytesSlice { value, start, .. } => {
            expr_has_assign(value) || expr_has_assign(start)
        }
        Expression::Assert { cond, .. } => expr_has_assign(cond),
        Expression::Emit { payload, .. } => expr_has_assign(payload),
        Expression::EltRef { value, .. }
        | Expression::TupleRef { value, .. }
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
        | Expression::CastToEnum { value, .. } => expr_has_assign(value),
        Expression::Fold {
            initial, arguments, ..
        } => {
            let init_mut = initial
                .as_object()
                .and_then(|o| o.get("value"))
                .and_then(|v| decode_value_as::<Expression>(v).ok())
                .is_none_or(|e| expr_has_assign(&e));
            let args_mut = arguments.iter().any(|a| {
                a.as_object()
                    .and_then(|o| o.get("value"))
                    .and_then(|v| decode_value_as::<Expression>(v).ok())
                    .is_none_or(|e| expr_has_assign(&e))
            });
            init_mut || args_mut
        }
        Expression::Map { arguments, .. } => arguments.iter().any(|a| {
            a.as_object()
                .and_then(|o| o.get("value"))
                .and_then(|v| decode_value_as::<Expression>(v).ok())
                .is_none_or(|e| expr_has_assign(&e))
        }),
        Expression::Literal { .. }
        | Expression::Var { .. }
        | Expression::Default { .. }
        | Expression::EnumRef { .. }
        | Expression::AdtOp(_)
        | Expression::Unimplemented => false,
    }
}

struct Compiler<'a> {
    ir: &'a MoonIr,
    index: &'a IrIndex,
    num_slots: u16,
    arg_slots: FxHashMap<String, u16>,
    local_slots: FxHashMap<String, u16>,
    has_mutation: bool,
    code: Vec<Inst>,
    consts: Vec<VmVal>,
    arg_lists: Vec<u16>,
    spread_lists: Vec<SpreadItemList>,
    struct_shapes: Vec<Box<[Arc<str>]>>,
    strings: Vec<Arc<str>>,
    string_dedup: FxHashMap<Arc<str>, u16>,
    eq_kinds: Vec<EqKind>,
    casts: Vec<CastKind>,
    queries: Vec<AdtQuerySite>,
    emits: Vec<EmitSite>,
    native_sites: Vec<NativeCallSite>,
    contract_calls: Vec<ContractCallSite>,
}

impl Compiler<'_> {
    #[inline]
    fn alloc_slot(&mut self) -> Option<u16> {
        let s = self.num_slots;
        self.num_slots = self.num_slots.checked_add(1)?;
        Some(s)
    }

    #[inline]
    fn lookup_var(&self, name: &str) -> Option<u16> {
        self.arg_slots
            .get(name)
            .copied()
            .or_else(|| self.local_slots.get(name).copied())
    }

    fn intern_string(&mut self, s: &str) -> Option<u16> {
        if let Some(&idx) = self.string_dedup.get(s) {
            return Some(idx);
        }
        let idx = u16::try_from(self.strings.len()).ok()?;
        let arc: Arc<str> = Arc::from(s);
        self.strings.push(Arc::clone(&arc));
        self.string_dedup.insert(arc, idx);
        Some(idx)
    }

    fn push_const(&mut self, val: VmVal) -> Option<u16> {
        let idx = u16::try_from(self.consts.len()).ok()?;
        self.consts.push(val);
        Some(idx)
    }

    fn push_arg_list(&mut self, slots: &[u16]) -> Option<(u32, u16)> {
        let start = u32::try_from(self.arg_lists.len()).ok()?;
        let len = u16::try_from(slots.len()).ok()?;
        self.arg_lists.extend_from_slice(slots);
        Some((start, len))
    }

    fn current_pc(&self) -> Option<u32> {
        u32::try_from(self.code.len()).ok()
    }

    fn patch_jump(&mut self, inst_idx: usize, target: u32) {
        match &mut self.code[inst_idx] {
            Inst::Jump { target: t }
            | Inst::JumpIfFalse { target: t, .. }
            | Inst::JumpIfTrue { target: t, .. }
            | Inst::JumpIfGeU32 { target: t, .. } => *t = target,
            _ => unreachable!("patch_jump called on non-jump instruction"),
        }
    }

    fn compile_stmt(&mut self, stmt: &Statement, dst: Option<u16>) -> Option<()> {
        match stmt {
            Statement::Seq { items } => {
                if items.is_empty() {
                    if let Some(d) = dst {
                        self.code.push(Inst::LoadNull { dst: d });
                    }
                    return Some(());
                }
                let last_idx = items.len() - 1;
                for (i, item) in items.iter().enumerate() {
                    let target = if i == last_idx { dst } else { None };
                    self.compile_stmt(item, target)?;
                }
                Some(())
            }
            Statement::Const { binding, value } => {
                if let Some(&existing) = self.local_slots.get(&binding.name) {
                    let tmp = self.alloc_slot()?;
                    self.compile_expr_into(value, tmp)?;
                    self.code.push(Inst::Move {
                        dst: existing,
                        src: tmp,
                    });
                } else {
                    let slot = self.alloc_slot()?;
                    self.compile_expr_into(value, slot)?;
                    self.local_slots.insert(binding.name.clone(), slot);
                }
                if let Some(d) = dst {
                    self.code.push(Inst::LoadNull { dst: d });
                }
                Some(())
            }
            Statement::ConstDestructure { bindings } => {
                for binding in bindings {
                    let slot = if let Some(&existing) = self.local_slots.get(&binding.name) {
                        existing
                    } else {
                        let s = self.alloc_slot()?;
                        self.local_slots.insert(binding.name.clone(), s);
                        s
                    };
                    self.code.push(Inst::LoadNull { dst: slot });
                }
                if let Some(d) = dst {
                    self.code.push(Inst::LoadNull { dst: d });
                }
                Some(())
            }
            Statement::If { cond, then, r#else } => {
                let cond_slot = self.compile_expr_val(cond)?;
                let jmp_else = self.code.len();
                self.code.push(Inst::JumpIfFalse {
                    cond: cond_slot,
                    target: 0,
                    strict: true,
                });

                let outer_locals = self.local_slots.clone();
                self.compile_stmt(then, dst)?;
                self.local_slots = outer_locals.clone();

                let jmp_end = self.code.len();
                self.code.push(Inst::Jump { target: 0 });
                let else_pc = self.current_pc()?;
                self.patch_jump(jmp_else, else_pc);

                if let Some(else_branch) = r#else {
                    self.compile_stmt(else_branch, dst)?;
                } else if let Some(d) = dst {
                    self.code.push(Inst::LoadNull { dst: d });
                }
                self.local_slots = outer_locals;

                let end_pc = self.current_pc()?;
                self.patch_jump(jmp_end, end_pc);
                Some(())
            }
            Statement::Expr { value } => {
                let d = match dst {
                    Some(d) => d,
                    None => self.alloc_slot()?,
                };
                self.compile_expr_into(value, d)
            }
            Statement::Noop => {
                if let Some(d) = dst {
                    self.code.push(Inst::LoadNull { dst: d });
                }
                Some(())
            }
            Statement::Unimplemented => None,
        }
    }

    /// Evaluate `expr` and return the register slot holding its value.
    /// When `has_mutation == false`, `Var` expressions return their bound
    /// slot directly without emitting a copy.
    fn compile_expr_val(&mut self, expr: &Expression) -> Option<u16> {
        if !self.has_mutation {
            match expr {
                Expression::Var { name } => return self.lookup_var(name),
                Expression::Cast { value, .. } | Expression::SafeCast { value, .. } => {
                    return self.compile_expr_val(value);
                }
                _ => {}
            }
        }
        let dst = self.alloc_slot()?;
        self.compile_expr_into(expr, dst)?;
        Some(dst)
    }

    #[allow(clippy::too_many_lines)]
    fn compile_expr_into(&mut self, expr: &Expression, dst: u16) -> Option<()> {
        match expr {
            Expression::Var { name } => {
                let src = self.lookup_var(name)?;
                if src != dst {
                    self.code.push(Inst::Move { dst, src });
                }
                Some(())
            }
            Expression::Literal { value } => {
                match value {
                    Value::Null => self.code.push(Inst::LoadNull { dst }),
                    Value::Bool(b) => self.code.push(Inst::LoadBool { dst, val: *b }),
                    Value::Int(0) => self.code.push(Inst::LoadZeroInt { dst }),
                    _ => {
                        let const_idx = self.push_const(VmVal::from_runtime_value(value))?;
                        self.code.push(Inst::LoadConst { dst, const_idx });
                    }
                }
                Some(())
            }
            Expression::Default { of_type } => {
                let val = default_vm_val(of_type).ok()?;
                let const_idx = self.push_const(val)?;
                self.code.push(Inst::LoadConst { dst, const_idx });
                Some(())
            }
            Expression::EnumRef { of_type, variant } => {
                let TypeDescriptor::Enum { elements, .. } = of_type else {
                    return None;
                };
                if !elements.iter().any(|v| v == variant) {
                    return None;
                }
                let const_idx = self.push_const(VmVal::Str(Arc::from(variant.as_str())))?;
                self.code.push(Inst::LoadConst { dst, const_idx });
                Some(())
            }
            Expression::If { cond, then, r#else } => {
                let cond_slot = self.compile_expr_val(cond)?;
                let jmp_else = self.code.len();
                self.code.push(Inst::JumpIfFalse {
                    cond: cond_slot,
                    target: 0,
                    strict: false,
                });
                self.compile_expr_into(then, dst)?;
                let jmp_end = self.code.len();
                self.code.push(Inst::Jump { target: 0 });
                let else_pc = self.current_pc()?;
                self.patch_jump(jmp_else, else_pc);
                self.compile_expr_into(r#else, dst)?;
                let end_pc = self.current_pc()?;
                self.patch_jump(jmp_end, end_pc);
                Some(())
            }
            Expression::And { left, right } => {
                let l = self.compile_expr_val(left)?;
                let jmp_false = self.code.len();
                self.code.push(Inst::JumpIfFalse {
                    cond: l,
                    target: 0,
                    strict: true,
                });
                let r = self.compile_expr_val(right)?;
                self.code.push(Inst::AssertBoolMove {
                    dst,
                    src: r,
                    is_or: false,
                });
                let jmp_end = self.code.len();
                self.code.push(Inst::Jump { target: 0 });
                let false_pc = self.current_pc()?;
                self.patch_jump(jmp_false, false_pc);
                self.code.push(Inst::LoadBool { dst, val: false });
                let end_pc = self.current_pc()?;
                self.patch_jump(jmp_end, end_pc);
                Some(())
            }
            Expression::Or { left, right } => {
                let l = self.compile_expr_val(left)?;
                let jmp_true = self.code.len();
                self.code.push(Inst::JumpIfTrue {
                    cond: l,
                    target: 0,
                    strict: true,
                });
                let r = self.compile_expr_val(right)?;
                self.code.push(Inst::AssertBoolMove {
                    dst,
                    src: r,
                    is_or: true,
                });
                let jmp_end = self.code.len();
                self.code.push(Inst::Jump { target: 0 });
                let true_pc = self.current_pc()?;
                self.patch_jump(jmp_true, true_pc);
                self.code.push(Inst::LoadBool { dst, val: true });
                let end_pc = self.current_pc()?;
                self.patch_jump(jmp_end, end_pc);
                Some(())
            }
            Expression::Not { value } => {
                let src = self.compile_expr_val(value)?;
                self.code.push(Inst::Not { dst, src });
                Some(())
            }
            Expression::Binop {
                op,
                of_type,
                left,
                right,
                ..
            } => {
                let bin_op = BinOp::parse(op)?;
                let field_type = of_type.as_ref().and_then(FieldType::of_descriptor);
                let lhs = self.compile_expr_val(left)?;
                let rhs = self.compile_expr_val(right)?;
                self.code.push(Inst::Binop {
                    dst,
                    op: bin_op,
                    field_type,
                    lhs,
                    rhs,
                });
                Some(())
            }
            Expression::Eq {
                of_type,
                left,
                right,
            } => self.compile_eq(dst, of_type.as_ref(), left, right, false),
            Expression::Neq {
                of_type,
                left,
                right,
            } => self.compile_eq(dst, of_type.as_ref(), left, right, true),
            Expression::Assert { cond, message } => {
                let cond_slot = self.compile_expr_val(cond)?;
                let msg_idx = self.intern_string(message)?;
                self.code.push(Inst::Assert {
                    cond: cond_slot,
                    msg_idx,
                });
                self.code.push(Inst::LoadNull { dst });
                Some(())
            }
            Expression::Seq { items } => {
                if items.is_empty() {
                    self.code.push(Inst::LoadNull { dst });
                    return Some(());
                }
                let last_idx = items.len() - 1;
                for (i, item) in items.iter().enumerate() {
                    let target = if i == last_idx {
                        dst
                    } else {
                        self.alloc_slot()?
                    };
                    self.compile_expr_into(item, target)?;
                }
                Some(())
            }
            Expression::Assign { name, value } => {
                let src = self.compile_expr_val(value)?;
                let slot = if let Some(&existing) = self.local_slots.get(name) {
                    existing
                } else {
                    let s = self.alloc_slot()?;
                    self.local_slots.insert(name.clone(), s);
                    s
                };
                if slot != src {
                    self.code.push(Inst::Move { dst: slot, src });
                }
                if dst != slot {
                    self.code.push(Inst::Move { dst, src: slot });
                }
                Some(())
            }
            Expression::Tuple { items } | Expression::Vector { items } => {
                let has_spread = items.iter().any(|i| i.kind != "single");
                if has_spread {
                    let mut pairs = Vec::with_capacity(items.len());
                    for item in items {
                        let is_spread = match item.kind.as_str() {
                            "single" => false,
                            "spread" => true,
                            _ => return None,
                        };
                        let s = self.compile_expr_val(&item.value)?;
                        pairs.push((is_spread, s));
                    }
                    let spread_idx = u16::try_from(self.spread_lists.len()).ok()?;
                    self.spread_lists.push(pairs.into_boxed_slice());
                    self.code.push(Inst::MakeArraySpread { dst, spread_idx });
                } else {
                    let mut slots = Vec::with_capacity(items.len());
                    for item in items {
                        slots.push(self.compile_expr_val(&item.value)?);
                    }
                    let (arg_start, arg_len) = self.push_arg_list(&slots)?;
                    self.code.push(Inst::MakeArray {
                        dst,
                        arg_start,
                        arg_len,
                    });
                }
                Some(())
            }
            Expression::New { of_type, arguments } => {
                let mut ty = of_type;
                while let TypeDescriptor::Alias { of, .. } = ty {
                    ty = of;
                }
                let mut slots = Vec::with_capacity(arguments.len());
                for arg in arguments {
                    slots.push(self.compile_expr_val(arg)?);
                }
                match ty {
                    TypeDescriptor::Struct { elements, .. } => {
                        if elements.len() != slots.len() {
                            return None;
                        }
                        let fields: Vec<Arc<str>> = elements
                            .iter()
                            .map(|f| Arc::from(f.name.as_str()))
                            .collect();
                        let shape_idx = u16::try_from(self.struct_shapes.len()).ok()?;
                        self.struct_shapes.push(fields.into_boxed_slice());
                        let (arg_start, _) = self.push_arg_list(&slots)?;
                        self.code.push(Inst::MakeObject {
                            dst,
                            shape_idx,
                            arg_start,
                        });
                        Some(())
                    }
                    TypeDescriptor::Tuple { types } => {
                        if types.len() != slots.len() {
                            return None;
                        }
                        let (arg_start, arg_len) = self.push_arg_list(&slots)?;
                        self.code.push(Inst::MakeArray {
                            dst,
                            arg_start,
                            arg_len,
                        });
                        Some(())
                    }
                    TypeDescriptor::Vector { length, .. } => {
                        if *length as usize != slots.len() {
                            return None;
                        }
                        let (arg_start, arg_len) = self.push_arg_list(&slots)?;
                        self.code.push(Inst::MakeArray {
                            dst,
                            arg_start,
                            arg_len,
                        });
                        Some(())
                    }
                    _ => None,
                }
            }
            Expression::EltRef {
                value,
                field,
                index,
            } => {
                let obj = self.compile_expr_val(value)?;
                let field_idx = index
                    .as_u32()
                    .and_then(|i| u16::try_from(i).ok())
                    .filter(|&i| i != NO_FIELD_HINT)
                    .unwrap_or(NO_FIELD_HINT);
                let name_idx = self.intern_string(field)?;
                self.code.push(Inst::EltRef {
                    dst,
                    obj,
                    field_idx,
                    name_idx,
                });
                Some(())
            }
            Expression::TupleRef { value, index } => {
                let arr = self.compile_expr_val(value)?;
                let idx = index.as_u32()?;
                self.code.push(Inst::TupleRef { dst, arr, idx });
                Some(())
            }
            Expression::VectorRef { value, index, .. } => {
                let arr = self.compile_expr_val(value)?;
                let idx = self.compile_expr_val(index)?;
                self.code.push(Inst::VectorRef { dst, arr, idx });
                Some(())
            }
            Expression::BytesRef { value, index, .. } => {
                let bytes = self.compile_expr_val(value)?;
                let idx = self.compile_expr_val(index)?;
                self.code.push(Inst::BytesRef { dst, bytes, idx });
                Some(())
            }
            Expression::TupleSlice {
                value,
                start,
                length,
                ..
            } => {
                let arr = self.compile_expr_val(value)?;
                let start_u = start.as_u32()?;
                let len_u = length.as_u32()?;
                self.code.push(Inst::TupleSlice {
                    dst,
                    arr,
                    start: start_u,
                    len: len_u,
                });
                Some(())
            }
            Expression::VectorSlice {
                value,
                start,
                length,
                ..
            } => {
                let arr = self.compile_expr_val(value)?;
                let start_slot = self.compile_expr_val(start)?;
                let len_u = length.as_u32()?;
                self.code.push(Inst::VectorSlice {
                    dst,
                    arr,
                    start: start_slot,
                    len: len_u,
                });
                Some(())
            }
            Expression::BytesSlice {
                value,
                start,
                length,
                ..
            } => {
                let bytes = self.compile_expr_val(value)?;
                let start_slot = self.compile_expr_val(start)?;
                let len_u = length.as_u32()?;
                self.code.push(Inst::BytesSlice {
                    dst,
                    bytes,
                    start: start_slot,
                    len: len_u,
                });
                Some(())
            }
            Expression::Cast { value, .. } | Expression::SafeCast { value, .. } => {
                self.compile_expr_into(value, dst)
            }
            Expression::DowncastUnsigned { value, to_bits, .. } => {
                let src = self.compile_expr_val(value)?;
                let bits = to_bits.as_u32()?;
                let cast_idx = self.push_cast(CastKind::DowncastUnsigned { to_bits: bits })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::FieldToBytes {
                length,
                field_type,
                value,
            } => {
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::FieldToBytes {
                    length: *length,
                    has_field_type: field_type.is_some(),
                })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::CastToField {
                field_type, value, ..
            } => {
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::CastToField {
                    field_type: *field_type,
                })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::CastFromField { maxval, value, .. } => {
                let src = self.compile_expr_val(value)?;
                let max = maxval.as_u128()?;
                let cast_idx = self.push_cast(CastKind::CastFromField { max })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::CastFromBytes { to, length, value } => {
                let src = self.compile_expr_val(value)?;
                let mut target = to;
                while let TypeDescriptor::Alias { of, .. } = target {
                    target = of;
                }
                let cast_idx = self.push_cast(CastKind::CastFromBytes {
                    to: Box::new(target.clone()),
                    length: *length,
                })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::VectorToBytes { length, value } => {
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::VectorToBytes { length: *length })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::BytesToVector { length, value } => {
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::BytesToVector { length: *length })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::CastFromEnum { from, to, value } => {
                let TypeDescriptor::Enum { elements, .. } = from else {
                    return None;
                };
                let max_uint = match to {
                    TypeDescriptor::Uint { maxval, .. } => maxval.as_u128(),
                    _ => None,
                };
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::CastFromEnum {
                    variants: elements.iter().map(|s| Arc::from(s.as_str())).collect(),
                    max_uint,
                })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::CastToEnum { to, value, .. } => {
                let TypeDescriptor::Enum { elements, .. } = to else {
                    return None;
                };
                let src = self.compile_expr_val(value)?;
                let cast_idx = self.push_cast(CastKind::CastToEnum {
                    variants: elements.iter().map(|s| Arc::from(s.as_str())).collect(),
                })?;
                self.code.push(Inst::Cast { dst, src, cast_idx });
                Some(())
            }
            Expression::AdtOp(inv) => self.compile_adt_op(dst, inv),
            Expression::Emit {
                event_version,
                event_tag,
                payload_length,
                payload,
                vm_ops,
            } => self.compile_emit(
                dst,
                *event_version,
                *event_tag,
                *payload_length,
                payload,
                vm_ops,
            ),
            Expression::Call {
                function,
                function_uniq,
                arguments,
            } => self.compile_call(dst, function, *function_uniq, arguments),
            Expression::ContractCall {
                circuit,
                address,
                address_type,
                arguments,
            } => {
                let addr = self.compile_expr_val(address)?;
                let mut slots = Vec::with_capacity(arguments.len());
                for arg in arguments {
                    slots.push(self.compile_expr_val(arg)?);
                }
                let (arg_start, arg_len) = self.push_arg_list(&slots)?;
                let site_idx = u16::try_from(self.contract_calls.len()).ok()?;
                self.contract_calls.push(ContractCallSite {
                    circuit: Arc::from(circuit.as_str()),
                    address_type: address_type.clone(),
                });
                self.code.push(Inst::ContractCall {
                    dst,
                    site_idx,
                    addr,
                    arg_start,
                    arg_len,
                });
                Some(())
            }
            Expression::Fold {
                length,
                function,
                initial,
                arguments,
            } => self.compile_fold(dst, length, function, initial, arguments),
            Expression::Map {
                length,
                function,
                arguments,
            } => self.compile_map(dst, length, function, arguments),
            Expression::Unimplemented => None,
        }
    }

    fn push_cast(&mut self, kind: CastKind) -> Option<u16> {
        let idx = u16::try_from(self.casts.len()).ok()?;
        self.casts.push(kind);
        Some(idx)
    }

    fn compile_eq(
        &mut self,
        dst: u16,
        of_type: Option<&TypeDescriptor>,
        left: &Expression,
        right: &Expression,
        negate: bool,
    ) -> Option<()> {
        let lhs = self.compile_expr_val(left)?;
        let rhs = self.compile_expr_val(right)?;
        let kind = match of_type {
            None => EqKind::Untyped,
            Some(mut ty) => {
                while let TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } = ty {
                    ty = of;
                }
                match ty {
                    TypeDescriptor::Boolean => EqKind::Bool(FabPlan::compile(ty)?),
                    TypeDescriptor::Uint { maxval, .. } => {
                        let plan = FabPlan::compile(ty)?;
                        if let Some(max) = maxval.as_u128() {
                            EqKind::Uint { max, plan }
                        } else {
                            EqKind::Planned(plan)
                        }
                    }
                    TypeDescriptor::Counter => EqKind::Uint {
                        max: u128::from(u64::MAX),
                        plan: FabPlan::compile(ty)?,
                    },
                    TypeDescriptor::Bytes { length } => EqKind::Bytes {
                        length: *length,
                        plan: FabPlan::compile(ty)?,
                    },
                    TypeDescriptor::Field => EqKind::Field(FabPlan::compile(ty)?),
                    TypeDescriptor::Enum { elements, .. } => EqKind::Enum {
                        variants: elements.iter().map(|s| Arc::from(s.as_str())).collect(),
                        plan: FabPlan::compile(ty)?,
                    },
                    _ => match FabPlan::compile(ty) {
                        Some(plan) => EqKind::Planned(plan),
                        None => EqKind::Fallback(Box::new(ty.clone())),
                    },
                }
            }
        };
        let eq_idx = u16::try_from(self.eq_kinds.len()).ok()?;
        self.eq_kinds.push(kind);
        self.code.push(Inst::Eq {
            dst,
            eq_idx,
            lhs,
            rhs,
            negate,
        });
        Some(())
    }

    fn compile_slot_query(&self, vm_ops: &[VmInstr]) -> Option<SlotCompiledQuery> {
        let compiled_owned;
        let compiled = if let Some(q) = self.index.compiled_query(self.ir, vm_ops) {
            q
        } else {
            compiled_owned = compile_vm_ops(vm_ops)?;
            &compiled_owned
        };
        SlotCompiledQuery::from_compiled(compiled, &|name| self.lookup_var(name))
    }

    fn compile_adt_op(&mut self, dst: u16, inv: &AdtOpInvocation) -> Option<()> {
        let query = self.compile_slot_query(&inv.vm_ops)?;
        let return_is_unit = matches!(
            &inv.result_type,
            TypeDescriptor::Tuple { types } if types.is_empty()
        );
        let result_plan = if return_is_unit {
            None
        } else {
            FabPlan::compile(&inv.result_type)
        };
        let query_idx = u16::try_from(self.queries.len()).ok()?;
        self.queries.push(AdtQuerySite {
            query,
            adt: Arc::from(inv.adt.as_str()),
            operation: Arc::from(inv.operation.as_str()),
            return_is_unit,
            result_plan,
            result_type: inv.result_type.clone(),
        });
        self.code.push(Inst::AdtOp { dst, query_idx });
        Some(())
    }

    fn compile_emit(
        &mut self,
        dst: u16,
        event_version: u32,
        event_tag: u32,
        payload_length: u32,
        payload: &Expression,
        vm_ops: &[VmInstr],
    ) -> Option<()> {
        let payload_slot = self.compile_expr_val(payload)?;
        let query = self.compile_slot_query(vm_ops)?;
        let emit_idx = u16::try_from(self.emits.len()).ok()?;
        self.emits.push(EmitSite {
            query,
            event_version,
            event_tag,
            payload_length,
        });
        self.code.push(Inst::Emit {
            dst,
            emit_idx,
            payload: payload_slot,
        });
        Some(())
    }

    fn compile_call(
        &mut self,
        dst: u16,
        function: &str,
        function_uniq: Option<u64>,
        arguments: &[Expression],
    ) -> Option<()> {
        let mut arg_slots = Vec::with_capacity(arguments.len());
        for arg in arguments {
            arg_slots.push(self.compile_expr_val(arg)?);
        }
        let (arg_start, arg_len) = self.push_arg_list(&arg_slots)?;

        // 1. Contract witnesses[]
        if let Some(witness_idx) = self.index.witness_index(self.ir, function) {
            let witness_idx = u32::try_from(witness_idx).ok()?;
            self.code.push(Inst::CallWitness {
                dst,
                witness_idx,
                arg_start,
                arg_len,
            });
            return Some(());
        }

        // 2. Natives[]
        if let Some(site) = self.resolve_native_site(function, function_uniq) {
            let native_site_idx = u16::try_from(self.native_sites.len()).ok()?;
            self.native_sites.push(site);
            self.code.push(Inst::CallNative {
                dst,
                native_site_idx,
                arg_start,
                arg_len,
            });
            return Some(());
        }

        // 3. Internal circuits[]
        if let Some(circuit_idx) =
            self.resolve_circuit_idx(function, function_uniq, arguments.len())
        {
            let circuit_idx = u32::try_from(circuit_idx).ok()?;
            self.code.push(Inst::CallCircuit {
                dst,
                circuit_idx,
                arg_start,
                arg_len,
            });
            return Some(());
        }

        None
    }

    fn resolve_native_site(
        &self,
        function: &str,
        function_uniq: Option<u64>,
    ) -> Option<NativeCallSite> {
        if let Some(uniq) = function_uniq {
            if let Some(idx) = self.index.native_index_by_uniq(self.ir, uniq) {
                if self.ir.natives[idx].name == function {
                    return Some(make_resolved_native_site(self.ir, idx, function));
                }
            }
        }
        let indices = self.index.native_indices_by_name(self.ir, function)?;
        if indices.len() == 1 {
            return Some(make_resolved_native_site(self.ir, indices[0], function));
        }
        Some(NativeCallSite::Overloaded {
            name: Arc::from(function),
            candidates: indices.into(),
        })
    }

    fn resolve_circuit_idx(
        &self,
        function: &str,
        function_uniq: Option<u64>,
        arity: usize,
    ) -> Option<usize> {
        if let Some(uniq) = function_uniq {
            if let Some(idx) = self.index.circuit_index_by_uniq(self.ir, uniq) {
                if self.ir.circuits[idx].name == function {
                    return Some(idx);
                }
            }
            return None;
        }
        let indices = self.index.circuit_indices_by_name(self.ir, function)?;
        if indices.len() == 1 {
            return Some(indices[0]);
        }
        let mut by_arity = indices
            .iter()
            .copied()
            .filter(|&i| self.ir.circuits[i].arguments.len() == arity);
        if let (Some(only), None) = (by_arity.next(), by_arity.next()) {
            Some(only)
        } else {
            indices.first().copied()
        }
    }

    fn compile_map_arg_slots(&mut self, arguments: &[Value]) -> Option<Vec<u16>> {
        let mut arr_slots = Vec::with_capacity(arguments.len());
        for arg in arguments {
            let obj = arg.as_object()?;
            let value_v = obj.get("value")?;
            let value_expr: Expression = decode_value_as(value_v).ok()?;
            let slot = self.compile_expr_val(&value_expr)?;
            self.code.push(Inst::CheckIterable { src: slot });
            arr_slots.push(slot);
        }
        Some(arr_slots)
    }

    #[allow(clippy::too_many_lines)]
    fn compile_fold(
        &mut self,
        dst: u16,
        length: &moonproof_runtime_ir::ir::IntLit,
        function: &Value,
        initial: &Value,
        arguments: &[Value],
    ) -> Option<()> {
        let len = length.as_u32()?;
        let init_v = initial.as_object()?.get("value")?;
        let init_expr: Expression = decode_value_as(init_v).ok()?;
        self.compile_expr_into(&init_expr, dst)?;
        let arr_slots = self.compile_map_arg_slots(arguments)?;
        if len == 0 {
            return Some(());
        }

        let fn_obj = function.as_object()?;
        let kind = fn_obj.get("kind")?.as_str()?;
        let idx_slot = self.alloc_slot()?;
        self.code.push(Inst::LoadZeroInt { dst: idx_slot });
        let mut elem_slots = Vec::with_capacity(arr_slots.len());
        for _ in 0..arr_slots.len() {
            elem_slots.push(self.alloc_slot()?);
        }

        match kind {
            "fref" => {
                let name = fn_obj.get("name")?.as_str()?;
                let circuit_idx =
                    u32::try_from(self.index.first_circuit_index(self.ir, name)?).ok()?;
                let loop_head = self.current_pc()?;
                let jmp_exit = self.code.len();
                self.code.push(Inst::JumpIfGeU32 {
                    idx: idx_slot,
                    limit: len,
                    target: 0,
                });
                for (&elem, &arr) in elem_slots.iter().zip(&arr_slots) {
                    self.code.push(Inst::IterElem {
                        dst: elem,
                        src: arr,
                        idx: idx_slot,
                        expected_len: len,
                        is_map: false,
                    });
                }
                let mut call_args = Vec::with_capacity(1 + elem_slots.len());
                call_args.push(dst);
                call_args.extend_from_slice(&elem_slots);
                let (arg_start, arg_len) = self.push_arg_list(&call_args)?;
                self.code.push(Inst::CallCircuit {
                    dst,
                    circuit_idx,
                    arg_start,
                    arg_len,
                });
                self.code.push(Inst::IncInt { slot: idx_slot });
                self.code.push(Inst::Jump { target: loop_head });
                let exit_pc = self.current_pc()?;
                self.patch_jump(jmp_exit, exit_pc);
                Some(())
            }
            "lambda" => {
                let arg_defs = fn_obj.get("arguments")?.as_array()?;
                if arg_defs.len() != 1 + arr_slots.len() {
                    return None;
                }
                let mut arg_names = Vec::with_capacity(arg_defs.len());
                for def in arg_defs {
                    arg_names.push(def.get("name")?.as_str()?.to_owned());
                }
                let body: Statement = decode_value_as(fn_obj.get("body")?).ok()?;

                let lambda_acc_slot = self.alloc_slot()?;
                let loop_head = self.current_pc()?;
                let jmp_exit = self.code.len();
                self.code.push(Inst::JumpIfGeU32 {
                    idx: idx_slot,
                    limit: len,
                    target: 0,
                });
                self.code.push(Inst::Move {
                    dst: lambda_acc_slot,
                    src: dst,
                });
                for (&elem, &arr) in elem_slots.iter().zip(&arr_slots) {
                    self.code.push(Inst::IterElem {
                        dst: elem,
                        src: arr,
                        idx: idx_slot,
                        expected_len: len,
                        is_map: false,
                    });
                }

                let mut lambda_args =
                    FxHashMap::with_capacity_and_hasher(arg_names.len(), FxBuildHasher);
                lambda_args.insert(arg_names[0].clone(), lambda_acc_slot);
                for (name, &elem) in arg_names[1..].iter().zip(&elem_slots) {
                    lambda_args.insert(name.clone(), elem);
                }

                let saved_args = std::mem::replace(&mut self.arg_slots, lambda_args);
                let saved_locals = std::mem::take(&mut self.local_slots);
                let saved_mut = self.has_mutation;
                self.has_mutation = stmt_has_mutation(&body);

                let compiled = self.compile_stmt(&body, Some(dst));

                self.arg_slots = saved_args;
                self.local_slots = saved_locals;
                self.has_mutation = saved_mut;
                compiled?;

                self.code.push(Inst::IncInt { slot: idx_slot });
                self.code.push(Inst::Jump { target: loop_head });
                let exit_pc = self.current_pc()?;
                self.patch_jump(jmp_exit, exit_pc);
                Some(())
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_lines)]
    fn compile_map(
        &mut self,
        dst: u16,
        length: &moonproof_runtime_ir::ir::IntLit,
        function: &Value,
        arguments: &[Value],
    ) -> Option<()> {
        let len = length.as_u32()?;
        let arr_slots = self.compile_map_arg_slots(arguments)?;
        self.code.push(Inst::BuilderNew { cap: len });
        if len == 0 {
            self.code.push(Inst::BuilderFinish { dst });
            return Some(());
        }

        let fn_obj = function.as_object()?;
        let kind = fn_obj.get("kind")?.as_str()?;
        let idx_slot = self.alloc_slot()?;
        self.code.push(Inst::LoadZeroInt { dst: idx_slot });
        let mut elem_slots = Vec::with_capacity(arr_slots.len());
        for _ in 0..arr_slots.len() {
            elem_slots.push(self.alloc_slot()?);
        }
        let res_slot = self.alloc_slot()?;

        match kind {
            "fref" => {
                let name = fn_obj.get("name")?.as_str()?;
                let circuit_idx =
                    u32::try_from(self.index.first_circuit_index(self.ir, name)?).ok()?;
                let loop_head = self.current_pc()?;
                let jmp_exit = self.code.len();
                self.code.push(Inst::JumpIfGeU32 {
                    idx: idx_slot,
                    limit: len,
                    target: 0,
                });
                for (&elem, &arr) in elem_slots.iter().zip(&arr_slots) {
                    self.code.push(Inst::IterElem {
                        dst: elem,
                        src: arr,
                        idx: idx_slot,
                        expected_len: len,
                        is_map: true,
                    });
                }
                let (arg_start, arg_len) = self.push_arg_list(&elem_slots)?;
                self.code.push(Inst::CallCircuit {
                    dst: res_slot,
                    circuit_idx,
                    arg_start,
                    arg_len,
                });
                self.code.push(Inst::BuilderPush { src: res_slot });
                self.code.push(Inst::IncInt { slot: idx_slot });
                self.code.push(Inst::Jump { target: loop_head });
                let exit_pc = self.current_pc()?;
                self.patch_jump(jmp_exit, exit_pc);
                self.code.push(Inst::BuilderFinish { dst });
                Some(())
            }
            "lambda" => {
                let arg_defs = fn_obj.get("arguments")?.as_array()?;
                if arg_defs.len() != arr_slots.len() {
                    return None;
                }
                let mut arg_names = Vec::with_capacity(arg_defs.len());
                for def in arg_defs {
                    arg_names.push(def.get("name")?.as_str()?.to_owned());
                }
                let body: Statement = decode_value_as(fn_obj.get("body")?).ok()?;

                let loop_head = self.current_pc()?;
                let jmp_exit = self.code.len();
                self.code.push(Inst::JumpIfGeU32 {
                    idx: idx_slot,
                    limit: len,
                    target: 0,
                });
                for (&elem, &arr) in elem_slots.iter().zip(&arr_slots) {
                    self.code.push(Inst::IterElem {
                        dst: elem,
                        src: arr,
                        idx: idx_slot,
                        expected_len: len,
                        is_map: true,
                    });
                }

                let mut lambda_args =
                    FxHashMap::with_capacity_and_hasher(arg_names.len(), FxBuildHasher);
                for (name, &elem) in arg_names.iter().zip(&elem_slots) {
                    lambda_args.insert(name.clone(), elem);
                }

                let saved_args = std::mem::replace(&mut self.arg_slots, lambda_args);
                let saved_locals = std::mem::take(&mut self.local_slots);
                let saved_mut = self.has_mutation;
                self.has_mutation = stmt_has_mutation(&body);

                let compiled = self.compile_stmt(&body, Some(res_slot));

                self.arg_slots = saved_args;
                self.local_slots = saved_locals;
                self.has_mutation = saved_mut;
                compiled?;

                self.code.push(Inst::BuilderPush { src: res_slot });
                self.code.push(Inst::IncInt { slot: idx_slot });
                self.code.push(Inst::Jump { target: loop_head });
                let exit_pc = self.current_pc()?;
                self.patch_jump(jmp_exit, exit_pc);
                self.code.push(Inst::BuilderFinish { dst });
                Some(())
            }
            _ => None,
        }
    }
}

fn classify_native_kind(
    native_def: &moonproof_runtime_ir::ir::Native,
    function: &str,
) -> (NativeKind, Arc<str>) {
    let resolved = native_def.resolve_intrinsic();
    let intrinsic = if resolved.is_empty() {
        moonproof_runtime_ir::canonical_intrinsic_name(function)
    } else {
        moonproof_runtime_ir::canonical_intrinsic_name(resolved)
    };
    let kind = if intrinsic == "ownPublicKey" {
        NativeKind::OwnPublicKey
    } else if intrinsic == "createZswapOutput" {
        NativeKind::CreateZswapOutput
    } else if intrinsic == "createZswapInput" {
        NativeKind::CreateZswapInput
    } else if native_def.class == "witness" {
        NativeKind::WitnessCallback
    } else {
        match intrinsic {
            "persistentHash" => NativeKind::PersistentHash,
            "transientHash" => NativeKind::TransientHash,
            "transientCommit" => NativeKind::TransientCommit,
            "degradeToTransient" => NativeKind::DegradeToTransient,
            "upgradeFromTransient" => NativeKind::UpgradeFromTransient,
            "persistentCommit" => NativeKind::PersistentCommit,
            "coinCommitment" => NativeKind::CoinCommitment,
            "tokenType" => NativeKind::TokenType,
            "hashToCurve" => NativeKind::HashToCurve,
            "keccak256" => NativeKind::Keccak256,
            "sha512" => NativeKind::Sha512,
            _ => NativeKind::FallbackCircuit,
        }
    };
    (kind, Arc::from(intrinsic))
}

fn make_resolved_native_site(ir: &MoonIr, native_idx: usize, function: &str) -> NativeCallSite {
    let native_def = &ir.natives[native_idx];
    let (kind, intrinsic) = classify_native_kind(native_def, function);
    NativeCallSite::Resolved {
        native_idx,
        kind,
        name: Arc::from(function),
        intrinsic,
    }
}

// ===========================================================================
// Executor
// ===========================================================================

/// Execution state for the flat register-slot bytecode VM.
///
/// Mirrors [`InterpState`] for untraced, non-coverage runs while keeping a
/// single reusable `regs: Vec<VmVal>` stack across all internal helper calls.
pub(crate) struct BytecodeVm<'a> {
    pub(crate) ir: &'a MoonIr,
    pub(crate) index: &'a IrIndex,
    pub(crate) contract_state: ContractState<InMemoryDB>,
    pub(crate) contract_address: ContractAddress,
    pub(crate) private_state: Value,
    pub(crate) public_transcript: Vec<Op<ResultModeGather, InMemoryDB>>,
    pub(crate) private_transcript_outputs: Vec<AlignedValue>,
    pub(crate) popeq_read_results: Vec<AlignedValue>,
    pub(crate) witnesses: Arc<dyn Witnesses>,
    pub(crate) coin_commitments: Vec<(moonproof_ledger::coin_structure::coin::Commitment, u64)>,
    pub(crate) next_zswap_local_state: CompactZswapLocalState,
    pub(crate) emitted_events: Vec<EmittedEvent>,
    pub(crate) tblock: Timestamp,
    pub(crate) caller: Option<ContractAddress>,
    pub(crate) call_tree: Option<&'a mut CallTreeRun>,
    pub(crate) effects: Effects<InMemoryDB>,
    pub(crate) vm_session: Option<VmSession>,
    pub(crate) regs: PooledRegs,
    builders: Vec<Vec<VmVal>>,
    fr_scratch: Vec<Fr>,
}

impl<'a> BytecodeVm<'a> {
    /// Allocate a fresh VM execution context with a reusable register stack.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        ir: &'a MoonIr,
        index: &'a IrIndex,
        contract_state: ContractState<InMemoryDB>,
        contract_address: ContractAddress,
        private_state: Value,
        transcript_cap: usize,
        witnesses: Arc<dyn Witnesses>,
        coin_commitments: Vec<(moonproof_ledger::coin_structure::coin::Commitment, u64)>,
        next_zswap_local_state: CompactZswapLocalState,
        tblock: Timestamp,
        caller: Option<ContractAddress>,
        call_tree: Option<&'a mut CallTreeRun>,
        vm_session: Option<VmSession>,
    ) -> Self {
        Self {
            ir,
            index,
            contract_state,
            contract_address,
            private_state,
            public_transcript: Vec::with_capacity(transcript_cap),
            private_transcript_outputs: Vec::new(),
            popeq_read_results: Vec::new(),
            witnesses,
            coin_commitments,
            next_zswap_local_state,
            emitted_events: Vec::new(),
            tblock,
            caller,
            call_tree,
            effects: empty_effects(),
            vm_session,
            regs: PooledRegs::take(),
            builders: Vec::new(),
            fr_scratch: Vec::new(),
        }
    }

    /// Run a root compiled circuit or constructor with positional `args`.
    /// Leaves `self.regs[0..args.len()]` intact on return so callers can
    /// encode circuit inputs directly without cloning `args`.
    pub(crate) fn run_root(
        &mut self,
        compiled: &CompiledCircuit,
        args: Vec<VmVal>,
    ) -> Result<VmVal> {
        let num_slots = usize::from(compiled.num_slots);
        self.regs.clear();
        self.regs.reserve(num_slots);
        self.regs.extend(args);
        self.regs.resize(num_slots, VmVal::Null);
        self.run_frame(compiled, 0)
    }

    /// Flush the persistent [`VmSession`] back into `contract_state.data` and
    /// `effects`.
    pub(crate) fn sync_vm_session(&mut self) -> Result<()> {
        if let Some(session) = self.vm_session.take() {
            session.sync_into(&mut self.contract_state, &mut self.effects)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn run_frame(&mut self, compiled: &CompiledCircuit, base: usize) -> Result<VmVal> {
        let code = &compiled.code;
        let mut pc: usize = 0;

        loop {
            match code[pc] {
                Inst::LoadConst { dst, const_idx } => {
                    self.regs[base + usize::from(dst)] =
                        compiled.consts[usize::from(const_idx)].clone();
                    pc += 1;
                }
                Inst::LoadNull { dst } => {
                    self.regs[base + usize::from(dst)] = VmVal::Null;
                    pc += 1;
                }
                Inst::LoadBool { dst, val } => {
                    self.regs[base + usize::from(dst)] = VmVal::Bool(val);
                    pc += 1;
                }
                Inst::LoadZeroInt { dst } => {
                    self.regs[base + usize::from(dst)] = VmVal::Int(0);
                    pc += 1;
                }
                Inst::Move { dst, src } => {
                    let val = self.regs[base + usize::from(src)].clone();
                    self.regs[base + usize::from(dst)] = val;
                    pc += 1;
                }
                Inst::AssertBoolMove { dst, src, is_or } => {
                    let b = self.regs[base + usize::from(src)]
                        .as_bool()
                        .ok_or_else(|| {
                            IrDriverError::TypeMismatch(
                                if is_or {
                                    "or rhs not bool"
                                } else {
                                    "and rhs not bool"
                                }
                                .into(),
                            )
                        })?;
                    self.regs[base + usize::from(dst)] = VmVal::Bool(b);
                    pc += 1;
                }
                Inst::Binop {
                    dst,
                    op,
                    field_type,
                    lhs,
                    rhs,
                } => {
                    let l = &self.regs[base + usize::from(lhs)];
                    let r = &self.regs[base + usize::from(rhs)];
                    let out = eval_vm_binop(op, field_type, l, r)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::Eq {
                    dst,
                    eq_idx,
                    lhs,
                    rhs,
                    negate,
                } => {
                    let l = &self.regs[base + usize::from(lhs)];
                    let r = &self.regs[base + usize::from(rhs)];
                    let eq = eval_vm_eq(&compiled.eq_kinds[usize::from(eq_idx)], l, r)?;
                    self.regs[base + usize::from(dst)] = VmVal::Bool(if negate { !eq } else { eq });
                    pc += 1;
                }
                Inst::Not { dst, src } => {
                    let v = &self.regs[base + usize::from(src)];
                    let b = v.as_bool_coerced().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "not on non-bool: {}",
                            v.to_runtime_value()
                        ))
                    })?;
                    self.regs[base + usize::from(dst)] = VmVal::Bool(!b);
                    pc += 1;
                }
                Inst::Jump { target } => {
                    pc = target as usize;
                }
                Inst::JumpIfFalse {
                    cond,
                    target,
                    strict,
                } => {
                    let v = &self.regs[base + usize::from(cond)];
                    let b = if strict {
                        v.as_bool()
                    } else {
                        v.as_bool_coerced()
                    }
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "if cond not bool: {}",
                            v.to_runtime_value()
                        ))
                    })?;
                    if b {
                        pc += 1;
                    } else {
                        pc = target as usize;
                    }
                }
                Inst::JumpIfTrue {
                    cond,
                    target,
                    strict,
                } => {
                    let v = &self.regs[base + usize::from(cond)];
                    let b = if strict {
                        v.as_bool()
                    } else {
                        v.as_bool_coerced()
                    }
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "or lhs not bool: {}",
                            v.to_runtime_value()
                        ))
                    })?;
                    if b {
                        pc = target as usize;
                    } else {
                        pc += 1;
                    }
                }
                Inst::JumpIfGeU32 { idx, limit, target } => {
                    let VmVal::Int(i) = self.regs[base + usize::from(idx)] else {
                        return Err(IrDriverError::InvalidIr("loop index not int".into()));
                    };
                    if i >= i128::from(limit) {
                        pc = target as usize;
                    } else {
                        pc += 1;
                    }
                }
                Inst::IncInt { slot } => {
                    if let VmVal::Int(ref mut i) = self.regs[base + usize::from(slot)] {
                        *i += 1;
                    } else {
                        return Err(IrDriverError::InvalidIr("loop index not int".into()));
                    }
                    pc += 1;
                }
                Inst::CheckIterable { src } => {
                    let v = &self.regs[base + usize::from(src)];
                    if !matches!(v, VmVal::Array(_) | VmVal::Bytes32(_) | VmVal::Bytes(_)) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "map/fold argument value not array: {}",
                            v.to_runtime_value()
                        )));
                    }
                    pc += 1;
                }
                Inst::IterElem {
                    dst,
                    src,
                    idx,
                    expected_len,
                    is_map,
                } => {
                    let VmVal::Int(i) = self.regs[base + usize::from(idx)] else {
                        return Err(IrDriverError::InvalidIr("iter index not int".into()));
                    };
                    let i = usize::try_from(i).unwrap_or(usize::MAX);
                    let elem = match &self.regs[base + usize::from(src)] {
                        VmVal::Array(arr) => arr.get(i).cloned(),
                        VmVal::Bytes32(b) => b.get(i).map(|&byte| VmVal::Int(i128::from(byte))),
                        VmVal::Bytes(b) => b.get(i).map(|&byte| VmVal::Int(i128::from(byte))),
                        other => {
                            return Err(IrDriverError::TypeMismatch(format!(
                                "map/fold argument value not array: {}",
                                other.to_runtime_value()
                            )));
                        }
                    }
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "{} input array shorter than length {expected_len} at index {i}",
                            if is_map { "map" } else { "fold" }
                        ))
                    })?;
                    self.regs[base + usize::from(dst)] = elem;
                    pc += 1;
                }
                Inst::Assert { cond, msg_idx } => {
                    let v = &self.regs[base + usize::from(cond)];
                    let cb = v.as_bool_coerced().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "assert cond not bool: {}",
                            v.to_runtime_value()
                        ))
                    })?;
                    if !cb {
                        return Err(IrDriverError::AssertionFailed(
                            compiled.strings[usize::from(msg_idx)].as_ref().to_owned(),
                        ));
                    }
                    pc += 1;
                }
                Inst::MakeArray {
                    dst,
                    arg_start,
                    arg_len,
                } => {
                    let start = arg_start as usize;
                    let srcs = &compiled.arg_lists[start..start + usize::from(arg_len)];
                    let mut out = Vec::with_capacity(srcs.len());
                    for &s in srcs {
                        out.push(self.regs[base + usize::from(s)].clone());
                    }
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from(out));
                    pc += 1;
                }
                Inst::MakeArraySpread { dst, spread_idx } => {
                    let items = &compiled.spread_lists[usize::from(spread_idx)];
                    let mut out = Vec::with_capacity(items.len());
                    for &(is_spread, s) in items {
                        let v = &self.regs[base + usize::from(s)];
                        if is_spread {
                            let arr = v.as_array().ok_or_else(|| {
                                IrDriverError::TypeMismatch(format!(
                                    "spread item not array: {}",
                                    v.to_runtime_value()
                                ))
                            })?;
                            out.extend(arr.iter().cloned());
                        } else {
                            out.push(v.clone());
                        }
                    }
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from(out));
                    pc += 1;
                }
                Inst::MakeObject {
                    dst,
                    shape_idx,
                    arg_start,
                } => {
                    let shape = &compiled.struct_shapes[usize::from(shape_idx)];
                    let start = arg_start as usize;
                    let srcs = &compiled.arg_lists[start..start + shape.len()];
                    let mut out = Vec::with_capacity(shape.len());
                    for (name, &s) in shape.iter().zip(srcs.iter()) {
                        out.push((Arc::clone(name), self.regs[base + usize::from(s)].clone()));
                    }
                    self.regs[base + usize::from(dst)] = VmVal::Object(Arc::from(out));
                    pc += 1;
                }
                Inst::EltRef {
                    dst,
                    obj,
                    field_idx,
                    name_idx,
                } => {
                    let target = &self.regs[base + usize::from(obj)];
                    let field = compiled.strings[usize::from(name_idx)].as_ref();
                    let hint = (field_idx != NO_FIELD_HINT).then(|| usize::from(field_idx));
                    if target.as_object().is_none() {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "elt-ref on non-object: {}",
                            target.to_runtime_value()
                        )));
                    }
                    let val = target
                        .get_field(field, hint)
                        .ok_or_else(|| {
                            IrDriverError::TypeMismatch(format!(
                                "field '{field}' not in struct {}",
                                target.to_runtime_value()
                            ))
                        })?
                        .clone();
                    self.regs[base + usize::from(dst)] = val;
                    pc += 1;
                }
                Inst::TupleRef { dst, arr, idx } => {
                    let target = &self.regs[base + usize::from(arr)];
                    let slice = target.as_array().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "tuple-ref on non-array: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let i = idx as usize;
                    let val = slice.get(i).cloned().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "tuple-ref index {i} out of bounds (len={})",
                            slice.len()
                        ))
                    })?;
                    self.regs[base + usize::from(dst)] = val;
                    pc += 1;
                }
                Inst::VectorRef { dst, arr, idx } => {
                    let target = &self.regs[base + usize::from(arr)];
                    let slice = target.as_array().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "vector-ref on non-array: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let i = self.regs[base + usize::from(idx)].as_u128_parsed()? as usize;
                    let val = slice.get(i).cloned().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "vector-ref index {i} out of bounds (len={})",
                            slice.len()
                        ))
                    })?;
                    self.regs[base + usize::from(dst)] = val;
                    pc += 1;
                }
                Inst::BytesRef { dst, bytes, idx } => {
                    let target = &self.regs[base + usize::from(bytes)];
                    let slice = target.as_bytes().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "bytes-ref input not bytes: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let i = self.regs[base + usize::from(idx)].as_u128_parsed()? as usize;
                    let byte = *slice.get(i).ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "bytes-ref index {i} out of bounds (len={})",
                            slice.len()
                        ))
                    })?;
                    self.regs[base + usize::from(dst)] = VmVal::Int(i128::from(byte));
                    pc += 1;
                }
                Inst::TupleSlice {
                    dst,
                    arr,
                    start,
                    len,
                } => {
                    let target = &self.regs[base + usize::from(arr)];
                    let slice = target.as_array().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "tuple-slice on non-array: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let s = start as usize;
                    let l = len as usize;
                    if s.checked_add(l).is_none_or(|end| end > slice.len()) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "tuple-slice [{s}..{}] out of bounds (input len={})",
                            s.saturating_add(l),
                            slice.len()
                        )));
                    }
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from(&slice[s..s + l]));
                    pc += 1;
                }
                Inst::VectorSlice {
                    dst,
                    arr,
                    start,
                    len,
                } => {
                    let target = &self.regs[base + usize::from(arr)];
                    let slice = target.as_array().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "vector-slice on non-array: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let s = self.regs[base + usize::from(start)].as_u128_parsed()? as usize;
                    let l = len as usize;
                    if s.checked_add(l).is_none_or(|end| end > slice.len()) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "vector-slice [{s}..{}] out of bounds (input len={})",
                            s.saturating_add(l),
                            slice.len()
                        )));
                    }
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from(&slice[s..s + l]));
                    pc += 1;
                }
                Inst::BytesSlice {
                    dst,
                    bytes,
                    start,
                    len,
                } => {
                    let target = &self.regs[base + usize::from(bytes)];
                    let slice = target.as_bytes().ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "bytes-slice on non-bytes value: {}",
                            target.to_runtime_value()
                        ))
                    })?;
                    let s = self.regs[base + usize::from(start)].as_u128_parsed()? as usize;
                    let l = len as usize;
                    if s.checked_add(l).is_none_or(|end| end > slice.len()) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "bytes-slice [{s}..{}] out of bounds (input len={})",
                            s.saturating_add(l),
                            slice.len()
                        )));
                    }
                    self.regs[base + usize::from(dst)] = VmVal::from_bytes_slice(&slice[s..s + l]);
                    pc += 1;
                }
                Inst::Cast { dst, src, cast_idx } => {
                    let v = &self.regs[base + usize::from(src)];
                    let out = eval_vm_cast(&compiled.casts[usize::from(cast_idx)], v)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::AdtOp { dst, query_idx } => {
                    let site = &compiled.queries[usize::from(query_idx)];
                    let out = self.exec_adt_op(site, base)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::Emit {
                    dst,
                    emit_idx,
                    payload,
                } => {
                    let site = &compiled.emits[usize::from(emit_idx)];
                    self.exec_emit(site, base, payload)?;
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from([] as [VmVal; 0]));
                    pc += 1;
                }
                Inst::CallCircuit {
                    dst,
                    circuit_idx,
                    arg_start,
                    arg_len,
                } => {
                    let start = arg_start as usize;
                    let arg_slots = &compiled.arg_lists[start..start + usize::from(arg_len)];
                    let out = self.exec_call_circuit(circuit_idx as usize, base, arg_slots)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::CallWitness {
                    dst,
                    witness_idx,
                    arg_start,
                    arg_len,
                } => {
                    let start = arg_start as usize;
                    let arg_slots = &compiled.arg_lists[start..start + usize::from(arg_len)];
                    let out = self.exec_call_witness(witness_idx as usize, base, arg_slots)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::CallNative {
                    dst,
                    native_site_idx,
                    arg_start,
                    arg_len,
                } => {
                    let start = arg_start as usize;
                    let arg_slots = &compiled.arg_lists[start..start + usize::from(arg_len)];
                    let site = &compiled.native_sites[usize::from(native_site_idx)];
                    let out = self.exec_call_native(site, base, arg_slots)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::ContractCall {
                    dst,
                    site_idx,
                    addr,
                    arg_start,
                    arg_len,
                } => {
                    let start = arg_start as usize;
                    let arg_slots = &compiled.arg_lists[start..start + usize::from(arg_len)];
                    let site = &compiled.contract_calls[usize::from(site_idx)];
                    let out = self.exec_contract_call(site, base, addr, arg_slots)?;
                    self.regs[base + usize::from(dst)] = out;
                    pc += 1;
                }
                Inst::BuilderNew { cap } => {
                    self.builders.push(Vec::with_capacity(cap as usize));
                    pc += 1;
                }
                Inst::BuilderPush { src } => {
                    let val = self.regs[base + usize::from(src)].clone();
                    self.builders
                        .last_mut()
                        .expect("BuilderPush without BuilderNew")
                        .push(val);
                    pc += 1;
                }
                Inst::BuilderFinish { dst } => {
                    let vec = self
                        .builders
                        .pop()
                        .expect("BuilderFinish without BuilderNew");
                    self.regs[base + usize::from(dst)] = VmVal::Array(Arc::from(vec));
                    pc += 1;
                }
                Inst::Return { src } => {
                    return Ok(std::mem::replace(
                        &mut self.regs[base + usize::from(src)],
                        VmVal::Null,
                    ));
                }
            }
        }
    }

    fn run_ops_slice(
        &mut self,
        ops: &[Op<ResultModeGather, InMemoryDB>],
        flags: QueryFlags,
        err_context: impl FnOnce() -> String,
    ) -> Result<Vec<GatherEvent<InMemoryDB>>> {
        let mut session = self.vm_session.take().unwrap_or_else(|| {
            VmSession::from_state_and_effects(&self.contract_state, &self.effects)
        });
        if flags.reads_context {
            session.ensure_context(
                &self.contract_state,
                self.contract_address,
                self.tblock,
                &self.coin_commitments,
                self.caller,
            );
        }
        let result = session.run_ops(ops, flags, err_context);
        self.vm_session = Some(session);
        result
    }

    fn exec_adt_op(&mut self, site: &AdtQuerySite, base: usize) -> Result<VmVal> {
        let flags = site.query.flags;
        let events = match &site.query.body {
            SlotQueryBody::Static(ops) => {
                let ev = self.run_ops_slice(ops, flags, || {
                    format!("{}.{} VM exec", site.adt, site.operation)
                })?;
                self.public_transcript.extend_from_slice(ops);
                ev
            }
            SlotQueryBody::Dynamic(slot_ops) => {
                let ops = SlotCompiledQuery::materialize_dynamic(slot_ops, &self.regs[base..])?;
                let ev = self.run_ops_slice(&ops, flags, || {
                    format!("{}.{} VM exec", site.adt, site.operation)
                })?;
                self.public_transcript.extend(ops);
                ev
            }
        };

        let reads_start = self.popeq_read_results.len();
        for event in events {
            if let GatherEvent::Read(av) = event {
                self.popeq_read_results.push(av);
            }
        }

        if site.return_is_unit {
            return Ok(VmVal::Null);
        }
        if self.popeq_read_results.len() == reads_start {
            return Err(IrDriverError::VmOp(format!(
                "{}.{} declared a non-unit return-type {:?} but produced no popeq read",
                site.adt, site.operation, site.result_type
            )));
        }
        let av = self
            .popeq_read_results
            .last()
            .expect("len > reads_start guarantees at least one read");
        if let Some(plan) = &site.result_plan {
            plan.decode_to_vm_val(av)
        } else {
            let decoded = decode_aligned_value_full(&site.result_type, av)?;
            Ok(VmVal::from_owned_runtime_value(decoded))
        }
    }

    fn exec_emit(&mut self, site: &EmitSite, base: usize, payload_slot: u16) -> Result<()> {
        let payload_val = &self.regs[base + usize::from(payload_slot)];
        let encoded_len = if let Ok(_n) = payload_val.as_u256("emit payload") {
            32usize
        } else if let Some(b) = payload_val.as_bytes() {
            b.len()
        } else {
            return Err(IrDriverError::TypeMismatch(format!(
                "emit payload is neither bytes nor numeric: {}",
                payload_val.to_runtime_value()
            )));
        };
        let n = site.payload_length as usize;
        if encoded_len < n {
            return Err(IrDriverError::TypeMismatch(format!(
                "emit payload is {encoded_len} bytes, declared {n}"
            )));
        }
        let flags = site.query.flags;
        let events = match &site.query.body {
            SlotQueryBody::Static(ops) => {
                let ev = self.run_ops_slice(ops, flags, || {
                    format!(
                        "emit (version {}, tag {}) vm-ops failed",
                        site.event_version, site.event_tag
                    )
                })?;
                self.public_transcript.extend_from_slice(ops);
                ev
            }
            SlotQueryBody::Dynamic(slot_ops) => {
                let ops = SlotCompiledQuery::materialize_dynamic(slot_ops, &self.regs[base..])?;
                let ev = self.run_ops_slice(&ops, flags, || {
                    format!(
                        "emit (version {}, tag {}) vm-ops failed",
                        site.event_version, site.event_tag
                    )
                })?;
                self.public_transcript.extend(ops);
                ev
            }
        };
        for ev in events {
            if let GatherEvent::Log(item) = ev {
                self.emitted_events.push(EmittedEvent {
                    contract_address: self.contract_address,
                    version: site.event_version,
                    tag: site.event_tag,
                    value: moonproof_ledger::log_item_state(&item).clone(),
                });
            }
        }
        Ok(())
    }

    fn exec_call_circuit(
        &mut self,
        circuit_idx: usize,
        base: usize,
        arg_slots: &[u16],
    ) -> Result<VmVal> {
        let circuit = &self.ir.circuits[circuit_idx];
        if arg_slots.len() != circuit.arguments.len() {
            return Err(IrDriverError::ArgCount {
                context: format!("circuit call '{}'", circuit.name),
                expected: circuit.arguments.len(),
                got: arg_slots.len(),
            });
        }
        if let Some(callee) = self.index.compiled_circuit(self.ir, circuit_idx) {
            let new_base = self.regs.len();
            let slots = usize::from(callee.num_slots);
            self.regs.reserve(slots);
            for &s in arg_slots {
                let v = self.regs[base + usize::from(s)].clone();
                self.regs.push(v);
            }
            self.regs.resize(new_base + slots, VmVal::Null);
            let res = self.run_frame(callee, new_base);
            self.regs.truncate(new_base);
            return res;
        }

        // Rare fallback: execute uncompilable callee via AST interpreter while
        // sharing the exact same VM session and mutable buffers.
        let mut callee_args =
            VarMap::with_capacity_and_hasher(circuit.arguments.len(), FxBuildHasher);
        for (def, &s) in circuit.arguments.iter().zip(arg_slots.iter()) {
            callee_args.insert(
                def.name.clone(),
                self.regs[base + usize::from(s)].to_runtime_value(),
            );
        }
        let val =
            self.with_interp_state(callee_args, |state| run_statement(state, &circuit.body))?;
        Ok(VmVal::from_owned_runtime_value(val))
    }

    fn exec_call_witness(
        &mut self,
        witness_idx: usize,
        base: usize,
        arg_slots: &[u16],
    ) -> Result<VmVal> {
        let witness_def = &self.ir.witnesses[witness_idx];
        let result_plan = self
            .index
            .witness_result_plan_by_index(self.ir, witness_idx);
        let arg_values: Vec<Value> = if arg_slots.is_empty() {
            Vec::new()
        } else {
            arg_slots
                .iter()
                .map(|&s| self.regs[base + usize::from(s)].to_runtime_value())
                .collect()
        };
        let args_json = Value::Array(arg_values.clone());
        let result = self
            .witnesses
            .invoke(&witness_def.name, &args_json, &self.private_state)?;
        let observed_av = if let Some(plan) = result_plan {
            plan.encode(&result.observed)?
        } else {
            encode_literal(&witness_def.result_type, &result.observed)?
        };
        self.private_transcript_outputs.push(observed_av);
        self.private_state = result.next_private_state;
        bridge_zswap_kernel_witness_local(
            &mut self.next_zswap_local_state,
            &witness_def.name,
            &witness_def.arguments,
            &arg_values,
        )?;
        Ok(VmVal::from_owned_runtime_value(result.observed))
    }

    fn exec_call_native(
        &mut self,
        site: &NativeCallSite,
        base: usize,
        arg_slots: &[u16],
    ) -> Result<VmVal> {
        let (native_idx, kind, name, intrinsic) = match site {
            NativeCallSite::Resolved {
                native_idx,
                kind,
                name,
                intrinsic,
            } => (*native_idx, *kind, name.as_ref(), intrinsic.as_ref()),
            NativeCallSite::Overloaded { name, candidates } => {
                let chosen = candidates
                    .iter()
                    .copied()
                    .find(|&idx| {
                        let cand = &self.ir.natives[idx];
                        if cand.arguments.len() != arg_slots.len() {
                            return false;
                        }
                        let plans = self.index.native_plans(self.ir, cand);
                        cand.arguments.iter().zip(arg_slots.iter()).enumerate().all(
                            |(i, (arg_def, &s))| {
                                let v = &self.regs[base + usize::from(s)];
                                encode_vm_native_arg(plans, &arg_def.arg_type, v, i).is_ok()
                            },
                        )
                    })
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "no native '{name}' matches {} runtime arg(s); \
                             {} candidates rejected on encode",
                            arg_slots.len(),
                            candidates.len()
                        ))
                    })?;
                let (k, intr) = classify_native_kind(&self.ir.natives[chosen], name);
                return self.exec_resolved_native(chosen, k, name, &intr, base, arg_slots);
            }
        };
        self.exec_resolved_native(native_idx, kind, name, intrinsic, base, arg_slots)
    }

    #[allow(clippy::too_many_lines)]
    fn exec_resolved_native(
        &mut self,
        native_idx: usize,
        kind: NativeKind,
        name: &str,
        intrinsic: &str,
        base: usize,
        arg_slots: &[u16],
    ) -> Result<VmVal> {
        let native_def = &self.ir.natives[native_idx];
        let plans = self.index.native_plans(self.ir, native_def);
        let result_plan = plans.and_then(|p| p.result.as_ref());

        match kind {
            NativeKind::OwnPublicKey => {
                let observed = VmVal::Object(Arc::from([(
                    Arc::from("bytes"),
                    VmVal::Bytes32(self.next_zswap_local_state.coin_public_key.0),
                )]));
                let observed_av = if let Some(plan) = result_plan {
                    plan.encode_vm_val(&observed)?
                } else {
                    encode_literal(&native_def.result_type, &observed.to_runtime_value())?
                };
                self.private_transcript_outputs.push(observed_av);
                Ok(observed)
            }
            NativeKind::CreateZswapOutput | NativeKind::CreateZswapInput => {
                let observed = VmVal::Array(Arc::from([] as [VmVal; 0]));
                let observed_av = if let Some(plan) = result_plan {
                    plan.encode_vm_val(&observed)?
                } else {
                    encode_literal(&native_def.result_type, &Value::Array(Vec::new()))?
                };
                self.private_transcript_outputs.push(observed_av);
                let arg_values: Vec<Value> = arg_slots
                    .iter()
                    .map(|&s| self.regs[base + usize::from(s)].to_runtime_value())
                    .collect();
                bridge_zswap_kernel_witness_local(
                    &mut self.next_zswap_local_state,
                    intrinsic,
                    &native_def.arguments,
                    &arg_values,
                )?;
                Ok(observed)
            }
            NativeKind::WitnessCallback => {
                let arg_values: Vec<Value> = arg_slots
                    .iter()
                    .map(|&s| self.regs[base + usize::from(s)].to_runtime_value())
                    .collect();
                let args_json = Value::Array(arg_values.clone());
                let result = self
                    .witnesses
                    .invoke(name, &args_json, &self.private_state)?;
                let observed_av = if let Some(plan) = result_plan {
                    plan.encode(&result.observed)?
                } else {
                    encode_literal(&native_def.result_type, &result.observed)?
                };
                self.private_transcript_outputs.push(observed_av);
                self.private_state = result.next_private_state;
                bridge_zswap_kernel_witness_local(
                    &mut self.next_zswap_local_state,
                    name,
                    &native_def.arguments,
                    &arg_values,
                )?;
                Ok(VmVal::from_owned_runtime_value(result.observed))
            }
            NativeKind::PersistentHash => {
                use moonproof_ledger::base_crypto::hash::PersistentHashWriter;
                use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
                use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: "persistentHash".into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let mut hasher = PersistentHashWriter::default();
                ValueReprAlignedValue(av).binary_repr(&mut hasher);
                let HashOutput(bytes) = hasher.finalize();
                Ok(VmVal::Bytes32(bytes))
            }
            NativeKind::TransientHash => {
                use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
                use moonproof_ledger::transient_crypto::repr::FieldRepr;
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: "transientHash".into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let fr = if let Some(plan) =
                    plans.and_then(|p| p.args.first()).and_then(Option::as_ref)
                {
                    self.fr_scratch.clear();
                    if let Some(res) = plan.try_encode_vm_val_frs(
                        &self.regs[base + usize::from(arg_slots[0])],
                        &mut self.fr_scratch,
                    ) {
                        res?;
                        moonproof_ledger::transient_crypto::hash::transient_hash(&self.fr_scratch)
                    } else {
                        let av =
                            plan.encode_vm_val(&self.regs[base + usize::from(arg_slots[0])])?;
                        let repr = ValueReprAlignedValue(av).field_vec();
                        moonproof_ledger::transient_crypto::hash::transient_hash(&repr)
                    }
                } else {
                    let av = encode_vm_native_arg(
                        plans,
                        &native_def.arguments[0].arg_type,
                        &self.regs[base + usize::from(arg_slots[0])],
                        0,
                    )?;
                    let repr = ValueReprAlignedValue(av).field_vec();
                    moonproof_ledger::transient_crypto::hash::transient_hash(&repr)
                };
                Ok(VmVal::from_bytes_vec(fr.as_le_bytes()))
            }
            NativeKind::TransientCommit => {
                use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
                use moonproof_ledger::transient_crypto::repr::FieldRepr;
                if arg_slots.len() != 2 || native_def.arguments.len() != 2 {
                    return Err(IrDriverError::ArgCount {
                        context: "transientCommit".into(),
                        expected: 2,
                        got: arg_slots.len(),
                    });
                }
                let value_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let opening_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[1].arg_type,
                    &self.regs[base + usize::from(arg_slots[1])],
                    1,
                )?;
                let opening_atom = opening_av.value.0.first().ok_or_else(|| {
                    IrDriverError::TypeMismatch("transientCommit opening AlignedValue empty".into())
                })?;
                let mut opening_buf = [0u8; 32];
                let n = opening_atom.0.len().min(32);
                opening_buf[..n].copy_from_slice(&opening_atom.0[..n]);
                let opening_fr = Fr::from_le_bytes(&opening_buf).ok_or_else(|| {
                    IrDriverError::TypeMismatch("transientCommit opening not a valid Fr".into())
                })?;
                let mut preimage = vec![opening_fr];
                ValueReprAlignedValue(value_av).field_repr(&mut preimage);
                let fr = moonproof_ledger::transient_crypto::hash::transient_hash(&preimage);
                Ok(VmVal::from_bytes_vec(fr.as_le_bytes()))
            }
            NativeKind::DegradeToTransient => {
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: "degradeToTransient".into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let arg0 = &self.regs[base + usize::from(arg_slots[0])];
                let arr = if let VmVal::Bytes32(b) = arg0 {
                    if is_bytes32_descriptor(&native_def.arguments[0].arg_type) {
                        *b
                    } else {
                        extract_32_from_av(
                            &encode_vm_native_arg(
                                plans,
                                &native_def.arguments[0].arg_type,
                                arg0,
                                0,
                            )?,
                            "degradeToTransient",
                        )?
                    }
                } else {
                    extract_32_from_av(
                        &encode_vm_native_arg(plans, &native_def.arguments[0].arg_type, arg0, 0)?,
                        "degradeToTransient",
                    )?
                };
                let fr =
                    moonproof_ledger::transient_crypto::hash::degrade_to_transient(HashOutput(arr));
                Ok(VmVal::from_bytes_vec(fr.as_le_bytes()))
            }
            NativeKind::UpgradeFromTransient => {
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: "upgradeFromTransient".into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let arg0 = &self.regs[base + usize::from(arg_slots[0])];
                let bytes = arg0.as_bytes().ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!(
                        "upgradeFromTransient input not bytes: {}",
                        arg0.to_runtime_value()
                    ))
                })?;
                let fr = Fr::from_le_bytes(bytes).ok_or_else(|| {
                    IrDriverError::TypeMismatch("upgradeFromTransient: input not a valid Fr".into())
                })?;
                let HashOutput(out) =
                    moonproof_ledger::transient_crypto::hash::upgrade_from_transient(fr);
                Ok(VmVal::Bytes32(out))
            }
            NativeKind::PersistentCommit => {
                use moonproof_ledger::base_crypto::hash::persistent_commit;
                use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
                if arg_slots.len() != 2 || native_def.arguments.len() != 2 {
                    return Err(IrDriverError::ArgCount {
                        context: "persistentCommit".into(),
                        expected: 2,
                        got: arg_slots.len(),
                    });
                }
                let value_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let opening_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[1].arg_type,
                    &self.regs[base + usize::from(arg_slots[1])],
                    1,
                )?;
                let opening_atom = opening_av.value.0.first().ok_or_else(|| {
                    IrDriverError::TypeMismatch(
                        "persistentCommit opening AlignedValue is empty".into(),
                    )
                })?;
                if opening_atom.0.len() > 32 {
                    return Err(IrDriverError::TypeMismatch(format!(
                        "persistentCommit opening must be ≤32 bytes, got {}",
                        opening_atom.0.len()
                    )));
                }
                let mut opening_arr = [0u8; 32];
                opening_arr[..opening_atom.0.len()].copy_from_slice(&opening_atom.0);
                let HashOutput(bytes) =
                    persistent_commit(&ValueReprAlignedValue(value_av), HashOutput(opening_arr));
                Ok(VmVal::Bytes32(bytes))
            }
            NativeKind::CoinCommitment => {
                if arg_slots.len() != 2 || native_def.arguments.len() != 2 {
                    return Err(IrDriverError::ArgCount {
                        context: "coinCommitment".into(),
                        expected: 2,
                        got: arg_slots.len(),
                    });
                }
                let coin_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let recipient_av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[1].arg_type,
                    &self.regs[base + usize::from(arg_slots[1])],
                    1,
                )?;
                let coin: moonproof_ledger::coin_structure::coin::Info =
                    moonproof_ledger::coin_structure::coin::Info::try_from(&**AsRef::<
                        moonproof_ledger::base_crypto::fab::Value,
                    >::as_ref(
                        &coin_av
                    ))
                    .map_err(|e| {
                        IrDriverError::TypeMismatch(format!(
                            "coinCommitment coin → CoinInfo: {e:?}"
                        ))
                    })?;
                let recipient: moonproof_ledger::coin_structure::transfer::Recipient =
                    moonproof_ledger::coin_structure::transfer::Recipient::try_from(&**AsRef::<
                        moonproof_ledger::base_crypto::fab::Value,
                    >::as_ref(
                        &recipient_av,
                    ))
                    .map_err(|e| {
                        IrDriverError::TypeMismatch(format!(
                            "coinCommitment recipient → Recipient: {e:?}"
                        ))
                    })?;
                let HashOutput(bytes) = coin.commitment(&recipient).0;
                Ok(VmVal::Bytes32(bytes))
            }
            NativeKind::TokenType => {
                if arg_slots.len() != 2 || native_def.arguments.len() != 2 {
                    return Err(IrDriverError::ArgCount {
                        context: "tokenType".into(),
                        expected: 2,
                        got: arg_slots.len(),
                    });
                }
                let domain_arr = extract_32_from_av(
                    &encode_vm_native_arg(
                        plans,
                        &native_def.arguments[0].arg_type,
                        &self.regs[base + usize::from(arg_slots[0])],
                        0,
                    )?,
                    "tokenType domain_sep",
                )?;
                let addr_arr = extract_32_from_av(
                    &encode_vm_native_arg(
                        plans,
                        &native_def.arguments[1].arg_type,
                        &self.regs[base + usize::from(arg_slots[1])],
                        1,
                    )?,
                    "tokenType contractAddress",
                )?;
                let addr = ContractAddress(HashOutput(addr_arr));
                let moonproof_ledger::coin_structure::coin::ShieldedTokenType(HashOutput(bytes)) =
                    addr.custom_shielded_token_type(HashOutput(domain_arr));
                Ok(VmVal::Bytes32(bytes))
            }
            NativeKind::HashToCurve => {
                use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: "hashToCurve".into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let p = moonproof_ledger::transient_crypto::hash::hash_to_curve(
                    &ValueReprAlignedValue(av),
                );
                let zero = Fr::from(0u64);
                let x = p.x().unwrap_or(zero);
                let y = p.y().unwrap_or(zero);
                Ok(VmVal::Object(Arc::from([
                    (Arc::from("x"), VmVal::from_bytes_vec(x.as_le_bytes())),
                    (Arc::from("y"), VmVal::from_bytes_vec(y.as_le_bytes())),
                ])))
            }
            NativeKind::Keccak256 | NativeKind::Sha512 => {
                if arg_slots.len() != 1 || native_def.arguments.len() != 1 {
                    return Err(IrDriverError::ArgCount {
                        context: intrinsic.into(),
                        expected: 1,
                        got: arg_slots.len(),
                    });
                }
                let av = encode_vm_native_arg(
                    plans,
                    &native_def.arguments[0].arg_type,
                    &self.regs[base + usize::from(arg_slots[0])],
                    0,
                )?;
                let bytes = super::curve::binary_repr(&av)?;
                if matches!(kind, NativeKind::Keccak256) {
                    use sha3::Digest;
                    let digest: [u8; 32] = sha3::Keccak256::digest(&bytes).into();
                    Ok(VmVal::Bytes32(digest))
                } else {
                    use sha2::Digest;
                    Ok(VmVal::Bytes(Arc::from(
                        sha2::Sha512::digest(&bytes).as_slice(),
                    )))
                }
            }
            NativeKind::FallbackCircuit => {
                if !matches!(
                    native_def.class.as_str(),
                    "circuit" | "hash" | "commit" | "crypto" | "curve" | "pure"
                ) {
                    return Err(IrDriverError::unimplemented(format!(
                        "native class '{}' for '{name}'",
                        native_def.class
                    )));
                }
                let arg_values: Vec<Value> = arg_slots
                    .iter()
                    .map(|&s| self.regs[base + usize::from(s)].to_runtime_value())
                    .collect();
                let res = eval_native_circuit(
                    intrinsic,
                    &arg_values,
                    &native_def.arguments,
                    plans,
                    &native_def.result_type,
                )?;
                Ok(VmVal::from_owned_runtime_value(res))
            }
        }
    }

    fn exec_contract_call(
        &mut self,
        site: &ContractCallSite,
        base: usize,
        addr_slot: u16,
        arg_slots: &[u16],
    ) -> Result<VmVal> {
        let addr_val = self.regs[base + usize::from(addr_slot)].to_runtime_value();
        let arg_vals: Vec<Value> = arg_slots
            .iter()
            .map(|&s| self.regs[base + usize::from(s)].to_runtime_value())
            .collect();
        let res = self.with_interp_state(VarMap::default(), |state| {
            eval_contract_call_values(
                state,
                &site.circuit,
                &addr_val,
                &site.address_type,
                arg_vals,
            )
        })?;
        Ok(VmVal::from_owned_runtime_value(res))
    }

    /// Temporarily move shared runtime buffers into an [`InterpState`] for
    /// cross-contract calls or rare uncompiled helper fallbacks, then move
    /// them straight back (even on error).
    fn with_interp_state<T>(
        &mut self,
        args: VarMap,
        f: impl FnOnce(&mut InterpState<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut state = InterpState {
            ir: self.ir,
            index: Some(self.index),
            contract_state: std::mem::replace(&mut self.contract_state, empty_contract_state()),
            contract_address: self.contract_address,
            private_state: std::mem::replace(&mut self.private_state, Value::Null),
            locals: VarMap::default(),
            args,
            public_transcript: std::mem::take(&mut self.public_transcript),
            private_transcript_outputs: std::mem::take(&mut self.private_transcript_outputs),
            popeq_read_results: std::mem::take(&mut self.popeq_read_results),
            witnesses: self.witnesses.clone(),
            coin_commitments: std::mem::take(&mut self.coin_commitments),
            next_zswap_local_state: std::mem::replace(
                &mut self.next_zswap_local_state,
                CompactZswapLocalState::empty(crate::types::CoinPublicKey([0u8; 32])),
            ),
            emitted_events: std::mem::take(&mut self.emitted_events),
            tblock: self.tblock,
            caller: self.caller,
            call_tree: self.call_tree.as_deref_mut(),
            effects: std::mem::replace(&mut self.effects, empty_effects()),
            vm_session: self.vm_session.take(),
            contract_label: String::new(),
            circuit_name: String::new(),
            trace: None,
            trace_level: crate::trace::TraceLevel::Off,
            trace_depth: 0,
            coverage: None,
        };
        let res = f(&mut state);
        self.contract_state = state.contract_state;
        self.private_state = state.private_state;
        self.public_transcript = state.public_transcript;
        self.private_transcript_outputs = state.private_transcript_outputs;
        self.popeq_read_results = state.popeq_read_results;
        self.coin_commitments = state.coin_commitments;
        self.next_zswap_local_state = state.next_zswap_local_state;
        self.emitted_events = state.emitted_events;
        self.effects = state.effects;
        self.vm_session = state.vm_session;
        res
    }
}

#[inline]
fn encode_vm_native_arg(
    plans: Option<&NativeFabPlans>,
    descriptor: &TypeDescriptor,
    value: &VmVal,
    idx: usize,
) -> Result<AlignedValue> {
    if let Some(plan) = plans.and_then(|p| p.args.get(idx)).and_then(Option::as_ref) {
        plan.encode_vm_val(value)
    } else {
        encode_literal(descriptor, &value.to_runtime_value())
    }
}

#[inline]
fn is_bytes32_descriptor(mut td: &TypeDescriptor) -> bool {
    while let TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } = td {
        td = of;
    }
    matches!(td, TypeDescriptor::Bytes { length: 32 })
}

fn extract_32_from_av(av: &AlignedValue, what: &str) -> Result<[u8; 32]> {
    let atom = av
        .value
        .0
        .first()
        .ok_or_else(|| IrDriverError::TypeMismatch(format!("{what} AlignedValue empty")))?;
    let mut arr = [0u8; 32];
    let n = atom.0.len().min(32);
    arr[..n].copy_from_slice(&atom.0[..n]);
    Ok(arr)
}

#[inline]
fn eval_vm_binop(
    op: BinOp,
    field_type: Option<FieldType>,
    left: &VmVal,
    right: &VmVal,
) -> Result<VmVal> {
    if let Some(ft) = field_type {
        return eval_vm_field_binop(ft, op, left, right);
    }
    let (l, r) = match (left, right) {
        (VmVal::Int(a), VmVal::Int(b)) if *a >= 0 && *b >= 0 => {
            ((*a).cast_unsigned(), (*b).cast_unsigned())
        }
        _ => {
            let l = left.as_u128_parsed().map_err(|e| {
                IrDriverError::TypeMismatch(format!(
                    "binop '{}' lhs not u128: {} ({e})",
                    op.as_str(),
                    left.to_runtime_value()
                ))
            })?;
            let r = right.as_u128_parsed().map_err(|e| {
                IrDriverError::TypeMismatch(format!(
                    "binop '{}' rhs not u128: {} ({e})",
                    op.as_str(),
                    right.to_runtime_value()
                ))
            })?;
            (l, r)
        }
    };
    let arith = |out: Option<u128>| -> Result<VmVal> {
        let v = out.ok_or_else(|| {
            IrDriverError::VmOp(format!(
                "binop '{}' overflow: {l} {} {r}",
                op.as_str(),
                op.as_str()
            ))
        })?;
        Ok(VmVal::from_uint(v))
    };
    match op {
        BinOp::Add => arith(l.checked_add(r)),
        BinOp::Sub => arith(l.checked_sub(r)),
        BinOp::Mul => arith(l.checked_mul(r)),
        BinOp::Lt => Ok(VmVal::Bool(l < r)),
        BinOp::Le => Ok(VmVal::Bool(l <= r)),
        BinOp::Gt => Ok(VmVal::Bool(l > r)),
        BinOp::Ge => Ok(VmVal::Bool(l >= r)),
    }
}

fn eval_vm_field_binop(
    field_type: FieldType,
    op: BinOp,
    left: &VmVal,
    right: &VmVal,
) -> Result<VmVal> {
    let l = left.as_u256("field binop lhs")?;
    let r = right.as_u256("field binop rhs")?;
    match super::curve::modulus_of(field_type) {
        None => {
            let to_fr = |n: U256, side: &str| -> Result<Fr> {
                Fr::from_le_bytes(&n.to_le_bytes()).ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!("Field binop {side} out of range: {n}"))
                })
            };
            let lf = to_fr(l, "lhs")?;
            let rf = to_fr(r, "rhs")?;
            let out = match op {
                BinOp::Add => lf + rf,
                BinOp::Sub => lf - rf,
                BinOp::Mul => lf * rf,
                other => {
                    return Err(IrDriverError::unimplemented(format!(
                        "Field binop '{}' (expected +, - or *)",
                        other.as_str()
                    )));
                }
            };
            Ok(VmVal::from_bytes_vec(out.as_le_bytes()))
        }
        Some(modulus) => {
            let out = super::curve::modular_binop(modulus, op.as_str(), l, r)?;
            Ok(VmVal::Bytes32(out.to_le_bytes()))
        }
    }
}

#[inline]
fn eval_vm_eq(kind: &EqKind, left: &VmVal, right: &VmVal) -> Result<bool> {
    match kind {
        EqKind::Untyped => Ok(left.structural_eq(right)),
        EqKind::Bool(plan) => {
            if let (VmVal::Bool(a), VmVal::Bool(b)) = (left, right) {
                return Ok(a == b);
            }
            Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?)
        }
        EqKind::Uint { max, plan } => {
            if let (Ok(l), Ok(r)) = (left.as_u128_parsed(), right.as_u128_parsed()) {
                if l <= *max && r <= *max {
                    return Ok(l == r);
                }
            }
            Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?)
        }
        EqKind::Bytes { length, plan } => {
            let expected = *length as usize;
            if let (Some(a), Some(b)) = (left.as_bytes(), right.as_bytes()) {
                if a.len() == expected && b.len() == expected {
                    return Ok(a == b);
                }
            }
            Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?)
        }
        EqKind::Field(plan) => {
            if let (VmVal::Int(a), VmVal::Int(b)) = (left, right) {
                if *a >= 0 && *b >= 0 {
                    return Ok(a == b);
                }
            }
            if let (Some(lf), Some(rf)) = (left.as_fr_fast(), right.as_fr_fast()) {
                return Ok(lf == rf);
            }
            Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?)
        }
        EqKind::Enum { variants, plan } => {
            if let (VmVal::Str(a), VmVal::Str(b)) = (left, right) {
                if a == b {
                    if let Some(idx) = variants.iter().position(|v| v == a) {
                        if u8::try_from(idx).is_ok() {
                            return Ok(true);
                        }
                    }
                } else if let (Some(ia), Some(ib)) = (
                    variants.iter().position(|v| v == a),
                    variants.iter().position(|v| v == b),
                ) {
                    if u8::try_from(ia).is_ok() && u8::try_from(ib).is_ok() {
                        return Ok(ia == ib);
                    }
                }
            }
            Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?)
        }
        EqKind::Planned(plan) => Ok(plan.encode_vm_val(left)? == plan.encode_vm_val(right)?),
        EqKind::Fallback(ty) => {
            let l_av = encode_literal(ty, &left.to_runtime_value())?;
            let r_av = encode_literal(ty, &right.to_runtime_value())?;
            Ok(l_av == r_av)
        }
    }
}

#[allow(clippy::too_many_lines)]
fn eval_vm_cast(kind: &CastKind, value: &VmVal) -> Result<VmVal> {
    match kind {
        CastKind::DowncastUnsigned { to_bits } => {
            let n = value.as_u128_parsed()?;
            if *to_bits < 128 && n >= (1u128 << *to_bits) {
                return Err(IrDriverError::TypeMismatch(format!(
                    "downcast to {to_bits} bits overflows: {n}"
                )));
            }
            Ok(value.clone())
        }
        CastKind::FieldToBytes {
            length,
            has_field_type,
        } => {
            let n = *length as usize;
            let what = if *has_field_type {
                "field->bytes operand"
            } else {
                "field->bytes"
            };
            let bytes = value.as_u256(what)?.to_le_bytes();
            for (i, &byte) in bytes.iter().enumerate() {
                if i >= n && byte != 0 {
                    return Err(IrDriverError::VmOp(format!(
                        "field->bytes: value 0x{} does not fit in {n} bytes",
                        hex::encode(bytes)
                    )));
                }
            }
            if n == 32 {
                return Ok(VmVal::Bytes32(bytes));
            }
            let mut out = vec![0u8; n];
            let copy_len = bytes.len().min(n);
            out[..copy_len].copy_from_slice(&bytes[..copy_len]);
            Ok(VmVal::Bytes(Arc::from(out)))
        }
        CastKind::CastToField { field_type } => {
            let n = value.as_u256("cast-to-field operand")?;
            let n = super::curve::cast_to_field(*field_type, n)?;
            Ok(VmVal::Bytes32(n.to_le_bytes()))
        }
        CastKind::CastFromField { max } => {
            let n = value.as_u256("cast-from-field operand")?;
            if n > U256::from(*max) {
                return Err(IrDriverError::VmOp(format!(
                    "cast from Field or Uint value to smaller Uint value failed: \
                     {n} is greater than {max}"
                )));
            }
            let le = n.to_le_bytes();
            let small = u128::from_le_bytes(le[..16].try_into().map_err(|_| {
                IrDriverError::TypeMismatch("cast-from-field result slice".to_owned())
            })?);
            Ok(VmVal::from_uint(small))
        }
        CastKind::CastFromBytes { to, length } => eval_vm_cast_from_bytes(to, *length, value),
        CastKind::VectorToBytes { length } => {
            let arr = value.as_array().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "vector->bytes input not array: {}",
                    value.to_runtime_value()
                ))
            })?;
            let n = *length as usize;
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
                    .and_then(|v| u8::try_from(v).ok())
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!(
                            "vector->bytes element not u8: {}",
                            elt.to_runtime_value()
                        ))
                    })?;
                out.push(byte);
            }
            Ok(VmVal::from_bytes_vec(out))
        }
        CastKind::BytesToVector { length } => {
            let bytes = value.as_bytes().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "bytes->vector input not bytes: {}",
                    value.to_runtime_value()
                ))
            })?;
            let n = *length as usize;
            if bytes.len() != n {
                return Err(IrDriverError::TypeMismatch(format!(
                    "bytes->vector expected {n} bytes, got {}",
                    bytes.len()
                )));
            }
            let mut out = Vec::with_capacity(n);
            for &b in bytes {
                out.push(VmVal::Int(i128::from(b)));
            }
            Ok(VmVal::Array(Arc::from(out)))
        }
        CastKind::CastFromEnum { variants, max_uint } => {
            let variant = value.as_str().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "cast-from-enum input not a string: {}",
                    value.to_runtime_value()
                ))
            })?;
            let idx = variants
                .iter()
                .position(|e| e.as_ref() == variant)
                .ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!(
                        "cast-from-enum: variant '{variant}' not in enum {variants:?}"
                    ))
                })?;
            if let Some(max) = *max_uint {
                if (idx as u128) > max {
                    return Err(IrDriverError::TypeMismatch(format!(
                        "cast-from-enum: variant index {idx} exceeds Uint maxval {max}"
                    )));
                }
            }
            Ok(VmVal::Int(i128::from(idx as u64)))
        }
        CastKind::CastToEnum { variants } => {
            let idx = value.as_u128_parsed()? as usize;
            let variant = variants.get(idx).ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "cast-to-enum: tag {idx} out of range for enum (variants={})",
                    variants.len()
                ))
            })?;
            Ok(VmVal::Str(Arc::clone(variant)))
        }
    }
}

fn eval_vm_cast_from_bytes(to: &TypeDescriptor, length: u32, value: &VmVal) -> Result<VmVal> {
    let bytes = value.as_bytes().ok_or_else(|| {
        IrDriverError::TypeMismatch(format!(
            "cast-from-bytes input not bytes: {}",
            value.to_runtime_value()
        ))
    })?;
    let length_u = length as usize;
    if bytes.len() != length_u {
        return Err(IrDriverError::TypeMismatch(format!(
            "cast-from-bytes Bytes<{length_u}> received {} bytes",
            bytes.len()
        )));
    }
    match to {
        TypeDescriptor::Field => {
            if bytes.len() > 32 {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes: value 0x{} exceeds Fr modulus",
                    hex::encode(bytes)
                )));
            }
            let mut buf = [0u8; 32];
            buf[..bytes.len()].copy_from_slice(bytes);
            if Fr::from_le_bytes(&buf).is_none() {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes: value 0x{} exceeds Fr modulus",
                    hex::encode(buf)
                )));
            }
            Ok(VmVal::Bytes32(buf))
        }
        TypeDescriptor::Uint { maxval, .. } => {
            let max = maxval.as_u128().ok_or_else(|| {
                IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes Uint maxval out of u128: {maxval}"
                ))
            })?;
            if bytes.len() > 16 {
                return Err(IrDriverError::unimplemented(format!(
                    "cast-from-bytes Bytes<{}> -> Uint exceeds u128 (would need bignum)",
                    bytes.len()
                )));
            }
            let mut buf = [0u8; 16];
            buf[..bytes.len()].copy_from_slice(bytes);
            let n = u128::from_le_bytes(buf);
            if n > max {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes: value {n} exceeds Uint maxval {max}"
                )));
            }
            Ok(VmVal::from_uint(n))
        }
        TypeDescriptor::Bytes { length: target_len } => {
            if *target_len != length {
                return Err(IrDriverError::TypeMismatch(format!(
                    "cast-from-bytes Bytes<{length}> -> Bytes<{target_len}> width mismatch"
                )));
            }
            Ok(value.clone())
        }
        TypeDescriptor::Secp256k1Point
        | TypeDescriptor::Secp256r1Point
        | TypeDescriptor::Curve25519Point => {
            use moonproof_ledger::foreign_curve::{self as fc, ForeignCurve};
            let curve = match to {
                TypeDescriptor::Secp256k1Point => ForeignCurve::Secp256k1,
                TypeDescriptor::Secp256r1Point => ForeignCurve::Secp256r1,
                _ => ForeignCurve::Curve25519,
            };
            let pt = fc::from_bytes(curve, bytes)
                .map_err(|e| IrDriverError::VmOp(format!("cast-from-bytes to {to:?}: {e}")))?;
            Ok(VmVal::from_owned_runtime_value(
                super::curve::affine_to_value(curve, &pt),
            ))
        }
        other => {
            let modulus = FieldType::of_descriptor(other)
                .and_then(super::curve::modulus_of)
                .ok_or_else(|| {
                    IrDriverError::unimplemented(format!("cast-from-bytes target type {other:?}"))
                })?;
            let m = num_bigint::BigUint::from_bytes_le(&modulus.to_le_bytes());
            let reduced = (num_bigint::BigUint::from_bytes_le(bytes) % m).to_bytes_le();
            let mut buf = [0u8; 32];
            let n = reduced.len().min(32);
            buf[..n].copy_from_slice(&reduced[..n]);
            Ok(VmVal::Bytes32(buf))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::path::PathBuf;
    use std::sync::Arc;

    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
    use moonproof_ledger::onchain_runtime::state::ContractState;
    use moonproof_ledger::storage::db::InMemoryDB;
    use moonproof_runtime_ir::RuntimeValue as Value;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    use crate::cross_contract::{CallTreeOutcome, CalleeContract, CrossContractSession};
    use crate::executable::{CircuitCallContext, ConstructorContext, ExecuteCircuitResult};
    use crate::ir::error::{IrDriverError, Result};
    use crate::ir::witnesses::{WitnessResult, Witnesses};
    use crate::ir_executable::IrExecutable;
    use crate::types::{CoinPublicKey, VerifierKey};
    use crate::zswap_local::CompactZswapLocalState;
    use crate::NoWitnesses;

    fn test_fixtures_contract(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts")
            .join(name)
            .join("contract.mpir")
    }

    fn runtime_ir_fixture(file: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../runtime-ir/tests/fixtures")
            .join(file)
    }

    fn zero_pk() -> CoinPublicKey {
        CoinPublicKey([0u8; 32])
    }

    fn ctor_ctx(ps: Value) -> ConstructorContext {
        ConstructorContext {
            initial_private_state: ps,
            initial_zswap_local_state: CompactZswapLocalState::empty(zero_pk()),
            coin_public_key: zero_pk(),
            signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32]).unwrap(),
            time: Some(Timestamp::from_secs(1_700_000_000)),
        }
    }

    fn call_ctx(addr_byte: u8, state: ContractState<InMemoryDB>, ps: Value) -> CircuitCallContext {
        CircuitCallContext {
            contract_address: ContractAddress(HashOutput([addr_byte; 32])),
            contract_state: state,
            private_state: ps,
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: zero_pk(),
            tblock: Timestamp::from_secs(1_700_000_000),
        }
    }

    fn serialize_state(state: &ContractState<InMemoryDB>) -> Vec<u8> {
        let mut buf = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(state, &mut buf).unwrap();
        buf
    }

    fn assert_all_circuits_compile<W: Witnesses + 'static>(exec: &IrExecutable<W>, label: &str) {
        let ir = exec.ir();
        let index = exec.index();
        assert!(
            index.compiled_constructor(ir).is_some(),
            "{label}: constructor failed to compile to bytecode"
        );
        for (idx, c) in ir.circuits.iter().enumerate() {
            assert!(
                index.compiled_circuit(ir, idx).is_some(),
                "{label}: circuit '{}' (idx {idx}) failed to compile to bytecode",
                c.name
            );
        }
    }

    fn assert_exec_bit_identical(
        label: &str,
        vm: &ExecuteCircuitResult,
        ast: &ExecuteCircuitResult,
    ) {
        assert_eq!(vm.result, ast.result, "{label}: result mismatch");
        assert_eq!(vm.input, ast.input, "{label}: input AlignedValue mismatch");
        assert_eq!(
            vm.output, ast.output,
            "{label}: output AlignedValue mismatch"
        );
        assert_eq!(
            vm.public_transcript, ast.public_transcript,
            "{label}: public_transcript mismatch"
        );
        assert_eq!(
            vm.popeq_read_results, ast.popeq_read_results,
            "{label}: popeq_read_results mismatch"
        );
        assert_eq!(
            vm.private_transcript_outputs, ast.private_transcript_outputs,
            "{label}: private_transcript_outputs mismatch"
        );
        assert_eq!(
            vm.next_private_state, ast.next_private_state,
            "{label}: next_private_state mismatch"
        );
        assert_eq!(
            serialize_state(&vm.next_contract_state),
            serialize_state(&ast.next_contract_state),
            "{label}: final ContractState bytes mismatch"
        );
        assert_eq!(
            vm.emitted_events.len(),
            ast.emitted_events.len(),
            "{label}: emitted_events len mismatch"
        );
        for (i, (a, b)) in vm
            .emitted_events
            .iter()
            .zip(ast.emitted_events.iter())
            .enumerate()
        {
            assert_eq!(
                a.contract_address, b.contract_address,
                "{label}: event[{i}] addr"
            );
            assert_eq!(a.version, b.version, "{label}: event[{i}] version");
            assert_eq!(a.tag, b.tag, "{label}: event[{i}] tag");
            assert_eq!(a.value, b.value, "{label}: event[{i}] value");
        }
        assert_eq!(vm.effects, ast.effects, "{label}: effects mismatch");
    }

    async fn compare_initialize<W: Witnesses + 'static>(
        exec: &IrExecutable<W>,
        label: &str,
        ps: Value,
        args: Value,
    ) -> ContractState<InMemoryDB> {
        let vm = exec
            .initialize(ctor_ctx(ps.clone()), args.clone())
            .await
            .unwrap_or_else(|e| panic!("{label}: bytecode initialize failed: {e}"));
        let ast = exec
            .initialize_ast_only(ctor_ctx(ps), &args)
            .unwrap_or_else(|e| panic!("{label}: AST initialize failed: {e}"));
        assert_eq!(
            serialize_state(&vm.initial_contract_state),
            serialize_state(&ast.initial_contract_state),
            "{label}: constructor ContractState mismatch"
        );
        assert_eq!(
            vm.initial_private_state, ast.initial_private_state,
            "{label}: constructor private_state mismatch"
        );
        vm.initial_contract_state
    }

    async fn compare_circuit<W: Witnesses + 'static>(
        exec: &IrExecutable<W>,
        label: &str,
        circuit: &str,
        state: ContractState<InMemoryDB>,
        ps: Value,
        args: Value,
    ) -> ExecuteCircuitResult {
        let vm = exec
            .execute_circuit(
                circuit,
                call_ctx(0x77, state.clone(), ps.clone()),
                args.clone(),
            )
            .await
            .unwrap_or_else(|e| panic!("{label}.{circuit}: bytecode run failed: {e}"));
        let ast = exec
            .run_circuit_ast_only(circuit, call_ctx(0x77, state, ps), &args, None)
            .unwrap_or_else(|e| panic!("{label}.{circuit}: AST run failed: {e}"));
        assert_exec_bit_identical(&format!("{label}.{circuit}"), &vm, &ast);
        vm
    }

    #[derive(Debug)]
    struct PredicateWitnesses;

    impl Witnesses for PredicateWitnesses {
        fn invoke(&self, name: &str, _args: &Value, ps: &Value) -> Result<WitnessResult> {
            let observed = match name {
                "ageValue" => Value::Int(30),
                "emailVerifiedFlag" => Value::Int(1),
                "kycLevel" => Value::Int(3),
                "personhoodSecret" => Value::Bytes(vec![0x22u8; 32]),
                "residentCountry" | "nationalityCode" => Value::Bytes(vec![0x11u8; 32]),
                "verifierIdHash" => Value::Bytes(vec![0x33u8; 32]),
                "allowedCountryPath" => {
                    let mut inner = BTreeMap::new();
                    inner.insert("leaf".to_string(), Value::Bytes(vec![0x11u8; 32]));
                    let path: Vec<Value> = (0..8)
                        .map(|_| {
                            let mut sibling = BTreeMap::new();
                            sibling.insert("field".to_string(), Value::Bytes(vec![0u8; 32]));
                            let mut step = BTreeMap::new();
                            step.insert("sibling".to_string(), Value::Object(sibling));
                            step.insert("goes_left".to_string(), Value::Bool(false));
                            Value::Object(step)
                        })
                        .collect();
                    inner.insert("path".to_string(), Value::Array(path));
                    Value::Object(inner)
                }
                other => {
                    return Err(IrDriverError::Witness(format!(
                        "unexpected witness '{other}'"
                    )));
                }
            };
            Ok(WitnessResult {
                observed,
                next_private_state: ps.clone(),
            })
        }
    }

    #[tokio::test]
    async fn bytecode_vm_matches_ast_on_predicate_registry() {
        let exec = IrExecutable::from_path(
            test_fixtures_contract("predicate_registry"),
            Arc::new(PredicateWitnesses),
        )
        .expect("predicate_registry loads");
        assert_all_circuits_compile(&exec, "predicate_registry");

        let owner_either = {
            let mut right = BTreeMap::new();
            right.insert("bytes".to_string(), Value::Bytes(vec![0u8; 32]));
            let mut o = BTreeMap::new();
            o.insert("is_left".to_string(), Value::Bool(true));
            o.insert("left".to_string(), Value::Bytes(vec![1u8; 32]));
            o.insert("right".to_string(), Value::Object(right));
            Value::Object(o)
        };

        let state =
            compare_initialize(&exec, "predicate_registry", Value::Null, owner_either).await;

        // isPaused
        compare_circuit(
            &exec,
            "predicate_registry",
            "isPaused",
            state.clone(),
            Value::Null,
            Value::Null,
        )
        .await;

        // attestAgeGte
        let mut age_args = BTreeMap::new();
        age_args.insert("rootHash".to_string(), Value::Bytes(vec![2u8; 32]));
        age_args.insert("threshold".to_string(), Value::Int(21));
        let after_age = compare_circuit(
            &exec,
            "predicate_registry",
            "attestAgeGte",
            state.clone(),
            Value::Null,
            Value::Object(age_args),
        )
        .await;

        // isAttested against updated state
        compare_circuit(
            &exec,
            "predicate_registry",
            "isAttested",
            after_age.next_contract_state,
            Value::Null,
            Value::Bytes(vec![9u8; 32]),
        )
        .await;

        // attestResidencyIn (full depth-8 Merkle path root fold + hashes -> assert)
        let mut res_args = BTreeMap::new();
        res_args.insert("rootHash".to_string(), Value::Bytes(vec![2u8; 32]));
        res_args.insert("setHash".to_string(), Value::Bytes(vec![3u8; 32]));
        let res_args = Value::Object(res_args);
        let vm_err = exec
            .execute_circuit(
                "attestResidencyIn",
                call_ctx(0x77, state.clone(), Value::Null),
                res_args.clone(),
            )
            .await
            .expect_err("mismatched setHash must fail assert");
        let ast_err = exec
            .run_circuit_ast_only(
                "attestResidencyIn",
                call_ctx(0x77, state, Value::Null),
                &res_args,
                None,
            )
            .expect_err("mismatched setHash must fail assert in AST");
        assert_eq!(
            vm_err.to_string(),
            crate::error::ContractRuntimeError::AssertionFailed(match ast_err {
                IrDriverError::AssertionFailed(m) => m,
                other => panic!("expected AssertionFailed, got {other}"),
            })
            .to_string()
        );
    }

    #[derive(Debug)]
    struct LocalCountWitnesses;

    impl Witnesses for LocalCountWitnesses {
        fn invoke(&self, name: &str, _args: &Value, ps: &Value) -> Result<WitnessResult> {
            assert_eq!(name, "localCount");
            let cur = ps.as_u64().unwrap_or(0);
            Ok(WitnessResult {
                observed: Value::Int(i128::from(cur)),
                next_private_state: Value::Int(i128::from(cur + 1)),
            })
        }
    }

    #[derive(Debug)]
    struct ZswapNoopWitnesses;

    impl Witnesses for ZswapNoopWitnesses {
        fn invoke(&self, name: &str, _args: &Value, ps: &Value) -> Result<WitnessResult> {
            assert!(matches!(name, "createZswapOutput" | "createZswapInput"));
            Ok(WitnessResult {
                observed: Value::Array(Vec::new()),
                next_private_state: ps.clone(),
            })
        }
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn bytecode_vm_matches_ast_on_counter_registry_mint_vault() {
        // counter
        {
            let exec =
                IrExecutable::from_path(runtime_ir_fixture("counter.cbor"), Arc::new(NoWitnesses))
                    .expect("counter loads");
            assert_all_circuits_compile(&exec, "counter");
            let state = compare_initialize(&exec, "counter", Value::Null, Value::Null).await;
            compare_circuit(
                &exec,
                "counter",
                "increment",
                state,
                Value::Null,
                Value::Null,
            )
            .await;
        }

        // registry
        {
            let exec = IrExecutable::from_path(
                runtime_ir_fixture("registry.cbor"),
                Arc::new(LocalCountWitnesses),
            )
            .expect("registry loads");
            assert_all_circuits_compile(&exec, "registry");
            let state = compare_initialize(&exec, "registry", Value::Int(7), Value::Null).await;
            compare_circuit(
                &exec,
                "registry",
                "incrementBy",
                state,
                Value::Int(7),
                Value::Int(5),
            )
            .await;
        }

        // mint
        {
            let exec = IrExecutable::from_path(
                runtime_ir_fixture("mint.cbor"),
                Arc::new(ZswapNoopWitnesses),
            )
            .expect("mint loads");
            assert_all_circuits_compile(&exec, "mint");
            let state = compare_initialize(&exec, "mint", Value::Null, Value::Null).await;
            let mut recipient = BTreeMap::new();
            recipient.insert("bytes".to_string(), Value::Bytes(vec![0x99u8; 32]));
            let mut args = BTreeMap::new();
            args.insert("domainSep".to_string(), Value::Bytes(vec![0x11u8; 32]));
            args.insert("value".to_string(), Value::Int(500));
            args.insert("nonce".to_string(), Value::Bytes(vec![0x22u8; 32]));
            args.insert("recipient".to_string(), Value::Object(recipient));
            compare_circuit(
                &exec,
                "mint",
                "mint",
                state,
                Value::Null,
                Value::Object(args),
            )
            .await;
        }

        // vault (deposit + withdraw)
        {
            let exec = IrExecutable::from_path(
                runtime_ir_fixture("vault.cbor"),
                Arc::new(ZswapNoopWitnesses),
            )
            .expect("vault loads");
            assert_all_circuits_compile(&exec, "vault");
            let state = compare_initialize(&exec, "vault", Value::Null, Value::Null).await;

            let mut coin = BTreeMap::new();
            coin.insert("nonce".to_string(), Value::Bytes(vec![0x11u8; 32]));
            coin.insert("color".to_string(), Value::Bytes(vec![0x22u8; 32]));
            coin.insert("value".to_string(), Value::Int(1_000));
            compare_circuit(
                &exec,
                "vault",
                "deposit",
                state.clone(),
                Value::Null,
                Value::Object(coin),
            )
            .await;

            let mut qcoin = BTreeMap::new();
            qcoin.insert("nonce".to_string(), Value::Bytes(vec![0x11u8; 32]));
            qcoin.insert("color".to_string(), Value::Bytes(vec![0x22u8; 32]));
            qcoin.insert("value".to_string(), Value::Int(1_000));
            qcoin.insert("mt_index".to_string(), Value::Int(7));
            let mut recipient = BTreeMap::new();
            recipient.insert("bytes".to_string(), Value::Bytes(vec![0x99u8; 32]));
            let mut withdraw_args = BTreeMap::new();
            withdraw_args.insert("qcoin".to_string(), Value::Object(qcoin));
            withdraw_args.insert("recipient".to_string(), Value::Object(recipient));
            withdraw_args.insert("value".to_string(), Value::Int(1_000));
            compare_circuit(
                &exec,
                "vault",
                "withdraw",
                state,
                Value::Null,
                Value::Object(withdraw_args),
            )
            .await;
        }
    }

    fn load_fixture_vks(name: &str) -> HashMap<String, VerifierKey> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts")
            .join(name)
            .join("keys");
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| {
                let path = entry.unwrap().path();
                let circuit = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".verifier")?
                    .to_owned();
                Some((circuit, VerifierKey::new(std::fs::read(&path).unwrap())))
            })
            .collect()
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn bytecode_vm_matches_ast_on_adder_caller() {
        if moonproof_ledger::ERA != moonproof_ledger::LedgerEra::V9 {
            return;
        }
        let adder_vks = load_fixture_vks("adder");
        let caller_vks = load_fixture_vks("adder_caller");
        let adder_exec =
            IrExecutable::from_path(test_fixtures_contract("adder"), Arc::new(NoWitnesses))
                .unwrap()
                .with_verifier_keys(adder_vks.clone());
        let caller_exec = IrExecutable::from_path(
            test_fixtures_contract("adder_caller"),
            Arc::new(NoWitnesses),
        )
        .unwrap()
        .with_verifier_keys(caller_vks);

        assert_all_circuits_compile(&adder_exec, "adder");
        assert_all_circuits_compile(&caller_exec, "adder_caller");

        let adder_addr = ContractAddress(HashOutput([0xadu8; 32]));
        let caller_addr = ContractAddress(HashOutput([0xcau8; 32]));
        let mut addr_obj = BTreeMap::new();
        addr_obj.insert("bytes".to_string(), Value::Bytes(adder_addr.0 .0.to_vec()));

        let adder_state = compare_initialize(&adder_exec, "adder", Value::Null, Value::Null).await;
        let caller_state = compare_initialize(
            &caller_exec,
            "adder_caller",
            Value::Null,
            Value::Object(addr_obj),
        )
        .await;

        let make_session = || {
            let mut s = CrossContractSession::new();
            s.bind_callee(
                adder_addr,
                CalleeContract {
                    ir: Arc::new(adder_exec.ir().clone()),
                    state: adder_state.clone(),
                    verifier_keys: adder_vks.clone(),
                },
            );
            s
        };

        let mut vm_session = make_session();
        let mut vm_rng = StdRng::seed_from_u64(42);
        let CallTreeOutcome::Executed(vm_tree) = caller_exec
            .execute_call_tree(
                &mut vm_rng,
                "add",
                call_ctx(0xca, caller_state.clone(), Value::Null),
                Value::Int(5),
                &mut vm_session,
            )
            .await
            .expect("bytecode adder_caller.add succeeds")
        else {
            panic!("expected Executed for bytecode adder_caller");
        };

        let mut ast_session = make_session();
        let mut ast_rng = StdRng::seed_from_u64(42);
        let CallTreeOutcome::Executed(ast_tree) = caller_exec
            .execute_call_tree_ast_only(
                &mut ast_rng,
                "add",
                call_ctx(0xca, caller_state, Value::Null),
                &Value::Int(5),
                &mut ast_session,
            )
            .expect("AST adder_caller.add succeeds")
        else {
            panic!("expected Executed for AST adder_caller");
        };
        let _ = caller_addr;

        assert_exec_bit_identical("adder_caller.add", &vm_tree.root, &ast_tree.root);
        assert_eq!(vm_tree.callees.len(), ast_tree.callees.len());
        for (i, (vc, ac)) in vm_tree
            .callees
            .iter()
            .zip(ast_tree.callees.iter())
            .enumerate()
        {
            assert_eq!(vc.contract_address, ac.contract_address, "callee[{i}] addr");
            assert_eq!(vc.circuit_id, ac.circuit_id, "callee[{i}] circuit_id");
            assert_eq!(vc.input, ac.input, "callee[{i}] input");
            assert_eq!(vc.output, ac.output, "callee[{i}] output");
            assert_eq!(
                vc.public_transcript, ac.public_transcript,
                "callee[{i}] public_transcript"
            );
            assert_eq!(
                vc.popeq_read_results, ac.popeq_read_results,
                "callee[{i}] popeq_read_results"
            );
            assert_eq!(
                vc.private_transcript_outputs, ac.private_transcript_outputs,
                "callee[{i}] private_transcript_outputs"
            );
            assert_eq!(
                serialize_state(&vc.next_contract_state),
                serialize_state(&ac.next_contract_state),
                "callee[{i}] next_contract_state"
            );
        }
    }
}
