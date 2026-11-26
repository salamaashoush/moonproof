//! Lifecycle entry points + `Contract` handle + `ContractCalls`
//! dispatcher + per-circuit / per-contract maintenance interfaces.
//!
//! Wraps [`moonproof_contracts::deploy_contract`] /
//! [`moonproof_contracts::find_deployed_contract`] and the
//! [`moonproof_contracts::Contract<W>`] enum. The host's enum has two
//! variants (`Deployed` / `Found`); on the napi seam we collapse them
//! into a single [`Contract`] class with `is_deployed()` /
//! `is_joined()` discriminants and `Option<...>` getters for the
//! deploy-only fields. Naming aligns with the JS verbs: deploy → call
//! `deployContract`, attach to existing → call `findDeployedContract`
//! ("joined" reads more naturally JS-side than "found").
//!
//! `RuntimeValue` rides as native JS types (see [`crate::runtime_value`]).
//! Witnesses are supplied via a synchronous JS callback (see
//! [`crate::witnesses`]). Cross-class identity for transaction phases
//! (`UnprovenTx` / `ProvenTx` / `FinalizedTx`) is handled by the `*In`
//! extractor pattern in [`crate::callbacks`].

use std::sync::Arc;

use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_contracts as host;
use moonproof_contracts::Contract as RtContract;
use moonproof_runtime::ir_executable::IrExecutable;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;

use crate::callbacks::{FinalizedTx, FinalizedTxIn, ProvenTx, ProvenTxIn, UnprovenTxIn};
use crate::maintenance::{FinalizedTxData, MaintenanceFeeBalancingConfig};
use crate::providers::ContractProviders;
use crate::runtime_value::RuntimeValue;
use crate::witnesses::{build_witness_adapter, WitnessAdapter, WitnessInvokeArgs, WitnessInvocation};

// =====================================================================
// Helpers — tagged-serialize / deserialize
// =====================================================================

fn de_address(
    bytes: &[u8],
) -> Result<moonproof_ledger::coin_structure::contract::ContractAddress> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(moonproof_ledger::coin_structure::contract::ContractAddress(
            moonproof_ledger::base_crypto::hash::HashOutput(arr),
        ));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn de_signing_key(bytes: &[u8]) -> Result<SigningKey> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("SigningKey deserialize: {e}")))
}

