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

use moonproof_runtime_ir::ir::TypeDescriptor;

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
use moonproof_runtime_ir::ir::{Argument, RuntimeIr};
use moonproof_runtime_ir::RuntimeValue as Value;

use crate::error::{ContractRuntimeError, Result as RuntimeResult};
use crate::executable::{
    CircuitCallContext, ConstructorContext, ExecuteCircuitResult, InitializeResult,
};
use crate::ir::error::{IrDriverError, Result};
use crate::ir::interp::{encode_input, encode_output, run_statement, InterpState};
use crate::ir::state_value::build_state_value;
use crate::ir::vm_decode::{decode_op, EvalScope};
use crate::ir::witnesses::Witnesses;
use crate::zswap_local::CompactZswapLocalState;

/// Parsed-once schema for one ledger field. Eliminates the per-call
/// `serde_json::from_value(field.storage["..."].clone())` reparse on
/// every ledger read — the descriptors in here are typed
/// [`TypeDescriptor`] values, ready to hand straight to the walker.
#[derive(Debug, Clone)]
pub enum LedgerFieldSchema {
    Counter,
    Cell {
        of: TypeDescriptor,
    },
    Map {
        key: TypeDescriptor,
        value: TypeDescriptor,
    },
    Set {
        of: TypeDescriptor,
    },
    List {
        of: TypeDescriptor,
    },
    MerkleTree {
        of: TypeDescriptor,
    },
    HistoricMerkleTree {
        of: TypeDescriptor,
    },
    /// Storage shape we don't yet specialise (forward-compat).
    Unknown(String),
}

impl LedgerFieldSchema {
    fn from_storage(storage: &serde_json::Value) -> Self {
        let kind = match storage {
            serde_json::Value::Object(o) => o
                .get("storage")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| "Unknown".to_owned()),
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let parse =
            |k: &str| -> Option<TypeDescriptor> {
                storage.get(k).and_then(|raw| {
                    serde_json::from_value::<TypeDescriptor>(raw.clone()).ok()
                })
            };
        match kind.as_str() {
            "Counter" => Self::Counter,
            "Cell" => parse("type")
                .map(|of| Self::Cell { of })
                .unwrap_or_else(|| Self::Unknown(kind)),
            "Map" => match (parse("key"), parse("value")) {
                (Some(key), Some(value)) => Self::Map { key, value },
                _ => Self::Unknown(kind),
            },
            "Set" => parse("type")
                .map(|of| Self::Set { of })
                .unwrap_or_else(|| Self::Unknown(kind)),
            "List" => parse("type")
                .map(|of| Self::List { of })
                .unwrap_or_else(|| Self::Unknown(kind)),
            "MerkleTree" => parse("type")
                .map(|of| Self::MerkleTree { of })
                .unwrap_or_else(|| Self::Unknown(kind)),
            "HistoricMerkleTree" => parse("type")
                .map(|of| Self::HistoricMerkleTree { of })
                .unwrap_or_else(|| Self::Unknown(kind)),
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Off-chain executor backed by a parsed runtime-ir.cbor.
pub struct IrExecutable<W: Witnesses + 'static> {
    ir: Arc<RuntimeIr>,
    witnesses: Arc<W>,
    /// Eagerly-parsed ledger field schemas, indexed parallel to
    /// `ir.ledger`. Generated code reaches for these to avoid the
    /// per-call serde_json reparse the previous design paid.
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
    coin_commitments: Vec<(midnight_coin_structure::coin::Commitment, u64)>,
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

impl<W: Witnesses + 'static> Clone for IrExecutable<W> {
    fn clone(&self) -> Self {
        Self {
            ir: self.ir.clone(),
            witnesses: self.witnesses.clone(),
            ledger_schemas: self.ledger_schemas.clone(),
            verifier_keys: self.verifier_keys.clone(),
            coin_commitments: self.coin_commitments.clone(),
        }
    }
}

impl<W: Witnesses + 'static> IrExecutable<W> {
    /// Build an executable from a parsed IR + witnesses callback.
    #[must_use]
    pub fn new(ir: Arc<RuntimeIr>, witnesses: Arc<W>) -> Self {
        let ledger_schemas: Vec<LedgerFieldSchema> = ir
            .ledger
            .iter()
            .map(|f| LedgerFieldSchema::from_storage(&f.storage))
            .collect();
        Self {
            ir,
            witnesses,
            ledger_schemas: Arc::new(ledger_schemas),
            verifier_keys: std::collections::HashMap::new(),
            coin_commitments: Vec::new(),
        }
    }

    /// Read-only access to the eagerly-parsed ledger schemas. Indexed
    /// parallel to `ir().ledger`. Generated code reaches for this
    /// instead of re-parsing JSON on every read.
    #[must_use]
    pub fn ledger_schema(&self, index: usize) -> Option<&LedgerFieldSchema> {
        self.ledger_schemas.get(index)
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
        commitments: Vec<(midnight_coin_structure::coin::Commitment, u64)>,
    ) -> Self {
        self.coin_commitments = commitments;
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
                    let parsed: midnight_transient_crypto::proofs::VerifierKey =
                        midnight_serialize::tagged_deserialize(&mut vk.as_bytes()).map_err(
                            |e| {
                                driver_to_runtime_err(IrDriverError::InvalidIr(format!(
                                    "verifier key for '{op_name}' failed to tagged_deserialize: {e}"
                                )))
                            },
                        )?;
                    ContractOperation::new(Some(parsed))
                }
                None => ContractOperation::new(None),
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

        // Run the user-written constructor body, walking the IR with
        // constructor args in scope; emits ADT-ops against the contract
        // state we built above.
        let body = &self.ir.constructor.body;
        let mut zswap_state = CompactZswapLocalState::empty(ctx.coin_public_key);
        if !matches!(body, moonproof_runtime_ir::ir::Statement::Noop) {
            let mut state = crate::ir::interp::InterpState {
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
                coin_commitments: Vec::new(),
                next_zswap_local_state: zswap_state,
            };
            crate::ir::interp::run_statement(&mut state, body).map_err(driver_to_runtime_err)?;
            contract_state = state.contract_state;
            zswap_state = state.next_zswap_local_state;
        }

        Ok(InitializeResult {
            initial_contract_state: contract_state,
            initial_private_state: ctx.initial_private_state,
            initial_zswap_local_state: zswap_state,
        })
    }

