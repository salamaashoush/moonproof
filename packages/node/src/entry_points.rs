//! Runtime contract entry points — `deploy_from_ir`,
//! `find_deployed_from_ir`, and the `DeployedFromIr` handle.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_entry_points.rs`. Per RFC
//! 0001's *Dynamic contract loading via runtime-ir.cbor* section,
//! this is the cross-FFI primitive every contract flows through.
//! Hosts pass a parsed `RuntimeIrHandle`, supply a `Witnesses`
//! callback, and call deploy / find — the runtime interprets the IR
//! generically via `IrExecutable`, no per-contract Rust
//! specialization needed.

use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use moonproof_host::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_host::find_deployed_contract::{
    find_deployed_contract, FindDeployedContractOptions,
};
use moonproof_host::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::{encode_literal, IrExecutable};
use moonproof_runtime::{CircuitId as RtCircuitId, PrivateStateId as RtPrivateStateId};
use moonproof_host::FinalizedCallTxData;
use moonproof_runtime_ir::{RuntimeIr, RuntimeValue};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;
use serde_json::Value as JsonValue;

use crate::callbacks::Witnesses;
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
    /// Constructor arguments as a typed `RuntimeValue` tree
    /// (no JSON-string wire — bytes stay `Uint8Array`, etc.).
    pub constructor_args: crate::NapiRuntimeValue,
    pub initial_private_state: crate::NapiRuntimeValue,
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
    /// Pre-serialised private state bytes for restoration (a
    /// host-supplied opaque payload — not a typed RuntimeValue).
    pub initial_private_state_bytes: Option<Buffer>,
    pub signing_key_bytes: Option<Buffer>,
}

#[napi(object)]
pub struct CallFromIrOptions {
    pub current_time_secs: i64,
    pub network_id_label: String,
    pub initial_private_state: Option<crate::NapiRuntimeValue>,
}

#[napi(object)]
pub struct CallFromIrResult {
    pub finalized: FinalizedTxData,
    /// Circuit return value as a typed `RuntimeValue`.
    pub circuit_return_value: crate::NapiRuntimeValue,
}

impl CallFromIrResult {
    fn from_rust(v: FinalizedCallTxData<RuntimeValue, RuntimeValue>) -> Self {
        let finalized = FinalizedTxData::from(v.finalized);
        Self {
            finalized,
            circuit_return_value: crate::NapiRuntimeValue(v.result.private.result),
        }
    }
}

/// Per-entry atom buffers for `read_map_atoms`. Keys + values are
/// each a `Buffer[]` (one buffer per atom in the `AlignedValue`).
#[napi(object)]
pub struct MapEntryAtoms {
    pub key: Vec<Buffer>,
    pub value: Vec<Buffer>,
}

/// Snapshot of a `MerkleTree<…>`-storage ledger field surfaced to
/// JS — root bytes + tree depth.
#[napi(object)]
pub struct MerkleTreeAtoms {
    pub root: Buffer,
    pub height: u32,
}

/// Snapshot of a `HistoricMerkleTree<…>`-storage ledger field — the
/// live tree plus a bounded history window.
#[napi(object)]
pub struct HistoricMerkleTreeAtoms {
    pub live: MerkleTreeAtoms,
    pub history: Vec<MerkleTreeAtoms>,
}

fn atoms_to_buffers(buf: &moonproof_runtime::ledger::AtomBuffer) -> Vec<Buffer> {
    buf.atoms
        .iter()
        .map(|a| Buffer::from(a.0.clone()))
        .collect()
}

// ============================================================================
// DeployedFromIr handle
// ============================================================================

/// Successfully-deployed (or found) contract instance, dynamic path.
/// Use [`DeployedFromIr#call`] to invoke a circuit, or
/// `read_*_atoms` to fetch raw ledger atoms.
#[napi]
pub struct DeployedFromIr {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<crate::callbacks::WitnessesAdapter>>,
    ir: Arc<RuntimeIr>,
    providers: Arc<moonproof_host::providers::ErasedProviders>,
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

    /// Read raw atoms for a `Counter`-storage ledger field at
    /// `index`. Returns the atom buffer as `Buffer[]`. Legacy path —
    /// new code should use `@moonproof/runtime`'s
    /// `ContractStateHandle.readCounterField` which performs the
    /// decode native-side without crossing atoms over the FFI seam.
    #[napi]
    pub async fn read_counter_atoms(&self, index: u32) -> Result<Vec<Buffer>> {
        let buf = moonproof_host::ledger_readers::read_counter_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_counter_atoms({index}): {e}")))?;
        Ok(atoms_to_buffers(&buf))
    }

    /// Read raw atoms for a `Cell<T>`-storage ledger field at `index`.
    #[napi]
    pub async fn read_cell_atoms(&self, index: u32) -> Result<Vec<Buffer>> {
        let buf = moonproof_host::ledger_readers::read_cell_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_cell_atoms({index}): {e}")))?;
        Ok(atoms_to_buffers(&buf))
    }