fn ser_tagged<T>(value: &T, ctx: &'static str) -> Result<Buffer>
where
    T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged,
{
    let mut out = Vec::with_capacity(256);
    tagged_serialize(value, &mut out)
        .map_err(|e| Error::from_reason(format!("{ctx} serialize: {e}")))?;
    Ok(Buffer::from(out))
}

fn ser_aligned(av: &moonproof_ledger::base_crypto::fab::AlignedValue) -> Result<Buffer> {
    ser_tagged(av, "AlignedValue")
}

fn ser_address(addr: &moonproof_ledger::coin_structure::contract::ContractAddress) -> Buffer {
    Buffer::from(addr.0 .0.to_vec())
}

fn timestamp_secs(secs: i64) -> Timestamp {
    Timestamp::from_secs(u64::try_from(secs.max(0)).unwrap_or(0))
}

fn unwrap_arc<T: Clone>(arc: Arc<T>) -> T {
    match Arc::try_unwrap(arc) {
        Ok(v) => v,
        Err(arc) => (*arc).clone(),
    }
}

// =====================================================================
// Options records
// =====================================================================

/// Initial private-state slot persisted on successful deploy. The
/// caller pre-serializes the state bytes — same convention as the
/// host crate (keeps the runtime serde-format-agnostic).
#[napi(object)]
pub struct PersistentStateInit {
    pub private_state_id: String,
    pub bytes: Buffer,
}

/// Configuration for [`deploy_contract`].
#[napi(object)]
pub struct DeployOptions {
    /// Constructor arguments. `null` for no-arg constructors.
    pub constructor_args: RuntimeValue,
    /// Initial private state the constructor runs against. `null` for
    /// stateless contracts.
    pub initial_private_state: RuntimeValue,
    /// Tagged-serialized signing key for the contract's maintenance
    /// authority. Pass `null` to sample a fresh key.
    pub signing_key_bytes: Option<Buffer>,
    /// Chain-tip timestamp (secs). Intent TTL = `current + 1h`.
    pub current_time_secs: i64,
    /// Network id label (e.g. `"local-test"`, `"TestNet"`).
    pub network_id_label: String,
    /// Optional initial private-state slot persisted on success.
    pub persistent_state: Option<PersistentStateInit>,
}

/// Per-circuit options for [`ContractCalls::call`] /
/// [`ContractCalls::build_unproven`].
#[napi(object)]
pub struct CallOptions {
    /// Chain-tip timestamp (secs). Used for the call's TTL + the
    /// circuit's `tblock` context value.
    pub current_time_secs: i64,
    pub network_id_label: String,
    /// Override the circuit's initial private state. `null` loads from
    /// the dispatcher's bound `private_state_id` via the provider.
    pub initial_private_state: Option<RuntimeValue>,
}

/// Configuration for [`find_deployed_contract`].
#[napi(object)]
pub struct FindDeployedContractOptions {
    pub contract_address_bytes: Buffer,
    /// Tagged-serialized signing key. `null` keeps the existing stored
    /// key (or samples a fresh one when no key is stored yet).
    pub signing_key_bytes: Option<Buffer>,
    /// Bind a private-state id for follow-up calls. `null` for
    /// stateless contracts.
    pub private_state_id: Option<String>,
    /// Caller-supplied initial private-state bytes. Requires
    /// `private_state_id`.
    pub initial_private_state_bytes: Option<Buffer>,
}

// =====================================================================
// Call-tx result records
// =====================================================================

/// Output of [`ContractCalls::build_unproven`] — the unproven tx and
/// the off-chain circuit result. Reconstruct
/// [`UnprovenTx`](crate::callbacks::UnprovenTx) via
/// `UnprovenTx.fromBytes(unprovenTxBytes)` for the staged
/// [`ContractCalls::prove`] handoff.
#[napi(object)]
pub struct UnsubmittedCallTxData {
    /// Circuit return value.
    pub circuit_result: RuntimeValue,
    /// Rotated private state — caller threads into the next call.
    pub next_private_state: RuntimeValue,
    /// Tagged-serialized post-execution `ContractState`.
    pub next_contract_state_bytes: Buffer,
    /// Tagged-serialized circuit input (`AlignedValue`).
    pub input_bytes: Buffer,
    /// Tagged-serialized circuit output (`AlignedValue`).
    pub output_bytes: Buffer,
    /// Tagged-serialized unproven transaction. Hand to
    /// `UnprovenTx.fromBytes` for [`ContractCalls::prove`].
    pub unproven_tx_bytes: Buffer,
}

/// Output of [`ContractCalls::call`] — the off-chain circuit result
/// plus the finalized-tx observation.
#[napi(object)]
pub struct FinalizedCallTxData {
    pub circuit_result: RuntimeValue,
    pub next_private_state: RuntimeValue,
    pub next_contract_state_bytes: Buffer,
    pub input_bytes: Buffer,
    pub output_bytes: Buffer,
    pub finalized: FinalizedTxData,
}

fn project_unsubmitted(
    data: &host::tx_model::UnsubmittedCallTxData,
) -> Result<UnsubmittedCallTxData> {
    Ok(UnsubmittedCallTxData {
        circuit_result: RuntimeValue(data.result.private.result.clone()),
        next_private_state: RuntimeValue(data.result.private.next_private_state.clone()),
        next_contract_state_bytes: ser_tagged(
            &data.result.public.next_contract_state,
            "ContractState",
        )?,
        input_bytes: ser_aligned(&data.result.private.input)?,
        output_bytes: ser_aligned(&data.result.private.output)?,
        unproven_tx_bytes: data
            .tx
            .unproven_tx
            .to_tagged_bytes()
            .map(Buffer::from)
            .map_err(|e| Error::from_reason(e.to_string()))?,
    })
}

fn project_finalized(
    data: host::tx_model::FinalizedCallTxData,
) -> Result<FinalizedCallTxData> {
    Ok(FinalizedCallTxData {
        circuit_result: RuntimeValue(data.result.private.result),
        next_private_state: RuntimeValue(data.result.private.next_private_state),
        next_contract_state_bytes: ser_tagged(
            &data.result.public.next_contract_state,
            "ContractState",
        )?,
        input_bytes: ser_aligned(&data.result.private.input)?,
        output_bytes: ser_aligned(&data.result.private.output)?,
        finalized: data.finalized.into(),
    })
}

// =====================================================================
// CompiledContract — sync wrapper around the IR executable + witness
// adapter. Constructed from the codegen-emitted Contract's
// `runtimeIrCborBytes` + `witnessesCallback` fields. Lifecycle fns
// take `&CompiledContract` so the !Send `Function` doesn't have to
// cross any await.
// =====================================================================

/// Compiled-contract handle. Construct once from the codegen-emitted
/// `Contract<PS, W>`'s `runtimeIrCborBytes` + `witnessesCallback`
/// fields, then pass the same instance to [`deploy_contract`] /
/// [`find_deployed_contract`].
///
/// The two-step API (sync construction + async lifecycle) is forced
/// by napi-rs: the JS callback type `Function<'_>` is `!Send` so it
/// can't ride into an async future — but a class wrapping the
/// already-converted threadsafe-function adapter is Send-friendly.
#[napi]
pub struct CompiledContract {
    inner: Arc<IrExecutable<WitnessAdapter>>,
}

#[napi]
impl CompiledContract {
    /// Compile from the codegen-emitted contract's `runtimeIrCborBytes`
    /// + `witnessesCallback` fields. The resulting handle is
    /// reusable: pass it to both [`deploy_contract`] and
    /// [`find_deployed_contract`] as needed.
    #[napi(constructor)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        runtime_ir_cbor_bytes: Uint8Array,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        witnesses_callback: Function<'_, WitnessInvokeArgs, WitnessInvocation>,
    ) -> Result<Self> {
        let adapter = build_witness_adapter(&witnesses_callback)?;
        let exec = IrExecutable::from_cbor_slice(runtime_ir_cbor_bytes.as_ref(), adapter)
            .map_err(|e| Error::from_reason(format!("IrExecutable::from_cbor_slice: {e}")))?;
        Ok(Self {
            inner: Arc::new(exec),
        })
    }

    /// Names of the IR's provable circuits (exported AND
    /// proof-bearing).
    #[napi]
    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.inner
            .provable_circuit_ids()
            .into_iter()
            .map(|c| c.as_str().to_owned())
            .collect()
    }
}

