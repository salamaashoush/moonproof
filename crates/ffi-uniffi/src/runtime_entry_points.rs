//! Runtime contract entry points — `deploy_from_ir`,
//! `find_deployed_from_ir`, and the `DeployedFromIr` handle hosts use
//! to invoke circuits dynamically.
//!
//! Per RFC 0001's *"Dynamic contract loading via runtime-ir.json"*
//! section, this is the cross-FFI primitive every contract flows
//! through. Hosts pass the patched compactc fork's `runtime-ir.json`
//! as a string, supply a [`Witnesses`] callback, and call
//! [`deploy_from_ir`] / [`find_deployed_from_ir`] — the runtime
//! interprets the IR generically via
//! [`moonproof_runtime_ir_driver::IrExecutable`], so no per-contract
//! Rust specialization is needed.
//!
//! Hosts that *do* want typed per-contract surfaces (RFC 0004's
//! sugar) build them on top of this primitive — same execution
//! path, typed args at the host-language layer.

use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::find_deployed_contract::{find_deployed_contract, FindDeployedContractOptions};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime_ir::RuntimeIr;
use moonproof_runtime_ir_driver::witnesses::WitnessResult;
use moonproof_runtime_ir_driver::{encode_literal, IrExecutable, Witnesses as DriverWitnesses};
use rand::rngs::OsRng;
use serde_json::Value;

use crate::runtime::{CircuitId, FinalizedTxData};
use crate::runtime_providers::{
    ContractAddressBytes, ContractProviders, RuntimeError, SigningKeyBytes,
};

// =============================================================================
// Witnesses callback interface.
// =============================================================================

/// Result returned by [`Witnesses::invoke`] — the value the circuit
/// observes plus the rotated private state to thread into the next
/// call.
#[derive(Clone, uniffi::Record)]
pub struct WitnessInvocation {
    /// JSON-encoded value the circuit observes.
    pub observed_json: String,
    /// JSON-encoded next private state.
    pub next_private_state_json: String,
}

/// Host-side witnesses callback. Implementations decode the
/// JSON-shaped args + private state and return a
/// [`WitnessInvocation`].
///
/// `Send + Sync` is **load-bearing** — the runtime may invoke witness
/// callbacks from worker threads (proof generation pools, async
/// runtimes). Implementations that hold mutable host state must
/// internally synchronize. Mirrors the
/// [`crate::keystore::SigningProvider`] pattern.
#[uniffi::export(callback_interface)]
pub trait Witnesses: Send + Sync {
    /// Invoke the named witness with JSON-shaped args + the current
    /// private state. Returns the observed value + the rotated
    /// private state.
    fn invoke(
        &self,
        witness_name: String,
        args_json: String,
        private_state_json: String,
    ) -> Result<WitnessInvocation, RuntimeError>;
}

/// Bridging adapter from the FFI [`Witnesses`] callback to the
/// runtime-ir-driver's Rust trait.
struct WitnessesAdapter {
    inner: Box<dyn Witnesses>,
}

impl std::fmt::Debug for WitnessesAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessesAdapter").finish_non_exhaustive()
    }
}

impl DriverWitnesses for WitnessesAdapter {
    fn invoke(
        &self,
        witness_name: &str,
        args: &Value,
        private_state: &Value,
    ) -> moonproof_runtime_ir_driver::Result<WitnessResult> {
        let args_json = serde_json::to_string(args).map_err(|e| {
            moonproof_runtime_ir_driver::IrDriverError::Witness(format!(
                "args serialize failed: {e}"
            ))
        })?;
        let ps_json = serde_json::to_string(private_state).map_err(|e| {
            moonproof_runtime_ir_driver::IrDriverError::Witness(format!(
                "private_state serialize failed: {e}"
            ))
        })?;
        let result = self
            .inner
            .invoke(witness_name.to_owned(), args_json, ps_json)
            .map_err(|e| moonproof_runtime_ir_driver::IrDriverError::Witness(format!("{e:?}")))?;
        let observed: Value = serde_json::from_str(&result.observed_json).map_err(|e| {
            moonproof_runtime_ir_driver::IrDriverError::Witness(format!(
                "observed_json parse failed: {e}"
            ))
        })?;
        let next_ps: Value = serde_json::from_str(&result.next_private_state_json).map_err(|e| {
            moonproof_runtime_ir_driver::IrDriverError::Witness(format!(
                "next_private_state_json parse failed: {e}"
            ))
        })?;
        Ok(WitnessResult {
            observed,
            next_private_state: next_ps,
        })
    }
}