    /// Read entries of a `Map<K, V>`-storage ledger field. Each
    /// entry is `{key: Buffer[], value: Buffer[]}`; an empty
    /// `value` array maps the on-chain `Null` slot.
    #[napi]
    pub async fn read_map_atoms(&self, index: u32) -> Result<Vec<MapEntryAtoms>> {
        let entries = moonproof_host::ledger_readers::read_map_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_map_atoms({index}): {e}")))?;
        Ok(entries
            .into_iter()
            .map(|(k, v)| MapEntryAtoms {
                key: atoms_to_buffers(&k),
                value: atoms_to_buffers(&v),
            })
            .collect())
    }

    /// Read entries of a `Set<T>`-storage ledger field — the
    /// element atoms only (sets are encoded as `Map<T, Null>` so
    /// the value slots are dropped).
    #[napi]
    pub async fn read_set_atoms(&self, index: u32) -> Result<Vec<Vec<Buffer>>> {
        let entries = moonproof_host::ledger_readers::read_set_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_set_atoms({index}): {e}")))?;
        Ok(entries.iter().map(atoms_to_buffers).collect())
    }

    /// Read entries of a `List<T>`-storage ledger field — one
    /// `Buffer[]` per slot (≤ 16). An empty inner array marks an
    /// on-chain `Null` slot.
    #[napi]
    pub async fn read_list_atoms(&self, index: u32) -> Result<Vec<Vec<Buffer>>> {
        let entries = moonproof_host::ledger_readers::read_list_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_list_atoms({index}): {e}")))?;
        Ok(entries.iter().map(atoms_to_buffers).collect())
    }

    /// Read a `MerkleTree<depth, T>`-storage ledger field — the
    /// canonical `{root, height}` view (the storage shape is
    /// structural, not atom-shaped).
    #[napi]
    pub async fn read_merkle_tree_atoms(&self, index: u32) -> Result<MerkleTreeAtoms> {
        let snap = moonproof_host::ledger_readers::read_merkle_tree_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| Error::from_reason(format!("read_merkle_tree_atoms({index}): {e}")))?;
        Ok(MerkleTreeAtoms {
            root: Buffer::from(snap.root),
            height: u32::from(snap.height),
        })
    }

    /// Read a `HistoricMerkleTree<depth, T>`-storage ledger field —
    /// the live tree plus the bounded history window.
    #[napi]
    pub async fn read_historic_merkle_tree_atoms(
        &self,
        index: u32,
    ) -> Result<HistoricMerkleTreeAtoms> {
        let snap = moonproof_host::ledger_readers::read_historic_merkle_tree_atoms(
            self.providers.as_ref(),
            &self.contract_address,
            index as usize,
        )
        .await
        .map_err(|e| {
            Error::from_reason(format!("read_historic_merkle_tree_atoms({index}): {e}"))
        })?;
        Ok(HistoricMerkleTreeAtoms {
            live: MerkleTreeAtoms {
                root: Buffer::from(snap.live.root),
                height: u32::from(snap.live.height),
            },
            history: snap
                .history
                .into_iter()
                .map(|s| MerkleTreeAtoms {
                    root: Buffer::from(s.root),
                    height: u32::from(s.height),
                })
                .collect(),
        })
    }

    /// Invoke `circuit_id` with the typed arg list — one
    /// element per argument, encoded against the IR's circuit-arg
    /// type descriptors. `args` is normally a `RuntimeValue::Array`
    /// (positional) or a `RuntimeValue::Object` (named) — same as
    /// the dynamic-arg shape every other moonproof surface accepts.
    #[napi]
    pub async fn call(
        &self,
        circuit_id: String,
        args: crate::NapiRuntimeValue,
        options: CallFromIrOptions,
    ) -> Result<CallFromIrResult> {
        let initial_private_state = options.initial_private_state.map(|v| v.0);

        let call_options = CallOptions::<RuntimeValue> {
            current_time: Timestamp::from_secs(
                u64::try_from(options.current_time_secs).unwrap_or(0),
            ),
            network_id: options.network_id_label,
            initial_private_state,
            ..CallOptions::default()
        };

        let circuit_rust = RtCircuitId::new(circuit_id);
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &circuit_rust, args.0, call_options)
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
    witnesses: &Witnesses,
    options: DeployFromIrOptions,
) -> Result<DeployedFromIr> {
    let constructor_args: RuntimeValue = options.constructor_args.0;
    let initial_private_state: RuntimeValue = options.initial_private_state.0;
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

    let deploy_opts = DeployContractOptions {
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
        providers: providers.inner(),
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
    witnesses: &Witnesses,
    options: FindFromIrOptions,
) -> Result<DeployedFromIr> {
    let address = de_address(&options.contract_address_bytes)?;
    let private_state_id = options.private_state_id.map(RtPrivateStateId);
    let initial_private_state_bytes = options.initial_private_state_bytes.map(|b| b.to_vec());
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
        providers: providers.inner(),
    })
}