// =====================================================================
// DeployedContract — single class collapsing the host's Deployed /
// Found enum. Renamed from `Contract` to avoid name-clash with the
// codegen-emitted `Contract<PS, W>` class in user projects.
// =====================================================================

/// Handle to a deployed (or attached-to-existing) contract. Variants
/// are surfaced via [`is_deployed`](Self::is_deployed) /
/// [`is_joined`](Self::is_joined); deploy-only fields return `null` on
/// the join path.
#[napi]
pub struct DeployedContract {
    inner: Arc<RtContract<WitnessAdapter>>,
}

#[napi]
impl DeployedContract {
    /// `true` when this handle was produced by [`deploy_contract`].
    #[napi]
    pub fn is_deployed(&self) -> bool {
        self.inner.is_deployed()
    }

    /// `true` when this handle was produced by
    /// [`find_deployed_contract`] (i.e. the caller "joined" an
    /// already-deployed contract).
    #[napi]
    pub fn is_joined(&self) -> bool {
        self.inner.is_found()
    }

    /// Bound contract address — raw 32-byte representation.
    #[napi]
    pub fn contract_address_bytes(&self) -> Buffer {
        ser_address(self.inner.contract_address())
    }

    /// Tagged-serialized initial `ContractState` recorded at deploy
    /// time. Wrap with `ContractStateHandle.fromBytes(bytes)`
    /// (`@moonproof/runtime`) to read ledger fields.
    #[napi]
    pub fn initial_contract_state_bytes(&self) -> Result<Buffer> {
        ser_tagged(self.inner.initial_contract_state(), "ContractState")
    }

    /// Tagged-serialized signing key (the contract's maintenance
    /// authority).
    #[napi]
    pub fn signing_key_bytes(&self) -> Result<Buffer> {
        ser_tagged(self.inner.signing_key(), "SigningKey")
    }

    /// Finalized tx data of the deploy that produced this contract.
    #[napi]
    pub fn finalized_deploy_tx(&self) -> FinalizedTxData {
        self.inner.finalized_deploy_tx().clone().into()
    }

