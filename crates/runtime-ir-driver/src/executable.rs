//! [`IrExecutable`] — a [`ContractExecutable`] impl driven by a
//! parsed [`RuntimeIr`] + a host-supplied [`Witnesses`] callback.
//!
//! The executable's `PrivateState` and `ConstructorArgs` are
//! `serde_json::Value` because the IR is dynamic — the host doesn't
//! know the contract's typed shape at compile time. RFC 0004's typed
//! per-contract clients are sugar over this: a generated
//! `CounterExecutable::PrivateState = ()` adapter wraps an
//! `IrExecutable<NoWitnesses>` and surfaces typed args via
//! JSON-serialize at the boundary.

use std::sync::Arc;

use async_trait::async_trait;
use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::Op;
use midnight_onchain_runtime::result_mode::ResultModeGather;
use midnight_onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractOperation, ContractState, EntryPointBuf,
};
use midnight_storage::db::InMemoryDB;
use midnight_storage::storage::HashMap as StorageHashMap;
use moonproof_runtime::error::{ContractRuntimeError, Result as RuntimeResult};
use moonproof_runtime::executable::{
    CircuitCallContext, ConstructorContext, ContractExecutable, ExecuteCircuitResult,
    InitializeResult,
};
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime_ir::ir::RuntimeIr;
use serde_json::Value;

use crate::descriptor::decode_aligned_value_full;
use crate::error::{IrDriverError, Result};
use crate::interp::{InterpState, encode_input, encode_output, run_statement};
use crate::state_value::build_state_value;
use crate::vm_decode::{EvalScope, decode_op};
use crate::witnesses::Witnesses;

/// Runtime-driven `ContractExecutable` impl backed by a parsed IR.
pub struct IrExecutable<W: Witnesses + 'static> {
    ir: Arc<RuntimeIr>,
    witnesses: Arc<W>,
}

impl<W: Witnesses + 'static> std::fmt::Debug for IrExecutable<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IrExecutable")
            .field("schema_version", &self.ir.schema_version)
            .field("compiler_version", &self.ir.compiler_version)
            .field("circuits", &self.ir.circuits.len())
            .field("witnesses", &self.ir.witnesses.len())
            .finish()
    }
}

impl<W: Witnesses + 'static> IrExecutable<W> {
    /// Build an executable from a parsed IR + witnesses callback.
    #[must_use]
    pub fn new(ir: Arc<RuntimeIr>, witnesses: Arc<W>) -> Self {
        Self { ir, witnesses }
    }

    /// Convenience: load an IR file from disk and build the executable.
    pub fn from_path(path: impl AsRef<std::path::Path>, witnesses: Arc<W>) -> Result<Self> {
        let ir = moonproof_runtime_ir::from_path(path)?;
        Ok(Self::new(Arc::new(ir), witnesses))
    }

    /// Read-only access to the underlying IR (useful for callers that
    /// want to introspect circuit signatures, ledger schema, etc.).
    #[must_use]
    pub fn ir(&self) -> &RuntimeIr {
        &self.ir
    }
}

