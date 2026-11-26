//! Lifecycle entry points + `CompiledContract` / `DeployedContract` /
//! `ContractCalls` staged pipeline.
//!
//! Mirrors `packages/node/src/contract.rs`. The host pattern:
//!
//! ```ignore
//! let compiled = compile_contract(runtime_ir_cbor_bytes, witnesses)?;
//! let deployed = deploy_contract(compiled, providers, options).await?;
//! let calls = deployed.calls();
//! let finalized = calls.call(circuit_id, args, options).await?;
//! ```
//!
//! `Witnesses` and `RuntimeValue` are runtime-ffi types — `UniFFI` binds
//! them once per host language so the same `Witnesses` impl + same
//! `RuntimeValue` cases work both inside `IrExecutable` (runtime-ffi)
//! and across `compile_contract` / `ContractCalls.call` (sdk-ffi).

use std::sync::Arc;

use crate::runtime_value::into_ir_value;
use crate::runtime_value::RuntimeValue;
use crate::witnesses::Witnesses;
use crate::witnesses::WitnessesAdapter;
use moonproof_contracts as host;
use moonproof_contracts::Contract as HostContract;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_runtime::IrExecutable;
use rand::rngs::OsRng;

use crate::providers::{
    ContractAddressBytes, ContractProviders, FinalizedTx, ProvenTx, RuntimeError, SigningKeyBytes,
    UnprovenTx,
};
use crate::types::{CircuitId, FinalizedTxData};

// =============================================================================
// Helpers
// =============================================================================

fn timestamp_secs(secs: u64) -> Timestamp {
    Timestamp::from_secs(secs)
}

fn lower_value(
    v: RuntimeValue,
    ctx: &'static str,
) -> Result<moonproof_runtime_ir::RuntimeValue, RuntimeError> {
    into_ir_value(v).map_err(|e| RuntimeError::Runtime {
        details: format!("{ctx}: {e}"),
    })
}

fn opt_lower_value(
    v: Option<RuntimeValue>,
    ctx: &'static str,
) -> Result<Option<moonproof_runtime_ir::RuntimeValue>, RuntimeError> {
    v.map(|x| lower_value(x, ctx)).transpose()
}

// =============================================================================
// Options records
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct PersistentStateInit {
    pub private_state_id: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, uniffi::Record)]
pub struct DeployOptions {
    pub constructor_args: RuntimeValue,
    pub initial_private_state: RuntimeValue,
    pub signing_key: Option<SigningKeyBytes>,
    pub current_time_secs: u64,
    pub network_id: String,
    pub persistent_state: Option<PersistentStateInit>,
}

#[derive(Clone, uniffi::Record)]
pub struct CallOptions {
    pub current_time_secs: u64,
    pub network_id: String,
    /// Override the circuit's initial private state. `None` loads from
    /// the dispatcher's bound `private_state_id` via the provider.
    pub initial_private_state: Option<RuntimeValue>,
}

#[derive(Clone, uniffi::Record)]
pub struct FindDeployedContractOptions {
    pub contract_address: ContractAddressBytes,
    pub signing_key: Option<SigningKeyBytes>,
    pub private_state_id: Option<String>,
    pub initial_private_state_bytes: Option<Vec<u8>>,
}

// =============================================================================
// Call-tx result records
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct UnsubmittedCallTxData {
    pub circuit_result: RuntimeValue,
    pub next_private_state: RuntimeValue,
    pub next_contract_state_bytes: Vec<u8>,
    pub input_bytes: Vec<u8>,
    pub output_bytes: Vec<u8>,
    pub unproven_tx_bytes: Vec<u8>,
}

#[derive(Clone, uniffi::Record)]
pub struct FinalizedCallTxData {
    pub circuit_result: RuntimeValue,
    pub next_private_state: RuntimeValue,
    pub next_contract_state_bytes: Vec<u8>,
    pub input_bytes: Vec<u8>,
    pub output_bytes: Vec<u8>,
    pub finalized: FinalizedTxData,
}