    /// Per-circuit call dispatcher.
    #[napi]
    pub fn calls(&self) -> ContractCalls {
        let calls: host::ContractCalls<WitnessAdapter> = match &*self.inner {
            RtContract::Deployed { calls, .. } | RtContract::Found { calls, .. } => {
                Clone::clone(calls)
            }
        };
        ContractCalls {
            inner: Arc::new(calls),
        }
    }

    /// Per-circuit verifier-key maintenance interface, if the circuit
    /// id matches one declared on the contract.
    #[napi]
    pub fn circuit_maintenance_tx(&self, circuit_id: String) -> Option<CircuitMaintenanceTx> {
        let id = host::types::CircuitId::new(circuit_id);
        self.inner
            .circuit_maintenance_tx()
            .get(&id)
            .cloned()
            .map(|inner| CircuitMaintenanceTx { inner })
    }

    /// Contract-level maintenance interface (replace authority).
    #[napi]
    pub fn contract_maintenance_tx(&self) -> ContractMaintenanceTx {
        ContractMaintenanceTx {
            inner: self.inner.contract_maintenance_tx().clone(),
        }
    }

    // -----------------------------------------------------------------
    // Deploy-only fields — null on the join path.
    // -----------------------------------------------------------------

    /// Initial private state set at deploy time. `null` on the join
    /// path.
    #[napi]
    pub fn initial_private_state(&self) -> Option<RuntimeValue> {
        match &*self.inner {
            RtContract::Deployed {
                initial_private_state,
                ..
            } => Some(RuntimeValue(initial_private_state.clone())),
            RtContract::Found { .. } => None,
        }
    }

    /// Tagged-serialized unproven deploy tx. `null` on the join path
    /// (the deploy already happened — there is no fresh unproven tx
    /// in hand).
    #[napi]
    pub fn unproven_tx_bytes(&self) -> Result<Option<Buffer>> {
        match &*self.inner {
            RtContract::Deployed { unproven_tx, .. } => match unproven_tx.as_ref() {
                Some(tx) => Ok(Some(Buffer::from(
                    tx.to_tagged_bytes()
                        .map_err(|e| Error::from_reason(e.to_string()))?,
                ))),
                None => Ok(None),
            },
            RtContract::Found { .. } => Ok(None),
        }
    }

    /// Tagged-serialized shielded coins minted at deploy time. `null`
    /// on the join path.
    #[napi]
    pub fn new_coins_bytes(&self) -> Result<Option<Vec<Buffer>>> {
        match &*self.inner {
            RtContract::Deployed { new_coins, .. } => {
                let mut out = Vec::with_capacity(new_coins.len());
                for c in new_coins {
                    out.push(ser_tagged(c, "ShieldedCoinInfo")?);
                }
                Ok(Some(out))
            }
            RtContract::Found { .. } => Ok(None),
        }
    }
}

// =====================================================================
// ContractCalls — staged call-tx pipeline
// =====================================================================

/// Per-contract call dispatcher. Each method maps to a stage of the
/// host's [`moonproof_contracts::ContractCalls`] pipeline.
#[napi]
pub struct ContractCalls {
    inner: Arc<host::ContractCalls<WitnessAdapter>>,
}

#[napi]
impl ContractCalls {
    fn build_call_options(opts: CallOptions) -> host::CallOptions {
        host::CallOptions {
            current_time: timestamp_secs(opts.current_time_secs),
            network_id: opts.network_id_label,
            fee_balancing: None,
            initial_private_state: opts.initial_private_state.map(|v| v.0),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
            pre_submit: None,
        }
    }