#[async_trait]
impl<W: Witnesses + 'static> ContractExecutable for IrExecutable<W> {
    type PrivateState = Value;
    type ConstructorArgs = Value;

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        self.ir
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| CircuitId::new(c.name.clone()))
            .collect()
    }

    fn embedded_verifier_key(
        &self,
        _circuit_id: &CircuitId,
    ) -> Option<moonproof_runtime::types::VerifierKey> {
        // Verifier keys for IR-driven executables come from the
        // ZkConfigProvider at runtime; embedding them inline is a
        // codegen-time decision. The `manifest.toml` machinery from
        // RFC 0004 carries content-addressed digests for this case.
        None
    }

    async fn initialize(
        &self,
        ctx: ConstructorContext<Self::PrivateState>,
        args: Self::ConstructorArgs,
    ) -> RuntimeResult<InitializeResult<Self::PrivateState>> {
        // 1. Build skeleton ContractState from constructor.initial-state.
        let skeleton_data =
            build_state_value(&self.ir.constructor.initial_state).map_err(driver_to_runtime_err)?;

        // 2. Register one ContractOperation per provable circuit. The
        //    deploy flow installs the verifier-key into these later;
        //    here we register placeholders so the operations table
        //    has the right shape.
        let mut operations = StorageHashMap::new();
        for op_name in &self.ir.constructor.register_operations {
            let entry: EntryPointBuf = op_name.as_bytes().into();
            operations = operations.insert(entry, ContractOperation::new(None));
        }

        let mut contract_state = ContractState::<InMemoryDB>::new(
            skeleton_data,
            operations,
            ContractMaintenanceAuthority::default(),
        );

        // 3. Bind constructor arguments by name so init-ops + the
        //    user-written constructor body can resolve `var(initialOwner)`
        //    style refs. Accept three input shapes from the host:
        //    a JSON Object keyed by argument name, a JSON Array
        //    indexing positionally, or a single value when there's
        //    exactly one declared argument.
        let mut args_map = std::collections::HashMap::new();
        let ctor_args = &self.ir.constructor.arguments;
        if !ctor_args.is_empty() {
            // For a single-arg constructor the host passes the arg
            // value directly (often itself a struct/object). For
            // multi-arg, prefer Array (positional) — any unambiguous
            // shape; fall back to Object keyed by arg name when the
            // arg names are unique top-level keys.
            if ctor_args.len() == 1 {
                args_map.insert(ctor_args[0].name.clone(), args.clone());
            } else {
                match &args {
                    Value::Array(arr) => {
                        if arr.len() != ctor_args.len() {
                            return Err(driver_to_runtime_err(IrDriverError::ArgCount {
                                context: "constructor (positional)".into(),
                                expected: ctor_args.len(),
                                got: arr.len(),
                            }));
                        }
                        for (def, v) in ctor_args.iter().zip(arr.iter()) {
                            args_map.insert(def.name.clone(), v.clone());
                        }
                    }
                    Value::Object(map) => {
                        for arg in ctor_args {
                            let v = map.get(&arg.name).cloned().ok_or_else(|| {
                                driver_to_runtime_err(IrDriverError::ArgCount {
                                    context: format!("constructor arg '{}'", arg.name),
                                    expected: ctor_args.len(),
                                    got: map.len(),
                                })
                            })?;
                            args_map.insert(arg.name.clone(), v);
                        }
                    }
                    _ => {
                        return Err(driver_to_runtime_err(IrDriverError::TypeMismatch(format!(
                            "constructor expects {} args (use Array or Object); got {args}",
                            ctor_args.len()
                        ))));
                    }
                }
            }
        }

        // 4. Run init-ops: each is an ADT-Op invocation with
        //    pre-expanded vm-ops (e.g. Counter::resetToDefault for the
        //    `round` field). Use a dummy contract address — these run
        //    pre-deploy so there's no real address yet.
        let dummy_address = ContractAddress(HashOutput([0u8; 32]));
        for invocation in &self.ir.constructor.init_ops {
            let invocation = match invocation {
                moonproof_runtime_ir::ir::Expression::AdtOp(inv) => inv,
                other => {
                    return Err(driver_to_runtime_err(IrDriverError::InvalidIr(format!(
                        "init-ops entry not an adt-op: {other:?}"
                    ))));
                }
            };
            let scope = EvalScope {
                ir: &self.ir,
                locals: &Default::default(),
                args: &args_map,
            };
            let ops: std::result::Result<Vec<Op<ResultModeGather, InMemoryDB>>, IrDriverError> =
                invocation
                    .vm_ops
                    .iter()
                    .map(|i| decode_op(i, &scope))
                    .collect();
            let ops = ops.map_err(driver_to_runtime_err)?;
            let qctx = QueryContext::new(contract_state.data.clone(), dummy_address);
            let result = qctx
                .query::<ResultModeGather>(&ops, None, &INITIAL_COST_MODEL)
                .map_err(|e| {
                    driver_to_runtime_err(IrDriverError::VmOp(format!(
                        "init-op '{}.{}' failed: {e:?}",
                        invocation.adt, invocation.operation
                    )))
                })?;
            contract_state.data = result.context.state.clone();
        }

        // 5. Run the user-written constructor body. Walks the IR with
        //    constructor args in scope; emits ADT-ops against the
        //    contract state we built above.
        let body = &self.ir.constructor.body;
        if !matches!(body, moonproof_runtime_ir::ir::Statement::Noop) {
            let mut state = crate::interp::InterpState {
                ir: &self.ir,
                contract_state: contract_state.clone(),
                contract_address: dummy_address,
                private_state: ctx.initial_private_state.clone(),
                locals: std::collections::HashMap::new(),
                args: args_map,
                public_transcript: Vec::new(),
                private_transcript_outputs: Vec::new(),
                popeq_read_results: Vec::new(),
                witnesses: self.witnesses.clone() as Arc<dyn crate::witnesses::Witnesses>,
            };
            crate::interp::run_statement(&mut state, body).map_err(driver_to_runtime_err)?;
            contract_state = state.contract_state;
        }

        Ok(InitializeResult {
            initial_contract_state: contract_state,
            initial_private_state: ctx.initial_private_state,
            initial_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
        })
    }

    async fn execute_circuit(
        &self,
        circuit_id: &CircuitId,
        ctx: CircuitCallContext<Self::PrivateState>,
        args: Vec<AlignedValue>,
    ) -> RuntimeResult<ExecuteCircuitResult<Self::PrivateState, Value>> {
        let circuit = self
            .ir
            .circuits
            .iter()
            .find(|c| c.name == circuit_id.as_str())
            .ok_or_else(|| {
                driver_to_runtime_err(IrDriverError::UnknownCircuit(
                    circuit_id.as_str().to_string(),
                ))
            })?;

        if args.len() != circuit.arguments.len() {
            return Err(driver_to_runtime_err(IrDriverError::ArgCount {
                context: format!("circuit '{}'", circuit.name),
                expected: circuit.arguments.len(),
                got: args.len(),
            }));
        }

        // Decode the circuit's typed args from AlignedValue back into
        // JSON values bound by argument name. The IR's argument
        // descriptors tell us the alignment shape.
        let mut args_map = std::collections::HashMap::new();
        for (arg_def, av) in circuit.arguments.iter().zip(args.iter()) {
            let json =
                decode_aligned_value_full(&arg_def.arg_type, av).map_err(driver_to_runtime_err)?;
            args_map.insert(arg_def.name.clone(), json);
        }

        let mut state = InterpState {
            ir: &self.ir,
            contract_state: ctx.contract_state.clone(),
            contract_address: ctx.contract_address,
            private_state: ctx.private_state.clone(),
            locals: std::collections::HashMap::new(),
            args: args_map,
            public_transcript: Vec::new(),
            private_transcript_outputs: Vec::new(),
            popeq_read_results: Vec::new(),
            witnesses: self.witnesses.clone() as Arc<dyn Witnesses>,
        };

        let result_value =
            run_statement(&mut state, &circuit.body).map_err(driver_to_runtime_err)?;

        let input_av = encode_input(circuit, &state.args).map_err(driver_to_runtime_err)?;
        let output_av =
            encode_output(&circuit.result_type, &result_value).map_err(driver_to_runtime_err)?;

        Ok(ExecuteCircuitResult {
            next_contract_state: state.contract_state,
            next_private_state: state.private_state,
            next_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
            input: input_av,
            output: output_av,
            result: result_value,
            public_transcript: state.public_transcript,
            private_transcript_outputs: state.private_transcript_outputs,
            popeq_read_results: state.popeq_read_results,
        })
    }
}

/// Convert an [`IrDriverError`] to the [`ContractRuntimeError`] the
/// `ContractExecutable` trait returns. The driver's errors are surfaced
/// as `Provider`-class errors with a `runtime-ir-driver` discriminator
/// so consumers can spot the source.
fn driver_to_runtime_err(e: IrDriverError) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: "runtime-ir-driver",
        message: e.to_string(),
    }
}