fn ser_tagged<T>(value: &T, ctx: &'static str) -> Result<Vec<u8>, RuntimeError>
where
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
{
    let mut out = Vec::with_capacity(256);
    moonproof_ledger::serialize::tagged_serialize(value, &mut out).map_err(|e| {
        RuntimeError::Runtime {
            details: format!("{ctx} serialize: {e}"),
        }
    })?;
    Ok(out)
}

fn ser_aligned(
    av: &moonproof_ledger::base_crypto::fab::AlignedValue,
) -> Result<Vec<u8>, RuntimeError> {
    ser_tagged(av, "AlignedValue")
}

fn project_unsubmitted(
    data: &host::tx_model::UnsubmittedCallTxData,
) -> Result<UnsubmittedCallTxData, RuntimeError> {
    Ok(UnsubmittedCallTxData {
        circuit_result: data.result.private.result.clone().into(),
        next_private_state: data.result.private.next_private_state.clone().into(),
        next_contract_state_bytes: ser_tagged(
            &data.result.public.next_contract_state,
            "ContractState",
        )?,
        input_bytes: ser_aligned(&data.result.private.input)?,
        output_bytes: ser_aligned(&data.result.private.output)?,
        unproven_tx_bytes: data.tx.unproven_tx.to_tagged_bytes().map_err(|e| {
            RuntimeError::Runtime {
                details: format!("UnprovenTx serialize: {e}"),
            }
        })?,
    })
}

fn project_finalized(
    data: host::tx_model::FinalizedCallTxData,
) -> Result<FinalizedCallTxData, RuntimeError> {
    Ok(FinalizedCallTxData {
        circuit_result: data.result.private.result.into(),
        next_private_state: data.result.private.next_private_state.into(),
        next_contract_state_bytes: ser_tagged(
            &data.result.public.next_contract_state,
            "ContractState",
        )?,
        input_bytes: ser_aligned(&data.result.private.input)?,
        output_bytes: ser_aligned(&data.result.private.output)?,
        finalized: data.finalized.into(),
    })
}

// =============================================================================
// CompiledContract — sync wrapper around the IR executable + witness
// adapter. Constructed from the codegen-emitted contract's
// `runtime_ir_cbor_bytes` + `witnesses_callback` fields. UniFFI's
// callback-interface trait is `Send + Sync` so no two-step ctor is
// needed (unlike napi where `Function<'_>` is `!Send`); the API still
// mirrors napi for cross-host consistency.
// =============================================================================

#[derive(uniffi::Object)]
pub struct CompiledContract {
    pub(crate) inner: Arc<IrExecutable<WitnessesAdapter>>,
}

#[uniffi::export]
impl CompiledContract {
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        runtime_ir_cbor_bytes: Vec<u8>,
        witnesses: Arc<dyn Witnesses>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let adapter = Arc::new(WitnessesAdapter::new(witnesses));
        let exec = IrExecutable::from_cbor_slice(&runtime_ir_cbor_bytes, adapter).map_err(|e| {
            RuntimeError::Runtime {
                details: format!("IrExecutable::from_cbor_slice: {e}"),
            }
        })?;
        Ok(Arc::new(Self {
            inner: Arc::new(exec),
        }))
    }

    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.inner
            .provable_circuit_ids()
            .into_iter()
            .map(|c| c.as_str().to_owned())
            .collect()
    }
}

// =============================================================================
// DeployedContract — single class collapsing the host's Deployed /
// Found enum.
// =============================================================================

#[derive(uniffi::Object)]
pub struct DeployedContract {
    pub(crate) inner: Arc<HostContract<WitnessesAdapter>>,
}

#[uniffi::export]
impl DeployedContract {
    pub fn is_deployed(&self) -> bool {
        self.inner.is_deployed()
    }

    pub fn is_joined(&self) -> bool {
        self.inner.is_found()
    }

    pub fn contract_address_bytes(&self) -> ContractAddressBytes {
        let addr = self.inner.contract_address();
        ContractAddressBytes {
            bytes: addr.0 .0.to_vec(),
        }
    }