    /// One-shot: build → prove → balance → submit → wait. Returns the
    /// circuit result + finalized tx data.
    #[napi]
    pub async fn call(
        &self,
        circuit_id: String,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<FinalizedCallTxData> {
        let call_opts = Self::build_call_options(options);
        let inner = self.inner.clone();
        let mut rng = OsRng;
        let id = host::types::CircuitId::new(circuit_id);
        let finalized = Box::pin(inner.call(&mut rng, id, args.0, call_opts))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        project_finalized(finalized)
    }

    /// Stage 1 — build an unproven call tx. No proof is computed; no
    /// network calls are made beyond the public-data fetch needed for
    /// circuit execution. Hand `unprovenTxBytes` to
    /// `UnprovenTx.fromBytes` for the [`Self::prove`] handoff.
    #[napi]
    pub async fn build_unproven(
        &self,
        circuit_id: String,
        args: RuntimeValue,
        options: CallOptions,
    ) -> Result<UnsubmittedCallTxData> {
        let call_opts = Self::build_call_options(options);
        let inner = self.inner.clone();
        let mut rng = OsRng;
        let id = host::types::CircuitId::new(circuit_id);
        let unsubmitted = Box::pin(inner.build_unproven(&mut rng, id, args.0, call_opts))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        project_unsubmitted(&unsubmitted)
    }

    /// Stage 2 — hand the unproven tx to the proof provider. Apply
    /// any pre-prove balancing (e.g. shielded balancer) to the
    /// `UnprovenTx` before passing it in.
    #[napi(ts_args_type = "unproven: UnprovenTx")]
    pub async fn prove(&self, unproven: UnprovenTxIn) -> Result<ProvenTx> {
        let inner = self.inner.clone();
        let owned = unwrap_arc(unproven.0);
        let proven = inner
            .prove(owned)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(ProvenTx::wrap(Arc::new(proven)))
    }

    /// Stage 3 — balance fees + seal. `ttlMs = null` uses the wallet
    /// provider's default TTL (typically chain-now + 1h).
    #[napi(ts_args_type = "proven: ProvenTx, ttlMs?: number | undefined | null")]
    pub async fn balance(
        &self,
        proven: ProvenTxIn,
        ttl_ms: Option<i64>,
    ) -> Result<FinalizedTx> {
        let inner = self.inner.clone();
        let owned = unwrap_arc(proven.0);
        let finalized = inner
            .balance(owned, ttl_ms)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(FinalizedTx::wrap(Arc::new(finalized)))
    }

    /// Stage 4 (fire-and-forget) — submit the finalized tx, return
    /// the chain-assigned tx id without waiting for finalization.
    #[napi(ts_args_type = "tx: FinalizedTx")]
    pub async fn submit(&self, tx: FinalizedTxIn) -> Result<String> {
        let inner = self.inner.clone();
        let owned = unwrap_arc(tx.0);
        let tx_id = inner
            .submit(owned)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(tx_id.0)
    }

    /// Block until the indexer reports the tx as finalized.
    #[napi]
    pub async fn wait_for_finalization(&self, tx_id: String) -> Result<FinalizedTxData> {
        let inner = self.inner.clone();
        let id = host::types::TransactionId(tx_id);
        let finalized = inner
            .wait_for_finalization(&id)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(finalized.into())
    }

    /// Stage 4 (one-shot) — submit + wait.
    #[napi(ts_args_type = "tx: FinalizedTx")]
    pub async fn submit_and_wait(&self, tx: FinalizedTxIn) -> Result<FinalizedTxData> {
        let inner = self.inner.clone();
        let owned = unwrap_arc(tx.0);
        let finalized = inner
            .submit_and_wait(owned)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(finalized.into())
    }
}

// =====================================================================
// CircuitMaintenanceTx
// =====================================================================

#[napi]
pub struct CircuitMaintenanceTx {
    inner: host::CircuitMaintenanceTx,
}

#[napi]
impl CircuitMaintenanceTx {
    /// Insert a new verifier key for this circuit. Pass
    /// `feeBalancing = null` to skip dust fee balancing.
    #[napi]
    pub async fn insert_verifier_key(
        &self,
        new_vk_bytes: Buffer,
        current_time_secs: i64,
        network_id_label: String,
        fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
    ) -> Result<FinalizedTxData> {
        let opts = host::MaintenanceOptions {
            current_time: timestamp_secs(current_time_secs),
            network_id: network_id_label,
            fee_balancing: fee_balancing.map(|c| c.inner.clone()),
        };
        let new_vk = host::types::VerifierKey(new_vk_bytes.to_vec());
        let mut rng = OsRng;
        let inner = self.inner.clone();
        let finalized = Box::pin(inner.insert_verifier_key(&mut rng, new_vk, opts))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(finalized.into())
    }

