//! `ContractStateHandle` — opaque napi class wrapping
//! [`midnight_onchain_runtime::state::ContractState`] with sync ledger
//! readers.
//!
//! Generated TypeScript reaches for the `read_*_field` methods to
//! produce typed `Ledger` accessors. Decoding happens entirely on
//! the native side via [`moonproof_runtime::ledger`] +
//! [`moonproof_runtime::walker`] — no JS-side AtomCursor, no
//! descriptor format duplication.

use std::sync::Arc;

use midnight_onchain_runtime::state::ContractState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::runtime_value::RuntimeValue;

// =====================================================================
// Records returned by the readers
// =====================================================================

#[napi(object)]
pub struct MerkleTreeSnapshot {
    pub root: Uint8Array,
    pub height: u32,
}

#[napi(object)]
pub struct HistoricMerkleTreeSnapshot {
    pub live: MerkleTreeSnapshot,
    pub history: Vec<MerkleTreeSnapshot>,
}

#[napi(object)]
pub struct MapEntry {
    pub key: RuntimeValue,
    pub value: RuntimeValue,
}

// =====================================================================
// ContractStateHandle
// =====================================================================

#[napi]
pub struct ContractStateHandle {
    pub(crate) inner: Arc<ContractState<InMemoryDB>>,
}

impl ContractStateHandle {
    pub(crate) fn from_rust(state: ContractState<InMemoryDB>) -> Self {
        Self {
            inner: Arc::new(state),
        }
    }

    pub(crate) fn as_inner(&self) -> &ContractState<InMemoryDB> {
        &self.inner
    }
}

#[napi]
impl ContractStateHandle {
    /// Construct from a hex-encoded tagged-serialized `ContractState`.
    #[napi(factory)]
    pub fn from_hex(hex_str: String) -> Result<Self> {
        let bytes = hex::decode(&hex_str)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::from_hex: {e}")))?;
        Self::from_bytes(Uint8Array::from(bytes))
    }