// =============================================================================
// RuntimeIr handle.
// =============================================================================

/// Opaque parsed runtime-ir.json handle. Construct via
/// [`Self::from_json`] / [`Self::from_path`]; pass into
/// [`deploy_from_ir`] / [`find_deployed_from_ir`].
#[derive(uniffi::Object)]
pub struct RuntimeIrHandle {
    inner: Arc<RuntimeIr>,
}

impl RuntimeIrHandle {
    /// Borrow the underlying parsed IR. Crate-private accessor used by
    /// [`crate::runtime_ir_introspection`] to add typed introspection
    /// methods without having to reach into the private `inner` field.
    pub(crate) fn inner_ir(&self) -> Arc<RuntimeIr> {
        self.inner.clone()
    }
}

#[uniffi::export]
impl RuntimeIrHandle {
    /// Parse a runtime-ir.json string.
    #[uniffi::constructor]
    pub fn from_json(json: String) -> Result<Arc<Self>, RuntimeError> {
        let ir = moonproof_runtime_ir::from_json_str(&json).map_err(|e| RuntimeError::Runtime {
            details: format!("RuntimeIrHandle.from_json: {e:?}"),
        })?;
        Ok(Arc::new(Self {
            inner: Arc::new(ir),
        }))
    }

    /// Parse a runtime-ir.json file from disk.
    #[uniffi::constructor]
    pub fn from_path(path: String) -> Result<Arc<Self>, RuntimeError> {
        let ir = moonproof_runtime_ir::from_path(&path).map_err(|e| RuntimeError::Runtime {
            details: format!("RuntimeIrHandle.from_path({path}): {e:?}"),
        })?;
        Ok(Arc::new(Self {
            inner: Arc::new(ir),
        }))
    }

    /// Provable circuits exported by the contract.
    pub fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        self.inner
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| CircuitId {
                value: c.name.clone(),
            })
            .collect()
    }

    /// Names of every witness the contract may call. Hosts use this
    /// to plan their [`Witnesses`] callback's dispatch table.
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// Re-emit the parsed IR back to a JSON string.
    pub fn to_json(&self) -> Result<String, RuntimeError> {
        serde_json::to_string(&*self.inner).map_err(|e| RuntimeError::Runtime {
            details: format!("RuntimeIrHandle.to_json: {e}"),
        })
    }
}

// =============================================================================
// Deploy / find options + handles.
// =============================================================================

/// Options for [`deploy_from_ir`].
#[derive(Clone, uniffi::Record)]
pub struct DeployFromIrOptions {
    pub constructor_args_json: String,
    pub initial_private_state_json: String,
    pub signing_key: Option<SigningKeyBytes>,
    pub current_time_secs: u64,
    pub network_id: String,
    pub persistent_state: Option<PersistentStateEntry>,
}

#[derive(Clone, uniffi::Record)]
pub struct PersistentStateEntry {
    pub private_state_id: String,
    pub serialized_state_bytes: Vec<u8>,
}

/// Options for [`find_deployed_from_ir`].
#[derive(Clone, uniffi::Record)]
pub struct FindFromIrOptions {
    pub contract_address: ContractAddressBytes,
    pub private_state_id: Option<String>,
    /// Optional initial private state to seed the provider with on
    /// successful find. JSON-encoded; passed to the runtime as bytes.
    pub initial_private_state_json: Option<String>,
    pub signing_key: Option<SigningKeyBytes>,
}

