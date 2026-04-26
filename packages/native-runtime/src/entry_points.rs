//! Runtime contract entry points — `deploy_from_ir`,
//! `find_deployed_from_ir`, and the `DeployedFromIr` handle.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_entry_points.rs`. Per RFC
//! 0001's *Dynamic contract loading via runtime-ir.json* section,
//! this is the cross-FFI primitive every contract flows through.
//! Hosts pass a parsed `RuntimeIrHandle`, supply a `JsWitnesses`
//! callback, and call deploy / find — the runtime interprets the IR
//! generically via `IrExecutable`, no per-contract Rust
//! specialization needed.

use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::find_deployed_contract::{
    find_deployed_contract, FindDeployedContractOptions,
};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::{
    CircuitId as RtCircuitId, FinalizedCallTxData, PrivateStateId as RtPrivateStateId,
};
use moonproof_runtime_ir::RuntimeIr;
use moonproof_runtime_ir_driver::{encode_literal, IrExecutable};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;
use serde_json::Value as JsonValue;

use crate::callbacks::JsWitnesses;
use crate::ir::RuntimeIrHandle;
use crate::maintenance::FinalizedTxData;
use crate::providers::ContractProviders;

// We can't directly access RuntimeIrHandle::inner; instead expose a
// small helper that the entry points use to grab a clone of the
// parsed RuntimeIr. This is added below as an `inner_ir()` method
// on RuntimeIrHandle (in src/ir.rs).

fn de_address(bytes: &[u8]) -> Result<ContractAddress> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn ser_address(addr: &ContractAddress) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(64);
    tagged_serialize(addr, &mut buf)
        .map_err(|e| Error::from_reason(format!("ContractAddress serialize: {e}")))?;
    Ok(Buffer::from(buf))
}

fn de_signing_key(bytes: &[u8]) -> Result<midnight_base_crypto::signatures::SigningKey> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("SigningKey deserialize: {e}")))
}

// ============================================================================
// Options / persistent state.
// ============================================================================

#[napi(object)]
pub struct PersistentStateEntry {
    pub private_state_id: String,
    pub serialized_state_bytes: Buffer,
}

#[napi(object)]
pub struct DeployFromIrOptions {
    pub constructor_args_json: String,
    pub initial_private_state_json: String,
    /// Tagged-serialized SigningKey, optional.
    pub signing_key_bytes: Option<Buffer>,
    pub current_time_secs: i64,
    pub network_id_label: String,
    pub persistent_state: Option<PersistentStateEntry>,
}

#[napi(object)]
pub struct FindFromIrOptions {
    /// Tagged-serialized ContractAddress.
    pub contract_address_bytes: Buffer,
    pub private_state_id: Option<String>,
    pub initial_private_state_json: Option<String>,
    pub signing_key_bytes: Option<Buffer>,
}

#[napi(object)]
pub struct CallFromIrOptions {
    pub current_time_secs: i64,
    pub network_id_label: String,
    pub initial_private_state_json: Option<String>,
}

#[napi(object)]
pub struct CallFromIrResult {
    pub finalized: FinalizedTxData,
    pub circuit_return_value_json: String,
}

impl CallFromIrResult {
    fn from_rust(v: FinalizedCallTxData<JsonValue, JsonValue>) -> Self {
        let finalized = FinalizedTxData::from(v.finalized);
        let circuit_return_value_json =
            serde_json::to_string(&v.result.private.result).unwrap_or_else(|_| "null".to_owned());
        Self {
            finalized,
            circuit_return_value_json,
        }
    }
}

// ============================================================================
// DeployedFromIr handle
// ============================================================================

/// Successfully-deployed (or found) contract instance, dynamic path.
/// Use [`DeployedFromIr#call`] to invoke a circuit.
#[napi]
pub struct DeployedFromIr {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<IrExecutable<crate::callbacks::WitnessesAdapter>>>,
    ir: Arc<RuntimeIr>,
}