    /// Remove the current verifier key.
    #[napi]
    pub async fn remove_verifier_key(
        &self,
        current_time_secs: i64,
        network_id_label: String,
        fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
    ) -> Result<FinalizedTxData> {
        let opts = host::MaintenanceOptions {
            current_time: timestamp_secs(current_time_secs),
            network_id: network_id_label,
            fee_balancing: fee_balancing.map(|c| c.inner.clone()),
        };
        let mut rng = OsRng;
        let inner = self.inner.clone();
        let finalized = inner
            .remove_verifier_key(&mut rng, opts)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(finalized.into())
    }
}

// =====================================================================
// ContractMaintenanceTx
// =====================================================================

#[napi]
pub struct ContractMaintenanceTx {
    inner: host::ContractMaintenanceTx,
}

#[napi]
impl ContractMaintenanceTx {
    /// Replace the contract's maintenance authority.
    #[napi]
    pub async fn replace_authority(
        &self,
        new_authority_bytes: Buffer,
        current_time_secs: i64,
        network_id_label: String,
        fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
    ) -> Result<FinalizedTxData> {
        let new_authority = de_signing_key(&new_authority_bytes)?;
        let opts = host::MaintenanceOptions {
            current_time: timestamp_secs(current_time_secs),
            network_id: network_id_label,
            fee_balancing: fee_balancing.map(|c| c.inner.clone()),
        };
        let mut rng = OsRng;
        let inner = self.inner.clone();
        let finalized = inner
            .replace_authority(&mut rng, new_authority, opts)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(finalized.into())
    }
}

// =====================================================================
// Lifecycle entry points
// =====================================================================

/// Deploy a contract.
///
/// Returns a [`DeployedContract`] whose
/// [`is_deployed`](DeployedContract::is_deployed) is `true`. Deploy-
/// only fields (initial private state, initial zswap local state,
/// unproven tx, new coins) are populated.
///
/// Construct `compiled` once via [`CompiledContract::new`] from the
/// codegen-emitted contract's `runtimeIrCborBytes` +
/// `witnessesCallback` fields; reuse for [`find_deployed_contract`]
/// against the same contract type.
#[napi]
pub async fn deploy_contract(
    compiled: &CompiledContract,
    providers: &ContractProviders,
    options: DeployOptions,
) -> Result<DeployedContract> {
    let executable = compiled.inner.clone();
    let host_opts = host::DeployOptions {
        constructor_args: options.constructor_args.0,
        initial_private_state: options.initial_private_state.0,
        signing_key: options
            .signing_key_bytes
            .as_ref()
            .map(|b| de_signing_key(b))
            .transpose()?,
        additional_coin_enc_public_key_mappings: None,
        current_time: timestamp_secs(options.current_time_secs),
        network_id: options.network_id_label,
        persistent_state: options.persistent_state.map(|p| {
            (
                host::types::PrivateStateId::new(p.private_state_id),
                p.bytes.to_vec(),
            )
        }),
        fee_balancing: None,
        register_circuits: None,
    };
    let providers_arc = providers.inner.clone();
    let mut rng = OsRng;
    let deployed = Box::pin(host::deploy_contract(&mut rng, executable, providers_arc, host_opts))
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(DeployedContract {
        inner: Arc::new(deployed),
    })
}

/// Look up a deployed contract by address, verify its on-chain
/// operations match the compiled contract's verifier keys, and return
/// a [`DeployedContract`] whose
/// [`is_joined`](DeployedContract::is_joined) is `true`. Deploy-only
/// fields are `null` on this path.
#[napi]
pub async fn find_deployed_contract(
    compiled: &CompiledContract,
    providers: &ContractProviders,
    options: FindDeployedContractOptions,
) -> Result<DeployedContract> {
    let executable = compiled.inner.clone();
    let address = de_address(&options.contract_address_bytes)?;
    let signing_key = options
        .signing_key_bytes
        .as_ref()
        .map(|b| de_signing_key(b))
        .transpose()?;
    let host_opts = host::FindDeployedContractOptions {
        contract_address: address,
        signing_key,
        private_state_id: options
            .private_state_id
            .map(host::types::PrivateStateId::new),
        initial_private_state_bytes: options
            .initial_private_state_bytes
            .map(|b| b.to_vec()),
    };
    let providers_arc = providers.inner.clone();
    let mut rng = OsRng;
    let found = host::find_deployed_contract(&mut rng, executable, providers_arc, host_opts)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(DeployedContract {
        inner: Arc::new(found),
    })
}