/// Options for [`DeployedFromIr::call`].
#[derive(Clone, uniffi::Record)]
pub struct CallFromIrOptions {
    pub current_time_secs: u64,
    pub network_id: String,
    /// Optional override of the circuit's initial private state.
    pub initial_private_state_json: Option<String>,
}

/// A successfully-deployed (or found) contract instance, dynamic
/// path. Use [`Self::call`] to invoke a circuit.
///
/// Holds the contract address + an `Arc<CircuitCallTx<...>>` rather
/// than the full `DeployedContract` / `FoundContract` so the handle's
/// async methods don't need to lock the underlying state across an
/// `.await` (avoiding the `MutexGuard: !Send` constraint UniFFI's
/// async runtime imposes).
#[derive(uniffi::Object)]
pub struct DeployedFromIr {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<IrExecutable<WitnessesAdapter>>>,
    ir: Arc<RuntimeIr>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedFromIr {
    /// The on-chain address this handle is bound to.
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    /// Provable circuits exported by the contract this handle
    /// represents.
    pub fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        self.ir
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| CircuitId {
                value: c.name.clone(),
            })
            .collect()
    }

    /// Invoke `circuit_id` with `args_json` (a JSON array — one
    /// element per argument, encoded against the IR's circuit-arg
    /// type descriptors).
    pub async fn call(
        &self,
        circuit_id: CircuitId,
        args_json: String,
        options: CallFromIrOptions,
    ) -> Result<CallFromIrResult, RuntimeError> {
        let args_value: Value =
            serde_json::from_str(&args_json).map_err(|e| RuntimeError::Runtime {
                details: format!("call args_json parse failed: {e}"),
            })?;
        let args_array = match args_value {
            Value::Array(arr) => arr,
            _ => {
                return Err(RuntimeError::Runtime {
                    details: "call args_json must be a JSON array".to_owned(),
                })
            }
        };

        let circuit_sig = self
            .ir
            .circuits
            .iter()
            .find(|c| c.name == circuit_id.value)
            .ok_or_else(|| RuntimeError::Runtime {
                details: format!(
                    "DeployedFromIr.call: circuit '{}' not found in IR",
                    circuit_id.value
                ),
            })?;
        if circuit_sig.arguments.len() != args_array.len() {
            return Err(RuntimeError::Runtime {
                details: format!(
                    "DeployedFromIr.call: circuit '{}' takes {} args, got {} JSON entries",
                    circuit_id.value,
                    circuit_sig.arguments.len(),
                    args_array.len()
                ),
            });
        }
        let mut aligned_args = Vec::with_capacity(args_array.len());
        for (i, (arg_def, arg_json)) in circuit_sig
            .arguments
            .iter()
            .zip(args_array.into_iter())
            .enumerate()
        {
            let encoded = encode_literal(&arg_def.arg_type, &arg_json).map_err(|e| {
                RuntimeError::Runtime {
                    details: format!(
                        "DeployedFromIr.call: circuit '{}' arg #{i} encode failed: {e:?}",
                        circuit_id.value
                    ),
                }
            })?;
            aligned_args.push(encoded);
        }

        let initial_private_state = match options.initial_private_state_json {
            None => None,
            Some(json) => {
                let v: Value =
                    serde_json::from_str(&json).map_err(|e| RuntimeError::Runtime {
                        details: format!("call initial_private_state_json parse failed: {e}"),
                    })?;
                Some(v)
            }
        };

        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };

        let circuit_rust = moonproof_runtime::CircuitId::new(circuit_id.value.clone());
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &circuit_rust, aligned_args, call_options)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("DeployedFromIr.call failed: {e}"),
            })?;
        Ok(CallFromIrResult::from_rust(result))
    }
}

