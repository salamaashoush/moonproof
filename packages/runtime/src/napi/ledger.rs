//! Bindings for [`moonproof_runtime::ledger`] — raw atom decoders +
//! [`StateValueHandle`] (an opaque wrapper around the on-chain
//! `StateValue<InMemoryDB>` enum).
//!
//! The high-level reader API (`read_*_field`) lives on
//! [`super::contract_state::ContractStateHandle`]; this module exposes
//! the lower-level building blocks for callers writing custom walkers
//! on top of the same primitives moonproof's typed readers use.

use std::sync::Arc;

use moonproof_ledger::onchain_runtime::state::StateValue;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime_ir::ir::TypeDescriptor;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::contract_state::{
    ContractStateHandle, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot,
};
use crate::napi::runtime_value::RuntimeValue;
use crate::napi::walker::{AtomBuffer, MapEntryAtoms};

// =====================================================================
// StateValueHandle — opaque wrapper around StateValue<InMemoryDB>
// =====================================================================

/// Opaque handle around an on-chain `StateValue` enum (Cell / Map /
/// Array / `BoundedMerkleTree` / Null). Callers obtain instances via
/// [`field_at`] from a [`ContractStateHandle`].
#[napi]
pub struct StateValueHandle {
    pub(crate) inner: Arc<StateValue<InMemoryDB>>,
}

#[napi]
impl StateValueHandle {
    /// Discriminant of the underlying `StateValue` — one of
    /// `"Cell"` / `"Map"` / `"Array"` / `"BoundedMerkleTree"` /
    /// `"Null"` / `"Other"`. `StateValue` is `non_exhaustive` upstream;
    /// new variants surface as `"Other"` until the binding is updated.
    #[napi]
    pub fn kind(&self) -> &'static str {
        match self.inner.as_ref() {
            StateValue::Null => "Null",
            StateValue::Cell(_) => "Cell",
            StateValue::Map(_) => "Map",
            StateValue::Array(_) => "Array",
            StateValue::BoundedMerkleTree(_) => "BoundedMerkleTree",
            _ => "Other",
        }
    }

    /// Decode this `StateValue` as a `Counter` cell — fails if the
    /// underlying shape isn't `StateValue::Cell`.
    #[napi]
    pub fn as_counter_atoms(&self) -> Result<AtomBuffer> {
        let buf = rt_ledger::counter_atoms(self.inner.as_ref()).map_err(rt_err)?;
        Ok(AtomBuffer::from_rust(buf))
    }

    /// Decode this `StateValue` as a `Cell<T>` cell.
    #[napi]
    pub fn as_cell_atoms(&self) -> Result<AtomBuffer> {
        let buf = rt_ledger::cell_atoms(self.inner.as_ref()).map_err(rt_err)?;
        Ok(AtomBuffer::from_rust(buf))
    }

    /// Decode this `StateValue` as a `Map<K, V>` cell — one entry per
    /// stored key.
    #[napi]
    pub fn as_map_entries(&self) -> Result<Vec<MapEntryAtoms>> {
        let entries = rt_ledger::map_entries(self.inner.as_ref()).map_err(rt_err)?;
        Ok(entries
            .into_iter()
            .map(|(k, v)| MapEntryAtoms {
                key: AtomBuffer::from_rust(k),
                value: AtomBuffer::from_rust(v),
            })
            .collect())
    }

    /// Decode this `StateValue` as a `Set<T>` cell — one entry per
    /// element.
    #[napi]
    pub fn as_set_entries(&self) -> Result<Vec<AtomBuffer>> {
        let entries = rt_ledger::set_entries(self.inner.as_ref()).map_err(rt_err)?;
        Ok(entries.into_iter().map(AtomBuffer::from_rust).collect())
    }

    /// Decode this `StateValue` as a `List<T>` cell.
    #[napi]
    pub fn as_list_entries(&self) -> Result<Vec<AtomBuffer>> {
        let entries = rt_ledger::list_entries(self.inner.as_ref()).map_err(rt_err)?;
        Ok(entries.into_iter().map(AtomBuffer::from_rust).collect())
    }

    /// Decode this `StateValue` as a `MerkleTree<depth, T>` snapshot.
    #[napi]
    pub fn as_merkle_tree_snapshot(&self) -> Result<MerkleTreeSnapshot> {
        let snap = rt_ledger::merkle_tree_snapshot(self.inner.as_ref()).map_err(rt_err)?;
        Ok(MerkleTreeSnapshot {
            root: Uint8Array::from(snap.root),
            height: u32::from(snap.height),
        })
    }

    /// Decode this `StateValue` as a `HistoricMerkleTree<depth, T>` snapshot.
    #[napi]
    pub fn as_historic_merkle_tree_snapshot(&self) -> Result<HistoricMerkleTreeSnapshot> {
        let snap = rt_ledger::historic_merkle_tree_snapshot(self.inner.as_ref()).map_err(rt_err)?;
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
}

// =====================================================================
// Free functions
// =====================================================================

/// Pull the cell at `index` from the contract's root state array.
/// The caller already holds a [`ContractStateHandle`]; this returns
/// the inline child as a [`StateValueHandle`] for downstream walking.
#[napi]
pub fn field_at(state: &ContractStateHandle, index: u32) -> Result<StateValueHandle> {
    let sv = rt_ledger::field_at(state.as_inner(), index as usize).map_err(rt_err)?;
    Ok(StateValueHandle {
        inner: Arc::new(sv),
    })
}

/// Project an [`AtomBuffer`] through the descriptor walker for
/// **display purposes only**. Same projector the IR executor uses for
/// popeq results — display shape and on-chain shape stay in lockstep.
#[napi]
pub fn project_atoms_as_json(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<RuntimeValue> {
    let d: TypeDescriptor = serde_json::from_str(&descriptor_json)
        .map_err(|e| Error::from_reason(format!("parse descriptor JSON: {e}")))?;
    let v = rt_ledger::project_atoms_as_json(&buf.into_rust(), &d).map_err(rt_err)?;
    // project_atoms_as_json returns a serde_json::Value — convert to
    // RuntimeValue via the canonical From impl.
    let rv = moonproof_runtime_ir::RuntimeValue::from(v);
    Ok(RuntimeValue(rv))
}

// =====================================================================
// Helpers
// =====================================================================

fn rt_err(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}