    /// Construct from tagged-serialized bytes (the indexer's
    /// `contractAction.state` field after hex-decode).
    #[napi(factory)]
    pub fn from_bytes(bytes: Uint8Array) -> Result<Self> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_ref())
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::from_bytes: {e}")))?;
        Ok(Self {
            inner: Arc::new(state),
        })
    }

    #[napi]
    pub fn to_hex(&self) -> Result<String> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::to_hex: {e}")))?;
        Ok(hex::encode(out))
    }

    #[napi]
    pub fn to_bytes(&self) -> Result<Uint8Array> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::to_bytes: {e}")))?;
        Ok(Uint8Array::from(out))
    }

    /// Read a `Counter`-storage ledger field at `index`. Always 8-byte
    /// unsigned integer; returns `BigInt`.
    #[napi]
    pub fn read_counter_field(&self, index: u32) -> Result<BigInt> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::counter_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_counter(&buf).map_err(walker_err)?;
        runtime_int_to_bigint(&v, "Counter")
    }

    /// Read a `Cell<T>`-storage ledger field at `index`. Decodes
    /// against the inline descriptor JSON (typically inlined by
    /// codegen at emit time).
    #[napi]
    pub fn read_cell_field(
        &self,
        index: u32,
        descriptor_json: String,
    ) -> Result<RuntimeValue> {
        let descriptor = parse_descriptor(&descriptor_json, "cell")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(&descriptor, &buf).map_err(walker_err)?;
        Ok(RuntimeValue(v))
    }

    /// Read a `Map<K, V>`-storage ledger field at `index`. Returns one
    /// `MapEntry` per stored key. An empty value buffer (the on-chain
    /// `Set<T>` pattern: `Map<T, Null>`) decodes as
    /// `moonproof_runtime_ir::RuntimeValue::Null`.
    #[napi]
    pub fn read_map_field(
        &self,
        index: u32,
        key_descriptor_json: String,
        value_descriptor_json: String,
    ) -> Result<Vec<MapEntry>> {
        let key_d = parse_descriptor(&key_descriptor_json, "map key")?;
        let value_d = parse_descriptor(&value_descriptor_json, "map value")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::map_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for (k_buf, v_buf) in &entries {
            let k_v = rt_walker::walk_cell(&key_d, k_buf).map_err(walker_err)?;
            let v_v = if v_buf.atoms.is_empty() {
                moonproof_runtime_ir::RuntimeValue::Null
            } else {
                rt_walker::walk_cell(&value_d, v_buf).map_err(walker_err)?
            };
            out.push(MapEntry {
                key: RuntimeValue(k_v),
                value: RuntimeValue(v_v),
            });
        }
        Ok(out)
    }

    /// Read a `Set<T>`-storage ledger field at `index`.
    #[napi]
    pub fn read_set_field(
        &self,
        index: u32,
        descriptor_json: String,
    ) -> Result<Vec<RuntimeValue>> {
        let descriptor = parse_descriptor(&descriptor_json, "set")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::set_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = rt_walker::walk_cell(&descriptor, buf).map_err(walker_err)?;
            out.push(RuntimeValue(v));
        }
        Ok(out)
    }

    /// Read a `List<T>`-storage ledger field at `index`.
    #[napi]
    pub fn read_list_field(
        &self,
        index: u32,
        descriptor_json: String,
    ) -> Result<Vec<RuntimeValue>> {
        let descriptor = parse_descriptor(&descriptor_json, "list")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::list_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = if buf.atoms.is_empty() {
                moonproof_runtime_ir::RuntimeValue::Null
            } else {
                rt_walker::walk_cell(&descriptor, buf).map_err(walker_err)?
            };
            out.push(RuntimeValue(v));
        }
        Ok(out)
    }

    /// Read a `MerkleTree<depth, T>`-storage ledger field at `index`.
    #[napi]
    pub fn read_merkle_tree_field(&self, index: u32) -> Result<MerkleTreeSnapshot> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::merkle_tree_snapshot(&cell).map_err(rt_err)?;
        Ok(MerkleTreeSnapshot {
            root: Uint8Array::from(snap.root),
            height: u32::from(snap.height),
        })
    }

    /// Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
    /// `index`.
    #[napi]
    pub fn read_historic_merkle_tree_field(
        &self,
        index: u32,
    ) -> Result<HistoricMerkleTreeSnapshot> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::historic_merkle_tree_snapshot(&cell).map_err(rt_err)?;
        Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: Uint8Array::from(snap.live.root),
                height: u32::from(snap.live.height),
            },
            history: snap
                .history
                .into_iter()
                .map(|m| MerkleTreeSnapshot {
                    root: Uint8Array::from(m.root),
                    height: u32::from(m.height),
                })
                .collect(),
        })
    }

    /// Untyped read — returns the inline `StateValue` at `index`
    /// reified as a `RuntimeValue` via the descriptor walker. Useful
    /// for tooling / introspection where the caller passes the
    /// descriptor JSON externally.
    #[napi]
    pub fn project_field_as_runtime_value(
        &self,
        index: u32,
        descriptor_json: String,
    ) -> Result<RuntimeValue> {
        // Same shape as `read_cell_field` — descriptor-driven.
        self.read_cell_field(index, descriptor_json)
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn parse_descriptor(json: &str, what: &'static str) -> Result<TypeDescriptor> {
    serde_json::from_str(json)
        .map_err(|e| Error::from_reason(format!("parse {what} descriptor JSON: {e}")))
}

fn rt_err(e: moonproof_runtime::ContractRuntimeError) -> Error {
    Error::from_reason(e.to_string())
}

fn walker_err(e: moonproof_runtime::IrDriverError) -> Error {
    Error::from_reason(e.to_string())
}

fn runtime_int_to_bigint(
    v: &moonproof_runtime_ir::RuntimeValue,
    what: &'static str,
) -> Result<BigInt> {
    match v {
        moonproof_runtime_ir::RuntimeValue::Int(i) => {
            // i is i128; BigInt napi takes (sign_bit, words). Encode
            // as a u128 magnitude with sign per i sign.
            let signed_negative = *i < 0;
            let magnitude = if signed_negative {
                i.unsigned_abs()
            } else {
                *i as u128
            };
            let lo = magnitude as u64;
            let hi = (magnitude >> 64) as u64;
            Ok(BigInt {
                sign_bit: signed_negative,
                words: vec![lo, hi],
            })
        }
        other => Err(Error::from_reason(format!(
            "expected {what} to project as Int, got {other:?}"
        ))),
    }
}