    pub fn initial_contract_state_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        ser_tagged(self.inner.initial_contract_state(), "ContractState")
    }

    pub fn signing_key_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        ser_tagged(self.inner.signing_key(), "SigningKey")
    }

    pub fn finalized_deploy_tx(&self) -> FinalizedTxData {
        self.inner.finalized_deploy_tx().clone().into()
    }

    pub fn calls(&self) -> Arc<ContractCalls> {
        let calls: host::ContractCalls<WitnessesAdapter> = match &*self.inner {
            HostContract::Deployed { calls, .. } | HostContract::Found { calls, .. } => {
                Clone::clone(calls)
            }
        };
        Arc::new(ContractCalls {
            inner: Arc::new(calls),
        })
    }

    /// Initial private state set at deploy time. `None` on the join
    /// path.
    pub fn initial_private_state(&self) -> Option<RuntimeValue> {
        match &*self.inner {
            HostContract::Deployed {
                initial_private_state,
                ..
            } => Some(initial_private_state.clone().into()),
            HostContract::Found { .. } => None,
        }
    }

    /// Tagged-serialized unproven deploy tx. `None` on the join path.
    pub fn unproven_tx_bytes(&self) -> Result<Option<Vec<u8>>, RuntimeError> {
        match &*self.inner {
            HostContract::Deployed { unproven_tx, .. } => match unproven_tx.as_ref() {
                Some(tx) => Ok(Some(tx.to_tagged_bytes().map_err(|e| {
                    RuntimeError::Runtime {
                        details: format!("UnprovenTx serialize: {e}"),
                    }
                })?)),
                None => Ok(None),
            },
            HostContract::Found { .. } => Ok(None),
        }
    }
}

// =============================================================================
// ContractCalls — staged call-tx pipeline
// =============================================================================

#[derive(uniffi::Object)]
pub struct ContractCalls {
    pub(crate) inner: Arc<host::ContractCalls<WitnessesAdapter>>,
}

impl ContractCalls {
    fn host_call_options(opts: CallOptions) -> Result<host::CallOptions, RuntimeError> {
        Ok(host::CallOptions {
            current_time: timestamp_secs(opts.current_time_secs),
            network_id: opts.network_id,
            fee_balancing: None,
            initial_private_state: opt_lower_value(
                opts.initial_private_state,
                "CallOptions.initial_private_state",
            )?,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
            pre_submit: None,
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ContractCalls {
    /// One-shot: build → prove → balance → submit → wait.
    pub async fn call(
        &self,
        circuit_id: CircuitId,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<FinalizedCallTxData, RuntimeError> {
        let call_opts = Self::host_call_options(options)?;
        let args_value = lower_value(args, "ContractCalls.call args")?;
        let id = host::types::CircuitId::new(circuit_id.value);
        let inner = self.inner.clone();
        let mut rng = OsRng;
        let finalized = Box::pin(inner.call(&mut rng, id, args_value, call_opts))
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.call: {e}"),
            })?;
        project_finalized(finalized)
    }

    /// Stage 1 — build an unproven call tx.
    pub async fn build_unproven(
        &self,
        circuit_id: CircuitId,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<UnsubmittedCallTxData, RuntimeError> {
        let call_opts = Self::host_call_options(options)?;
        let args_value = lower_value(args, "ContractCalls.build_unproven args")?;
        let id = host::types::CircuitId::new(circuit_id.value);
        let inner = self.inner.clone();
        let mut rng = OsRng;
        let unsubmitted = Box::pin(inner.build_unproven(&mut rng, id, args_value, call_opts))
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.build_unproven: {e}"),
            })?;
        project_unsubmitted(&unsubmitted)
    }

    /// Stage 2 — proof generation.
    pub async fn prove(&self, unproven: Arc<UnprovenTx>) -> Result<Arc<ProvenTx>, RuntimeError> {
        let owned = unproven.into_runtime();
        let inner = self.inner.clone();
        let proven = inner
            .prove(owned)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.prove: {e}"),
            })?;
        Ok(ProvenTx::from_runtime(proven))
    }

    /// Stage 3 — balance fees + seal. `ttl_ms = None` uses the wallet
    /// provider's default TTL.
    pub async fn balance(
        &self,
        proven: Arc<ProvenTx>,
        ttl_ms: Option<i64>,
    ) -> Result<Arc<FinalizedTx>, RuntimeError> {
        let owned = proven.into_runtime();
        let inner = self.inner.clone();
        let finalized = inner
            .balance(owned, ttl_ms)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.balance: {e}"),
            })?;
        Ok(FinalizedTx::from_runtime(finalized))
    }

    /// Stage 4 (fire-and-forget) — submit, return the chain-assigned tx
    /// id without waiting for finalization.
    pub async fn submit(&self, tx: Arc<FinalizedTx>) -> Result<String, RuntimeError> {
        let owned = tx.into_runtime();
        let inner = self.inner.clone();
        let tx_id = inner
            .submit(owned)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.submit: {e}"),
            })?;
        Ok(tx_id.0)
    }

    /// Block until the indexer reports the tx as finalized.
    pub async fn wait_for_finalization(
        &self,
        tx_id: String,
    ) -> Result<FinalizedTxData, RuntimeError> {
        let id = host::types::TransactionId(tx_id);
        let inner = self.inner.clone();
        let finalized =
            inner
                .wait_for_finalization(&id)
                .await
                .map_err(|e| RuntimeError::Runtime {
                    details: format!("ContractCalls.wait_for_finalization: {e}"),
                })?;
        Ok(finalized.into())
    }

    /// Stage 4 (one-shot) — submit + wait.
    pub async fn submit_and_wait(
        &self,
        tx: Arc<FinalizedTx>,
    ) -> Result<FinalizedTxData, RuntimeError> {
        let owned = tx.into_runtime();
        let inner = self.inner.clone();
        let finalized = inner
            .submit_and_wait(owned)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("ContractCalls.submit_and_wait: {e}"),
            })?;
        Ok(finalized.into())
    }
}

