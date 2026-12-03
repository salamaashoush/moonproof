//! [`IrExecutable`] — the runtime-ir-driven off-chain executor.
//!
//! Loads a parsed `runtime-ir.cbor` ([`RuntimeIr`]) plus a host-supplied
//! [`Witnesses`] callback table, and exposes inherent methods for
//! `initialize` (run the constructor) and `execute_circuit` (run a
//! provable circuit body) by walking the IR's Statement / Expression
//! tree at call time.
//!
//! Arguments are `serde_json::Value`. The IR's argument descriptors
//! tell the executor how to encode each `Value` into the
//! `AlignedValue` shape the on-chain VM expects. Callers never build
//! `AlignedValue`s by hand.

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::cost_model::INITIAL_COST_MODEL;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::ResultModeGather;
use moonproof_ledger::onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractState, EntryPointBuf,
};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::HashMap as StorageHashMap;
use moonproof_runtime_ir::ir::{Argument, RuntimeIr};
use moonproof_runtime_ir::RuntimeValue as Value;

use rand::rngs::StdRng;
use rand::{CryptoRng, Rng, SeedableRng};

use crate::cross_contract::{CallTreeOutcome, CallTreeResult, CallTreeRun, CrossContractSession};
use crate::error::{ContractRuntimeError, Result as RuntimeResult};
use crate::executable::{
    CircuitCallContext, ConstructorContext, ExecuteCircuitResult, InitializeResult,
};
use crate::ir::error::{IrDriverError, Result};
use crate::ir::index::IrIndex;
use crate::ir::interp::{
    encode_input_with_index, encode_output_with_index, run_statement, InterpState, VarMap,
};
use crate::ir::state_value::build_state_value;
use crate::ir::vm_decode::{decode_op, CompiledLedgerQuery, EvalScope};
use crate::ir::witnesses::Witnesses;
use crate::zswap_local::CompactZswapLocalState;

/// Parsed-once schema for one ledger field. Re-export of the IR's
/// typed [`Storage`](moonproof_runtime_ir::ir::Storage) — kept as a
/// public alias under the historical `LedgerFieldSchema` name so
/// generated code referring to
/// `moonproof_runtime::ir_executable::LedgerFieldSchema` keeps
/// resolving without an emitter rebuild.
pub use moonproof_runtime_ir::ir::Storage as LedgerFieldSchema;

/// Off-chain executor backed by a parsed runtime-ir.cbor.
pub struct IrExecutable<W: Witnesses + 'static> {
    ir: Arc<RuntimeIr>,
    index: Arc<IrIndex>,
    witnesses: Arc<W>,
    /// Eagerly-parsed ledger field schemas, indexed parallel to
    /// `ir.ledger`. Generated code reaches for these to avoid the
    /// per-call `serde_json` reparse the previous design paid.
    ledger_schemas: Arc<Vec<LedgerFieldSchema>>,
    /// Optional per-circuit verifier keys to bake into the
    /// `ContractState`'s operations table during `initialize`. When
    /// present, the resulting deploy carries VKs that the ledger's
    /// `well_formed` check accepts; without them, the operations
    /// register with `None` (the deploy still succeeds, but a real
    /// ledger rejects it because declared operations need a VK).
    verifier_keys: std::collections::HashMap<String, crate::types::VerifierKey>,
    /// Pre-registered coin commitments threaded into every
    /// `execute_circuit` call's `QueryContext.call_context.com_indices`.
    /// Required for circuits using `update-with-coin-check`
    /// op-classes (e.g. `Cell.writeCoin`).
    coin_commitments: Vec<(moonproof_ledger::coin_structure::coin::Commitment, u64)>,
    /// Optional human-readable contract name for execution trace output.
    contract_name: Option<String>,
    /// Default execution trace verbosity for [`Self::execute_circuit`] and
    /// [`Self::execute_call_tree`].
    trace_level: crate::trace::TraceLevel,
    /// Lazily-built IR coverage site index. Never populated unless coverage
    /// instrumentation is requested.
    coverage_map: Arc<std::sync::OnceLock<Arc<crate::coverage::IrCoverageMap>>>,
}

