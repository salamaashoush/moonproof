//! Bindings for [`moonproof_runtime::ledger`] — raw atom decoders +
//! [`StateValueHandle`] (an opaque wrapper around the on-chain
//! `StateValue<InMemoryDB>` enum).
//!
//! The high-level reader API (`read_*_field`) lives on
//! [`crate::contract_state::ContractStateHandle`]; this module exposes
//! the lower-level building blocks for callers writing custom walkers
//! on top of the same primitives moonproof's typed readers use.

use std::sync::Arc;

use moonproof_ledger::onchain_runtime::state::StateValue;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue as IrValue;

use crate::contract_state::{ContractStateHandle, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot};
use crate::error::RuntimeError;
use crate::runtime_value::RuntimeValue;
use crate::walker::{AtomBuffer, MapEntryAtoms};

// =====================================================================
// StateValueHandle
// =====================================================================

/// Opaque handle around an on-chain `StateValue` enum. Callers obtain
/// instances via [`field_at`] from a [`ContractStateHandle`].
#[derive(uniffi::Object)]
pub struct StateValueHandle {
    pub(crate) inner: Arc<StateValue<InMemoryDB>>,
}

#[uniffi::export]
impl StateValueHandle {
    /// Discriminant of the underlying `StateValue` — one of
    /// `"Cell"` / `"Map"` / `"Array"` / `"BoundedMerkleTree"` /
    /// `"Null"` / `"Other"`.
    pub fn kind(&self) -> String {
        match self.inner.as_ref() {
            StateValue::Null => "Null",
            StateValue::Cell(_) => "Cell",
            StateValue::Map(_) => "Map",
            StateValue::Array(_) => "Array",
            StateValue::BoundedMerkleTree(_) => "BoundedMerkleTree",
            _ => "Other",
        }
        .to_owned()
    }

    pub fn as_counter_atoms(&self) -> Result<AtomBuffer, RuntimeError> {
        let buf = rt_ledger::counter_atoms(self.inner.as_ref())?;
        Ok(AtomBuffer::from_rust(buf))
    }

    pub fn as_cell_atoms(&self) -> Result<AtomBuffer, RuntimeError> {
        let buf = rt_ledger::cell_atoms(self.inner.as_ref())?;
        Ok(AtomBuffer::from_rust(buf))
    }

    pub fn as_map_entries(&self) -> Result<Vec<MapEntryAtoms>, RuntimeError> {
        let entries = rt_ledger::map_entries(self.inner.as_ref())?;
        Ok(entries
            .into_iter()
            .map(|(k, v)| MapEntryAtoms {
                key: AtomBuffer::from_rust(k),
                value: AtomBuffer::from_rust(v),
            })
            .collect())
    }

    pub fn as_set_entries(&self) -> Result<Vec<AtomBuffer>, RuntimeError> {
        let entries = rt_ledger::set_entries(self.inner.as_ref())?;
        Ok(entries.into_iter().map(AtomBuffer::from_rust).collect())
    }

    pub fn as_list_entries(&self) -> Result<Vec<AtomBuffer>, RuntimeError> {
        let entries = rt_ledger::list_entries(self.inner.as_ref())?;
        Ok(entries.into_iter().map(AtomBuffer::from_rust).collect())
    }

    pub fn as_merkle_tree_snapshot(&self) -> Result<MerkleTreeSnapshot, RuntimeError> {
        let snap = rt_ledger::merkle_tree_snapshot(self.inner.as_ref())?;
        Ok(MerkleTreeSnapshot {
            root: snap.root,
            height: u32::from(snap.height),
        })
    }

    pub fn as_historic_merkle_tree_snapshot(
        &self,
    ) -> Result<HistoricMerkleTreeSnapshot, RuntimeError> {
        let snap = rt_ledger::historic_merkle_tree_snapshot(self.inner.as_ref())?;
        Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: snap.live.root,
                height: u32::from(snap.live.height),
            },
            history: snap
                .history
                .into_iter()
                .map(|m| MerkleTreeSnapshot {
                    root: m.root,
                    height: u32::from(m.height),
                })
                .collect(),
        })
    }
}

// =====================================================================
// Free functions
// =====================================================================

/// Pull the cell at `index` from the contract's root state array as a
/// [`StateValueHandle`] for downstream walking.
#[uniffi::export]
pub fn field_at(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ContractStateHandle>,
    index: u32,
) -> Result<Arc<StateValueHandle>, RuntimeError> {
    let sv = rt_ledger::field_at(state.as_inner(), index as usize)?;
    Ok(Arc::new(StateValueHandle {
        inner: Arc::new(sv),
    }))
}

/// Project an [`AtomBuffer`] through the descriptor walker for display
/// purposes.
#[uniffi::export]
pub fn project_atoms_as_json(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<RuntimeValue, RuntimeError> {
    let d: TypeDescriptor = serde_json::from_str(&descriptor_json).map_err(|e| {
        RuntimeError::runtime(format!("project_atoms_as_json: parse descriptor JSON: {e}"))
    })?;
    let v = rt_ledger::project_atoms_as_json(&buf.into_rust(), &d)?;
    let rv = IrValue::from(v);
    Ok(rv.into())
}