// =============================================================================
// Lifecycle entry points — free fns
// =============================================================================

/// Compile a runtime-ir.cbor + witness dispatcher into a reusable
/// `CompiledContract` handle. Convenience over `CompiledContract::new`.
#[uniffi::export]
pub fn compile_contract(
    runtime_ir_cbor_bytes: Vec<u8>,
    witnesses: Arc<dyn Witnesses>,
) -> Result<Arc<CompiledContract>, RuntimeError> {
    CompiledContract::new(runtime_ir_cbor_bytes, witnesses)
}

/// Deploy a contract. Returns a [`DeployedContract`] whose
/// `is_deployed()` is `true`. Deploy-only fields (initial private
/// state, unproven tx) are populated.
#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_contract(
    compiled: Arc<CompiledContract>,
    providers: Arc<ContractProviders>,
    options: DeployOptions,
) -> Result<Arc<DeployedContract>, RuntimeError> {
    let executable = compiled.inner.clone();
    let constructor_args = lower_value(options.constructor_args, "DeployOptions.constructor_args")?;
    let initial_private_state = lower_value(
        options.initial_private_state,
        "DeployOptions.initial_private_state",
    )?;
    let signing_key = options
        .signing_key
        .map(|k| k.into_rust())
        .transpose()
        .map_err(RuntimeError::from)?;
    let host_opts = host::DeployOptions {
        constructor_args,
        initial_private_state,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: timestamp_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state: options.persistent_state.map(|p| {
            (
                host::types::PrivateStateId::new(p.private_state_id),
                p.bytes,
            )
        }),
        fee_balancing: None,
        register_circuits: None,
    };
    let providers_arc = providers.inner.clone();
    let mut rng = OsRng;
    let deployed = Box::pin(host::deploy_contract(
        &mut rng,
        executable,
        providers_arc,
        host_opts,
    ))
    .await
    .map_err(|e| RuntimeError::Runtime {
        details: format!("deploy_contract: {e}"),
    })?;
    Ok(Arc::new(DeployedContract {
        inner: Arc::new(deployed),
    }))
}

/// Look up a deployed contract by address, verify its on-chain
/// operations match the compiled contract's verifier keys, and return a
/// [`DeployedContract`] whose `is_joined()` is `true`. Deploy-only
/// fields are `None` on this path.
#[uniffi::export(async_runtime = "tokio")]
pub async fn find_deployed_contract(
    compiled: Arc<CompiledContract>,
    providers: Arc<ContractProviders>,
    options: FindDeployedContractOptions,
) -> Result<Arc<DeployedContract>, RuntimeError> {
    let executable = compiled.inner.clone();
    let address = options
        .contract_address
        .into_rust()
        .map_err(RuntimeError::from)?;
    let signing_key = options
        .signing_key
        .map(|k| k.into_rust())
        .transpose()
        .map_err(RuntimeError::from)?;
    let host_opts = host::FindDeployedContractOptions {
        contract_address: address,
        signing_key,
        private_state_id: options
            .private_state_id
            .map(host::types::PrivateStateId::new),
        initial_private_state_bytes: options.initial_private_state_bytes,
    };
    let providers_arc = providers.inner.clone();
    let mut rng = OsRng;
    let found = host::find_deployed_contract(&mut rng, executable, providers_arc, host_opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("find_deployed_contract: {e}"),
        })?;
    Ok(Arc::new(DeployedContract {
        inner: Arc::new(found),
    }))
}