impl<W: Witnesses + 'static> std::fmt::Debug for IrExecutable<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IrExecutable")
            .field("schema_version", &self.ir.schema_version)
            .field("compiler_version", &self.ir.compiler_version)
            .field("circuits", &self.ir.circuits.len())
            .field("witnesses", &self.ir.witnesses.len())
            .finish_non_exhaustive()
    }
}

impl<W: Witnesses + 'static> Clone for IrExecutable<W> {
    fn clone(&self) -> Self {
        Self {
            ir: self.ir.clone(),
            index: self.index.clone(),
            witnesses: self.witnesses.clone(),
            ledger_schemas: self.ledger_schemas.clone(),
            verifier_keys: self.verifier_keys.clone(),
            coin_commitments: self.coin_commitments.clone(),
            contract_name: self.contract_name.clone(),
            trace_level: self.trace_level,
            coverage_map: self.coverage_map.clone(),
        }
    }
}

impl<W: Witnesses + 'static> IrExecutable<W> {
    /// Build an executable from a parsed IR + witnesses callback.
    #[must_use]
    pub fn new(ir: Arc<RuntimeIr>, witnesses: Arc<W>) -> Self {
        let index = Arc::new(IrIndex::build(&ir));
        let ledger_schemas: Vec<LedgerFieldSchema> =
            ir.ledger.iter().map(|f| f.storage.clone()).collect();
        Self {
            ir,
            index,
            witnesses,
            ledger_schemas: Arc::new(ledger_schemas),
            verifier_keys: std::collections::HashMap::new(),
            coin_commitments: Vec::new(),
            contract_name: None,
            trace_level: crate::trace::TraceLevel::Off,
            coverage_map: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Lazily build and return the IR coverage site map for this executable.
    #[must_use]
    pub fn coverage_map(&self) -> Arc<crate::coverage::IrCoverageMap> {
        self.coverage_map
            .get_or_init(|| Arc::new(crate::coverage::IrCoverageMap::build(&self.ir)))
            .clone()
    }

    /// Read-only access to the eagerly-parsed ledger schemas. Indexed
    /// parallel to `ir().ledger`. Generated code reaches for this
    /// instead of re-parsing JSON on every read.
    #[must_use]
    pub fn ledger_schema(&self, index: usize) -> Option<&LedgerFieldSchema> {
        self.ledger_schemas.get(index)
    }

    /// Shared handle to the parsed-once ledger schemas. FFI bindings
    /// hand this out as an opaque Object so emitted code can pass it
    /// to `ContractStateHandle::from_bytes_with_schemas` without
    /// re-parsing per call.
    #[must_use]
    pub fn ledger_schemas_arc(&self) -> Arc<Vec<LedgerFieldSchema>> {
        self.ledger_schemas.clone()
    }

    /// Convenience: load an IR file from disk and build the executable.
    pub fn from_path(path: impl AsRef<std::path::Path>, witnesses: Arc<W>) -> Result<Self> {
        let ir = moonproof_runtime_ir::from_path(path)?;
        Ok(Self::new(Arc::new(ir), witnesses))
    }

    /// Parse an IR CBOR byte slice (typically
    /// `include_bytes!("runtime-ir.cbor")`) and build the executable.
    /// Avoids disk IO at runtime.
    pub fn from_cbor_slice(bytes: &[u8], witnesses: Arc<W>) -> Result<Self> {
        let ir = moonproof_runtime_ir::from_cbor_slice(bytes)?;
        Ok(Self::new(Arc::new(ir), witnesses))
    }

    /// Read-only access to the underlying IR (useful for callers that
    /// want to introspect circuit signatures, ledger schema, etc.).
    #[must_use]
    pub fn ir(&self) -> &RuntimeIr {
        &self.ir
    }

    /// Attach verifier keys to be embedded into the
    /// `ContractOperation` table during `initialize`. Map is keyed by
    /// circuit name (matching the IR's `circuits[].name` and the
    /// `register-operations` list). Required for the deploy to pass
    /// `Transaction::well_formed`.
    #[must_use]
    pub fn with_verifier_keys(
        mut self,
        keys: std::collections::HashMap<String, crate::types::VerifierKey>,
    ) -> Self {
        self.verifier_keys = keys;
        self
    }

    /// In-place setter — use when the caller holds `&mut` to an
    /// already-Arc'd executable (e.g. via [`std::sync::Arc::make_mut`]).
    pub fn set_verifier_keys(
        &mut self,
        keys: std::collections::HashMap<String, crate::types::VerifierKey>,
    ) {
        self.verifier_keys = keys;
    }

    /// Attach a single verifier key keyed by circuit name. Convenience
    /// wrapper over [`with_verifier_keys`](Self::with_verifier_keys).
    #[must_use]
    pub fn with_verifier_key(
        mut self,
        circuit_name: impl Into<String>,
        vk: crate::types::VerifierKey,
    ) -> Self {
        self.verifier_keys.insert(circuit_name.into(), vk);
        self
    }

    /// Attach pre-registered coin commitments. Each tuple is
    /// `(coin_commitment, merkle_tree_index)`. Required for circuits
    /// using `update-with-coin-check` op-classes (e.g.
    /// `Cell.writeCoin`).
    #[must_use]
    pub fn with_coin_commitments(
        mut self,
        commitments: Vec<(moonproof_ledger::coin_structure::coin::Commitment, u64)>,
    ) -> Self {
        self.coin_commitments = commitments;
        self
    }

    /// Attach a human-readable contract name used when rendering execution
    /// traces (falls back to a short contract address hex when omitted).
    #[must_use]
    pub fn with_contract_name(mut self, name: impl Into<String>) -> Self {
        self.contract_name = Some(name.into());
        self
    }

    /// Configure the default [`crate::trace::TraceLevel`] for circuit
    /// executions on this executable.
    #[must_use]
    pub fn with_trace_level(mut self, level: crate::trace::TraceLevel) -> Self {
        self.trace_level = level;
        self
    }

    /// Circuit ids the IR marks as exported AND provable.
    #[must_use]
    pub fn provable_circuit_ids(&self) -> Vec<crate::types::CircuitId> {
        self.ir
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| crate::types::CircuitId::new(c.name.clone()))
            .collect()
    }

    /// Verifier key for a circuit, if attached via
    /// [`with_verifier_keys`](Self::with_verifier_keys).
    #[must_use]
    pub fn embedded_verifier_key(
        &self,
        circuit_id: &crate::types::CircuitId,
    ) -> Option<crate::types::VerifierKey> {
        self.verifier_keys.get(circuit_id.as_str()).cloned()
    }

    /// Run the contract's constructor. `args` is a JSON Value matching
    /// the IR's constructor argument signature: a single value for a
    /// 1-arg constructor, an Array for positional, or an Object keyed
    /// by argument name for named.
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "public async API that callers and generated bindings await; a plain fn returning a ready future would run the body eagerly at call time"
    )]
    pub async fn initialize(
        &self,
        ctx: ConstructorContext,
        args: Value,
    ) -> RuntimeResult<InitializeResult> {
        // Build skeleton ContractState from constructor.initial-state.
        let skeleton_data =
            build_state_value(&self.ir.constructor.initial_state).map_err(driver_to_runtime_err)?;

        // Register one ContractOperation per provable circuit with its
        // attached VK (if any). Without VKs, well_formed rejects the
        // deploy.
        let mut operations = StorageHashMap::new();
        for op_name in &self.ir.constructor.register_operations {
            let entry: EntryPointBuf = op_name.as_bytes().into();
            let op = match self.verifier_keys.get(op_name) {
                Some(vk) => {
                    let parsed: moonproof_ledger::transient_crypto::proofs::VerifierKey =
                        moonproof_ledger::serialize::tagged_deserialize(&mut vk.as_bytes())
                            .map_err(|e| {
                                driver_to_runtime_err(IrDriverError::InvalidIr(format!(
                                    "verifier key for '{op_name}' failed to tagged_deserialize: {e}"
                                )))
                            })?;
                    moonproof_ledger::contract_operation(Some(parsed))
                }
                None => moonproof_ledger::contract_operation(None),
            };
            operations = operations.insert(entry, op);
        }

        let mut contract_state = ContractState::<InMemoryDB>::new(
            skeleton_data,
            operations,
            ContractMaintenanceAuthority::default(),
        );

        // Bind constructor arguments by name so init-ops + the
        // user-written constructor body can resolve `var(initialOwner)`
        // refs.
        let args_map = bind_args(&self.ir.constructor.arguments, &args, "constructor")
            .map_err(driver_to_runtime_err)?;

        // Run init-ops: each is an ADT-Op invocation with pre-expanded
        // vm-ops (e.g. Counter::resetToDefault for the `round` field).
        // Use a dummy contract address — these run pre-deploy so there
        // is no real address yet.
        let dummy_address = ContractAddress(HashOutput([0u8; 32]));
        // compact-runtime runs a constructor at wall-clock time unless the
        // context names one: the emitted `createCircuitContext` call
        // passes no `time`, which falls back to `Date.now()`.
        let constructor_time = match ctx.time {
            Some(time) => time,
            None => web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map(|d| Timestamp::from_secs(d.as_secs()))
                .map_err(|e| {
                    driver_to_runtime_err(IrDriverError::VmOp(format!(
                        "system clock is before the UNIX epoch: {e}"
                    )))
                })?,
        };
        self.run_init_ops(
            &mut contract_state,
            &args_map,
            dummy_address,
            constructor_time,
        )?;

        // Run the user-written constructor body, walking the IR with
        // constructor args in scope; emits ADT-ops against the contract
        // state we built above.
        let body = &self.ir.constructor.body;
        let mut zswap_state = CompactZswapLocalState::empty(ctx.coin_public_key);
        let mut private_state = ctx.initial_private_state;
        if !matches!(body, moonproof_runtime_ir::ir::Statement::Noop) {
            let effects = moonproof_ledger::onchain_runtime::context::Effects::default();
            let mut state = crate::ir::interp::InterpState {
                ir: &self.ir,
                index: Some(&self.index),
                contract_state,
                contract_address: dummy_address,
                private_state,
                locals: VarMap::default(),
                args: args_map,
                public_transcript: Vec::new(),
                private_transcript_outputs: Vec::new(),
                popeq_read_results: Vec::new(),
                witnesses: self.witnesses.clone() as Arc<dyn crate::witnesses::Witnesses>,
                coin_commitments: Vec::new(),
                next_zswap_local_state: zswap_state,
                emitted_events: Vec::new(),
                tblock: constructor_time,
                caller: None,
                call_tree: None,
                effects,
                query_context: None,
                contract_label: String::new(),
                circuit_name: String::new(),
                trace: None,
                trace_level: crate::trace::TraceLevel::Off,
                trace_depth: 0,
                coverage: None,
            };
            crate::ir::interp::run_statement(&mut state, body).map_err(driver_to_runtime_err)?;
            state.sync_from_query_context();
            contract_state = state.contract_state;
            zswap_state = state.next_zswap_local_state;
            private_state = state.private_state;
        }

        Ok(InitializeResult {
            initial_contract_state: contract_state,
            initial_private_state: private_state,
            initial_zswap_local_state: zswap_state,
        })
    }

    fn run_init_ops(
        &self,
        contract_state: &mut ContractState<InMemoryDB>,
        args_map: &VarMap,
        address: ContractAddress,
        time: Timestamp,
    ) -> RuntimeResult<()> {
        if self.ir.constructor.init_ops.is_empty() {
            return Ok(());
        }
        let empty_locals = VarMap::default();
        let scope = EvalScope {
            ir: &self.ir,
            locals: &empty_locals,
            args: args_map,
        };
        let total_ops: usize = self
            .ir
            .constructor
            .init_ops
            .iter()
            .map(|e| match e {
                moonproof_runtime_ir::ir::Expression::AdtOp(inv) => inv.vm_ops.len(),
                _ => 0,
            })
            .sum();
        let mut batched_ops: Vec<Op<ResultModeGather, InMemoryDB>> = Vec::with_capacity(total_ops);
        let mut has_control_flow = false;
        for invocation in &self.ir.constructor.init_ops {
            let invocation = match invocation {
                moonproof_runtime_ir::ir::Expression::AdtOp(inv) => inv,
                other => {
                    return Err(driver_to_runtime_err(IrDriverError::InvalidIr(format!(
                        "init-ops entry not an adt-op: {other:?}"
                    ))));
                }
            };
            let start = batched_ops.len();
            if let Some(compiled) = self.index.compiled_query(&self.ir, &invocation.vm_ops) {
                match compiled {
                    CompiledLedgerQuery::Static(ops) => batched_ops.extend_from_slice(ops),
                    CompiledLedgerQuery::Dynamic(compiled_ops) => {
                        for op in compiled_ops {
                            batched_ops
                                .push(op.materialize(&scope).map_err(driver_to_runtime_err)?);
                        }
                    }
                }
            } else {
                for instr in &invocation.vm_ops {
                    batched_ops.push(decode_op(instr, &scope).map_err(driver_to_runtime_err)?);
                }
            }
            if !has_control_flow
                && batched_ops[start..]
                    .iter()
                    .any(|op| matches!(op, Op::Branch { .. } | Op::Jmp { .. }))
            {
                has_control_flow = true;
            }
        }
        // Execute all init-ops in a single VM query when none use relative
        // control-flow (`Branch`/`Jmp`) so the on-chain VM builds its
        // state/context MPT once instead of once per ledger field. When any
        // init-op contains `Branch`/`Jmp` (whose skip offsets are scoped to a
        // single op sequence) or the batched query errors, run sequentially
        // over the persistent `qctx`.
        let effects = moonproof_ledger::onchain_runtime::context::Effects::default();
        let mut qctx =
            crate::ir::interp::query_context(contract_state, address, time, &[], None, &effects);
        if !has_control_flow {
            if let Ok(result) =
                qctx.query::<ResultModeGather>(&batched_ops, None, &INITIAL_COST_MODEL)
            {
                contract_state.data = result.context.state;
                return Ok(());
            }
        }
        for invocation in &self.ir.constructor.init_ops {
            let moonproof_runtime_ir::ir::Expression::AdtOp(invocation) = invocation else {
                continue;
            };
            let ops: Vec<Op<ResultModeGather, InMemoryDB>> =
                if let Some(compiled) = self.index.compiled_query(&self.ir, &invocation.vm_ops) {
                    match compiled {
                        CompiledLedgerQuery::Static(ops) => ops.clone(),
                        CompiledLedgerQuery::Dynamic(compiled_ops) => {
                            CompiledLedgerQuery::materialize_dynamic(compiled_ops, &scope)
                                .map_err(driver_to_runtime_err)?
                        }
                    }
                } else {
                    invocation
                        .vm_ops
                        .iter()
                        .map(|i| decode_op(i, &scope))
                        .collect::<std::result::Result<Vec<_>, IrDriverError>>()
                        .map_err(driver_to_runtime_err)?
                };
            let result = qctx
                .query::<ResultModeGather>(&ops, None, &INITIAL_COST_MODEL)
                .map_err(|e| {
                    driver_to_runtime_err(IrDriverError::VmOp(format!(
                        "init-op '{}.{}' failed: {e:?}",
                        invocation.adt, invocation.operation
                    )))
                })?;
            qctx = result.context;
        }
        contract_state.data = qctx.state;
        Ok(())
    }

    /// Run a provable circuit. `args` is a JSON Value matching the
    /// circuit's argument signature: a single value for 1-arg, an
    /// Array for positional, or an Object keyed by argument name for
    /// named.
    ///
    /// A circuit that calls another contract fails here; run it with
    /// [`execute_call_tree`](Self::execute_call_tree).
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "public async API that callers and generated bindings await; a plain fn returning a ready future would run the body eagerly at call time"
    )]
    pub async fn execute_circuit(
        &self,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
    ) -> RuntimeResult<ExecuteCircuitResult> {
        let mut local_trace = self
            .trace_level
            .is_enabled()
            .then(crate::trace::ExecutionTrace::new);
        let mut res = self
            .run_circuit(
                circuit_name,
                ctx,
                &args,
                self.witnesses.clone() as Arc<dyn Witnesses>,
                None,
                self.trace_level,
                local_trace.as_mut(),
                None,
            )
            .map_err(driver_to_runtime_err)?;
        res.trace = local_trace;
        Ok(res)
    }

    /// Like [`Self::execute_circuit`], recording into a caller-supplied
    /// [`crate::trace::ExecutionTrace`] so partial traces remain available
    /// even when execution reverts.
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "public async API matching execute_circuit"
    )]
    pub async fn execute_circuit_traced(
        &self,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
        trace_level: crate::trace::TraceLevel,
        trace: Option<&mut crate::trace::ExecutionTrace>,
    ) -> RuntimeResult<ExecuteCircuitResult> {
        self.run_circuit(
            circuit_name,
            ctx,
            &args,
            self.witnesses.clone() as Arc<dyn Witnesses>,
            None,
            trace_level,
            trace,
            None,
        )
        .map_err(driver_to_runtime_err)
    }

    /// Like [`Self::execute_circuit_traced`], also recording into an optional
    /// [`crate::coverage::IrCoverageCollector`]. Both `trace` and `coverage`
    /// capture partial execution up to and including an assertion revert.
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "public async API matching execute_circuit"
    )]
    pub async fn execute_circuit_instrumented(
        &self,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
        trace_level: crate::trace::TraceLevel,
        trace: Option<&mut crate::trace::ExecutionTrace>,
        coverage: Option<&mut crate::coverage::IrCoverageCollector>,
    ) -> RuntimeResult<ExecuteCircuitResult> {
        self.run_circuit(
            circuit_name,
            ctx,
            &args,
            self.witnesses.clone() as Arc<dyn Witnesses>,
            None,
            trace_level,
            trace,
            coverage,
        )
        .map_err(driver_to_runtime_err)
    }

    /// Run a provable circuit together with every cross-contract call
    /// it makes.
    ///
    /// The callees' code and deployed state come from `session`. A run
    /// that reaches an address `session` has no binding for returns
    /// [`CallTreeOutcome::CalleeRequired`]; bind it with
    /// [`CrossContractSession::bind_callee`] and call this again with
    /// the same `ctx` and `args`. Witness results observed by an earlier
    /// run are replayed rather than asked for again.
    pub async fn execute_call_tree<R: Rng + CryptoRng>(
        &self,
        rng: &mut R,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
        session: &mut CrossContractSession,
    ) -> RuntimeResult<CallTreeOutcome> {
        let mut local_trace = self
            .trace_level
            .is_enabled()
            .then(crate::trace::ExecutionTrace::new);
        let outcome = self
            .execute_call_tree_traced(
                rng,
                circuit_name,
                ctx,
                args,
                session,
                self.trace_level,
                local_trace.as_mut(),
            )
            .await?;
        match outcome {
            CallTreeOutcome::Executed(mut tree) => {
                tree.root.trace = local_trace;
                Ok(CallTreeOutcome::Executed(tree))
            }
            other @ CallTreeOutcome::CalleeRequired(_) => Ok(other),
        }
    }

    /// Like [`Self::execute_call_tree`], recording into a caller-supplied
    /// [`crate::trace::ExecutionTrace`] so partial call trees remain
    /// available even when a root or callee circuit reverts.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_call_tree_traced<R: Rng + CryptoRng>(
        &self,
        rng: &mut R,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
        session: &mut CrossContractSession,
        trace_level: crate::trace::TraceLevel,
        trace: Option<&mut crate::trace::ExecutionTrace>,
    ) -> RuntimeResult<CallTreeOutcome> {
        self.execute_call_tree_instrumented(
            rng,
            circuit_name,
            ctx,
            args,
            session,
            trace_level,
            trace,
            None,
        )
        .await
    }

    /// Like [`Self::execute_call_tree_traced`], also recording into an
    /// optional [`crate::coverage::IrCoverageCollector`].
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "public async API matching execute_call_tree"
    )]
    pub async fn execute_call_tree_instrumented<R: Rng + CryptoRng>(
        &self,
        rng: &mut R,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
        session: &mut CrossContractSession,
        trace_level: crate::trace::TraceLevel,
        mut trace: Option<&mut crate::trace::ExecutionTrace>,
        mut coverage: Option<&mut crate::coverage::IrCoverageCollector>,
    ) -> RuntimeResult<CallTreeOutcome> {
        let seed = StdRng::from_rng(rng).map_err(|e| {
            driver_to_runtime_err(IrDriverError::CrossContract(format!(
                "seeding the call tree's randomness: {e}"
            )))
        })?;
        let (mut run, witnesses) =
            session.start_run(self.witnesses.clone() as Arc<dyn Witnesses>, seed);
        run.active.push(ctx.contract_address);
        if let Some(t) = trace.as_deref_mut() {
            t.clear();
        }
        if let Some(c) = coverage.as_deref_mut() {
            c.clear();
        }
        let outcome = self.run_circuit(
            circuit_name,
            ctx,
            &args,
            witnesses.clone() as Arc<dyn Witnesses>,
            Some(&mut run),
            trace_level,
            trace,
            coverage,
        );
        session
            .finish_run(&witnesses)
            .map_err(driver_to_runtime_err)?;
        if let Some(address) = run.required {
            return Ok(CallTreeOutcome::CalleeRequired(address));
        }
        let root = outcome.map_err(driver_to_runtime_err)?;
        Ok(CallTreeOutcome::Executed(Box::new(CallTreeResult {
            root,
            callees: run.calls,
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_circuit(
        &self,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: &Value,
        witnesses: Arc<dyn Witnesses>,
        call_tree: Option<&mut CallTreeRun>,
        trace_level: crate::trace::TraceLevel,
        mut trace: Option<&mut crate::trace::ExecutionTrace>,
        coverage: Option<&mut crate::coverage::IrCoverageCollector>,
    ) -> Result<ExecuteCircuitResult> {
        let circuit = self
            .index
            .first_circuit(&self.ir, circuit_name)
            .ok_or_else(|| IrDriverError::UnknownCircuit(circuit_name.to_string()))?;

        let args_map = bind_args(&circuit.arguments, args, &circuit.name)?;
        let tracing_active = trace_level.is_enabled() && trace.is_some();
        let (contract_label, circuit_label, active_trace) = if tracing_active {
            let contract_label = self
                .contract_name
                .clone()
                .unwrap_or_else(|| crate::trace::short_address(&ctx.contract_address));
            let circuit_label = circuit.name.clone();
            if let Some(t) = trace.as_deref_mut() {
                t.push(crate::trace::TraceEvent::CircuitEnter {
                    contract: contract_label.clone(),
                    circuit: circuit_label.clone(),
                    args: args.clone(),
                    depth: 0,
                });
            }
            (contract_label, circuit_label, trace)
        } else {
            (String::new(), String::new(), None)
        };

        let effects = moonproof_ledger::onchain_runtime::context::Effects::default();

        let mut state = InterpState {
            ir: &self.ir,
            index: Some(&self.index),
            // `ctx` is owned here, so move the state in rather than
            // clone it — the caller already handed us ownership.
            contract_state: ctx.contract_state,
            contract_address: ctx.contract_address,
            private_state: ctx.private_state,
            locals: VarMap::default(),
            args: args_map,
            public_transcript: Vec::new(),
            private_transcript_outputs: Vec::new(),
            popeq_read_results: Vec::new(),
            witnesses,
            coin_commitments: self.coin_commitments.clone(),
            next_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
            emitted_events: Vec::new(),
            tblock: ctx.tblock,
            caller: None,
            call_tree,
            effects,
            query_context: None,
            contract_label,
            circuit_name: circuit_label,
            trace: active_trace,
            trace_level,
            trace_depth: 0,
            coverage,
        };

        if let Some(cov) = state.coverage.as_deref_mut() {
            cov.record_circuit(circuit);
        }
        let result_value = run_statement(&mut state, &circuit.body)?;
        state.sync_from_query_context();

        if let Some(t) = state.trace.as_deref_mut() {
            t.push(crate::trace::TraceEvent::CircuitExit {
                contract: std::mem::take(&mut state.contract_label),
                circuit: std::mem::take(&mut state.circuit_name),
                result: result_value.clone(),
                depth: 0,
            });
        }

        let input_av = encode_input_with_index(&self.ir, Some(&self.index), circuit, &state.args)?;
        let output_av =
            encode_output_with_index(&self.ir, Some(&self.index), circuit, &result_value)?;

        Ok(ExecuteCircuitResult {
            next_contract_state: state.contract_state,
            next_private_state: state.private_state,
            next_zswap_local_state: state.next_zswap_local_state,
            emitted_events: state.emitted_events,
            input: input_av,
            output: output_av,
            result: result_value,
            public_transcript: state.public_transcript,
            private_transcript_outputs: state.private_transcript_outputs,
            popeq_read_results: state.popeq_read_results,
            effects: state.effects,
            trace: None,
        })
    }
}

/// Bind a JSON `args` Value to a `name → Value` map, validating
/// against the IR's argument descriptors. Accepts:
///
/// - Single value when `defs.len() == 1`
/// - Array (positional) when `arr.len() == defs.len()`
/// - Object keyed by argument name
fn bind_args(defs: &[Argument], args: &Value, context: &str) -> Result<VarMap> {
    let mut out = VarMap::with_capacity_and_hasher(defs.len(), rustc_hash::FxBuildHasher);
    if defs.is_empty() {
        return Ok(out);
    }
    if defs.len() == 1 {
        out.insert(defs[0].name.clone(), args.clone());
        return Ok(out);
    }
    match args {
        Value::Array(arr) => {
            if arr.len() != defs.len() {
                return Err(IrDriverError::ArgCount {
                    context: format!("{context} (positional)"),
                    expected: defs.len(),
                    got: arr.len(),
                });
            }
            for (def, v) in defs.iter().zip(arr.iter()) {
                out.insert(def.name.clone(), v.clone());
            }
        }
        Value::Object(map) => {
            for arg in defs {
                let v = map
                    .get(&arg.name)
                    .cloned()
                    .ok_or_else(|| IrDriverError::ArgCount {
                        context: format!("{context} arg '{}'", arg.name),
                        expected: defs.len(),
                        got: map.len(),
                    })?;
                out.insert(arg.name.clone(), v);
            }
        }
        _ => {
            return Err(IrDriverError::TypeMismatch(format!(
                "{context} expects {} args (use Array or Object); got {args}",
                defs.len()
            )));
        }
    }
    Ok(out)
}

fn driver_to_runtime_err(e: IrDriverError) -> ContractRuntimeError {
    match e {
        IrDriverError::AssertionFailed(message) => ContractRuntimeError::AssertionFailed(message),
        other => ContractRuntimeError::Provider {
            provider: "runtime-ir-driver",
            message: other.to_string(),
        },
    }
}