    /// Run a provable circuit. `args` is a JSON Value matching the
    /// circuit's argument signature: a single value for 1-arg, an
    /// Array for positional, or an Object keyed by argument name for
    /// named.
    pub async fn execute_circuit(
        &self,
        circuit_name: &str,
        ctx: CircuitCallContext,
        args: Value,
    ) -> RuntimeResult<ExecuteCircuitResult> {
        let circuit = self
            .ir
            .circuits
            .iter()
            .find(|c| c.name == circuit_name)
            .ok_or_else(|| {
                driver_to_runtime_err(IrDriverError::UnknownCircuit(circuit_name.to_string()))
            })?;

        let args_map =
            bind_args(&circuit.arguments, &args, &circuit.name).map_err(driver_to_runtime_err)?;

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
            coin_commitments: self.coin_commitments.clone(),
            next_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
        };

        let result_value =
            run_statement(&mut state, &circuit.body).map_err(driver_to_runtime_err)?;

        let input_av = encode_input(circuit, &state.args).map_err(driver_to_runtime_err)?;
        let output_av =
            encode_output(&circuit.result_type, &result_value).map_err(driver_to_runtime_err)?;

        Ok(ExecuteCircuitResult {
            next_contract_state: state.contract_state,
            next_private_state: state.private_state,
            next_zswap_local_state: state.next_zswap_local_state,
            input: input_av,
            output: output_av,
            result: result_value,
            public_transcript: state.public_transcript,
            private_transcript_outputs: state.private_transcript_outputs,
            popeq_read_results: state.popeq_read_results,
        })
    }
}

/// Bind a JSON `args` Value to a `name → Value` map, validating
/// against the IR's argument descriptors. Accepts:
///
/// - Single value when `defs.len() == 1`
/// - Array (positional) when `arr.len() == defs.len()`
/// - Object keyed by argument name
fn bind_args(
    defs: &[Argument],
    args: &Value,
    context: &str,
) -> Result<std::collections::HashMap<String, Value>> {
    let mut out = std::collections::HashMap::new();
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
    ContractRuntimeError::Provider {
        provider: "runtime-ir-driver",
        message: e.to_string(),
    }
}