#[napi]
impl DeployedFromIr {
    /// Tagged-serialized `ContractAddress` bytes.
    #[napi]
    pub fn contract_address_bytes(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    /// Provable circuits exported by the contract.
    #[napi]
    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.ir
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    /// Invoke `circuit_id` with a JSON array of arguments — one
    /// element per argument, encoded against the IR's circuit-arg
    /// type descriptors.
    #[napi]
    pub async fn call(
        &self,
        circuit_id: String,
        args_json: String,
        options: CallFromIrOptions,
    ) -> Result<CallFromIrResult> {
        let args_value: JsonValue = serde_json::from_str(&args_json)
            .map_err(|e| Error::from_reason(format!("call args_json parse: {e}")))?;
        let args_array = match args_value {
            JsonValue::Array(arr) => arr,
            _ => {
                return Err(Error::from_reason(
                    "call args_json must be a JSON array",
                ))
            }
        };

        let circuit_sig = self
            .ir
            .circuits
            .iter()
            .find(|c| c.name == circuit_id)
            .ok_or_else(|| {
                Error::from_reason(format!("circuit '{circuit_id}' not found in IR"))
            })?;
        if circuit_sig.arguments.len() != args_array.len() {
            return Err(Error::from_reason(format!(
                "circuit '{}' takes {} args, got {} JSON entries",
                circuit_id,
                circuit_sig.arguments.len(),
                args_array.len()
            )));
        }
        let mut aligned_args = Vec::with_capacity(args_array.len());
        for (i, (arg_def, arg_json)) in circuit_sig
            .arguments
            .iter()
            .zip(args_array.into_iter())
            .enumerate()
        {
            let encoded = encode_literal(&arg_def.arg_type, &arg_json).map_err(|e| {
                Error::from_reason(format!("circuit '{circuit_id}' arg #{i} encode: {e:?}"))
            })?;
            aligned_args.push(encoded);
        }

        let initial_private_state = match options.initial_private_state_json {
            None => None,
            Some(json) => {
                let v: JsonValue = serde_json::from_str(&json).map_err(|e| {
                    Error::from_reason(format!("initial_private_state_json parse: {e}"))
                })?;
                Some(v)
            }
        };

        let call_options = CallOptions::<JsonValue> {
            current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
            network_id: options.network_id_label,
            fee_balancing: None,
            initial_private_state,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };

        let circuit_rust = RtCircuitId::new(circuit_id);
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &circuit_rust, aligned_args, call_options)
            .await
            .map_err(|e| Error::from_reason(format!("call failed: {e}")))?;
        Ok(CallFromIrResult::from_rust(result))
    }
}

// ============================================================================
// deploy_from_ir
// ============================================================================

/// Deploy a contract described by a parsed [`RuntimeIrHandle`].
#[napi]
pub async fn deploy_from_ir(
    ir: &RuntimeIrHandle,
    providers: &ContractProviders,
    witnesses: &JsWitnesses,
    options: DeployFromIrOptions,
) -> Result<DeployedFromIr> {
    let constructor_args: JsonValue = serde_json::from_str(&options.constructor_args_json)
        .map_err(|e| Error::from_reason(format!("constructor_args_json parse: {e}")))?;
    let initial_private_state: JsonValue =
        serde_json::from_str(&options.initial_private_state_json)
            .map_err(|e| Error::from_reason(format!("initial_private_state_json parse: {e}")))?;
    let signing_key = match options.signing_key_bytes {
        None => None,
        Some(b) => Some(de_signing_key(&b)?),
    };
    let persistent_state = options.persistent_state.map(|p| {
        (
            RtPrivateStateId(p.private_state_id),
            p.serialized_state_bytes.to_vec(),
        )
    });

    let ir_arc = ir.inner_ir();
    let witnesses_adapter = witnesses.as_runtime_adapter();
    let executable = Arc::new(IrExecutable::new(ir_arc.clone(), witnesses_adapter));

    let deploy_opts = DeployContractOptions::<IrExecutable<crate::callbacks::WitnessesAdapter>> {
        constructor_args,
        initial_private_state,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        network_id: options.network_id_label,
        persistent_state,
        fee_balancing: None,
    };

    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner(), deploy_opts)
        .await
        .map_err(|e| Error::from_reason(format!("deploy_from_ir: {e}")))?;

    let contract_address = *deployed.contract_address();
    let call_tx = Arc::new(deployed.call_tx);
    Ok(DeployedFromIr {
        contract_address,
        call_tx,
        ir: ir_arc,
    })
}

// ============================================================================
// find_deployed_from_ir
// ============================================================================

/// Attach to an already-deployed contract described by a parsed
/// [`RuntimeIrHandle`].
#[napi]
pub async fn find_deployed_from_ir(
    ir: &RuntimeIrHandle,
    providers: &ContractProviders,
    witnesses: &JsWitnesses,
    options: FindFromIrOptions,
) -> Result<DeployedFromIr> {
    let address = de_address(&options.contract_address_bytes)?;
    let private_state_id = options.private_state_id.map(RtPrivateStateId);
    let initial_private_state_bytes = options
        .initial_private_state_json
        .map(|j| j.into_bytes());
    let signing_key = match options.signing_key_bytes {
        None => None,
        Some(b) => Some(de_signing_key(&b)?),
    };

    let ir_arc = ir.inner_ir();
    let witnesses_adapter = witnesses.as_runtime_adapter();
    let executable = Arc::new(IrExecutable::new(ir_arc.clone(), witnesses_adapter));

    let find_opts = FindDeployedContractOptions {
        contract_address: address,
        private_state_id,
        initial_private_state_bytes,
        signing_key,
    };

    let mut rng = OsRng;
    let found = find_deployed_contract(&mut rng, executable, providers.inner(), find_opts)
        .await
        .map_err(|e| Error::from_reason(format!("find_deployed_from_ir: {e}")))?;

    let contract_address = *found.call_tx.contract_address();
    let call_tx = Arc::new(found.call_tx);
    Ok(DeployedFromIr {
        contract_address,
        call_tx,
        ir: ir_arc,
    })
}