/// Output of [`DeployedFromIr::call`].
#[derive(Clone, uniffi::Record)]
pub struct CallFromIrResult {
    pub finalized: FinalizedTxData,
    pub circuit_return_value_json: String,
}

impl CallFromIrResult {
    fn from_rust(v: moonproof_runtime::FinalizedCallTxData<Value, Value>) -> Self {
        let finalized = FinalizedTxData::from(v.finalized);
        let circuit_return_value_json =
            serde_json::to_string(&v.result.private.result).unwrap_or_else(|_| "null".to_owned());
        Self {
            finalized,
            circuit_return_value_json,
        }
    }
}

// =============================================================================
// Top-level entry points.
// =============================================================================

/// Deploy a contract described by a parsed [`RuntimeIrHandle`].
#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_from_ir(
    ir: Arc<RuntimeIrHandle>,
    providers: Arc<ContractProviders>,
    witnesses: Box<dyn Witnesses>,
    options: DeployFromIrOptions,
) -> Result<Arc<DeployedFromIr>, RuntimeError> {
    let constructor_args: Value = serde_json::from_str(&options.constructor_args_json).map_err(
        |e| RuntimeError::Runtime {
            details: format!("constructor_args_json parse failed: {e}"),
        },
    )?;
    let initial_private_state: Value =
        serde_json::from_str(&options.initial_private_state_json).map_err(|e| {
            RuntimeError::Runtime {
                details: format!("initial_private_state_json parse failed: {e}"),
            }
        })?;
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
    let persistent_state = match options.persistent_state {
        None => None,
        Some(p) => Some((
            moonproof_runtime::PrivateStateId::new(p.private_state_id),
            p.serialized_state_bytes,
        )),
    };

    let executable = Arc::new(IrExecutable::new(
        ir.inner.clone(),
        Arc::new(WitnessesAdapter { inner: witnesses }),
    ));

    let deploy_opts = DeployContractOptions::<IrExecutable<WitnessesAdapter>> {
        constructor_args,
        initial_private_state,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state,
        fee_balancing: None,
    };

    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner.clone(), deploy_opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("deploy_from_ir failed: {e}"),
        })?;

    let contract_address = *deployed.contract_address();
    let call_tx = Arc::new(deployed.call_tx);
    Ok(Arc::new(DeployedFromIr {
        contract_address,
        call_tx,
        ir: ir.inner.clone(),
    }))
}

/// Attach to an already-deployed contract described by a parsed
/// [`RuntimeIrHandle`]. Verifies the on-chain operations table
/// matches the IR's circuit set.
#[uniffi::export(async_runtime = "tokio")]
pub async fn find_deployed_from_ir(
    ir: Arc<RuntimeIrHandle>,
    providers: Arc<ContractProviders>,
    witnesses: Box<dyn Witnesses>,
    options: FindFromIrOptions,
) -> Result<Arc<DeployedFromIr>, RuntimeError> {
    let address = options
        .contract_address
        .into_rust()
        .map_err(RuntimeError::from)?;
    let private_state_id = options
        .private_state_id
        .map(moonproof_runtime::PrivateStateId::new);
    let initial_private_state_bytes = match options.initial_private_state_json {
        None => None,
        Some(json) => Some(json.into_bytes()),
    };
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };

    let executable = Arc::new(IrExecutable::new(
        ir.inner.clone(),
        Arc::new(WitnessesAdapter { inner: witnesses }),
    ));

    let find_opts = FindDeployedContractOptions {
        contract_address: address,
        private_state_id,
        initial_private_state_bytes,
        signing_key,
    };

    let mut rng = OsRng;
    let found = find_deployed_contract(&mut rng, executable, providers.inner.clone(), find_opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("find_deployed_from_ir failed: {e}"),
        })?;

    let contract_address = *found.call_tx.contract_address();
    let call_tx = Arc::new(found.call_tx);
    Ok(Arc::new(DeployedFromIr {
        contract_address,
        call_tx,
        ir: ir.inner.clone(),
    }))
}
