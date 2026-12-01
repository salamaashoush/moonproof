//! Generic typed ledger field readers shared by all generated Rust contract
//! bindings. Eliminates repeating 35–55 lines of schema lookup, walker
//! invocation, and error wrapping per ledger field.

use std::collections::BTreeMap;

use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime_ir::value::ValueProjectionError;
use moonproof_runtime_ir::RuntimeValue;

use crate::compact_types::{CompactList, CompactMap, CompactSet};
use crate::error::ContractRuntimeError;
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::{IrExecutable, LedgerFieldSchema};
use crate::ledger::{self, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot};
use crate::walker;

fn field_err(field: &str, storage: &str, err: impl std::fmt::Display) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: "codegen-rust",
        message: format!("fetching ledger field `{field}` (storage `{storage}`): {err}"),
    }
}

fn decode_err(field: &str, err: impl std::fmt::Display) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: "codegen-rust",
        message: format!("decoding ledger field `{field}`: {err}"),
    }
}

fn proj_err(field: &str, err: impl std::fmt::Display) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: "codegen-rust",
        message: format!("projecting ledger field `{field}`: {err}"),
    }
}

fn schema_err(
    field: &str,
    expected: &str,
    other: Option<&LedgerFieldSchema>,
) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: "codegen-rust",
        message: format!(
            "ledger field `{field}` schema mismatch (expected {expected}, got {other:?})"
        ),
    }
}

/// Read a `Counter` ledger field at `index`.
pub fn read_counter(
    state: &ContractState<InMemoryDB>,
    index: usize,
    field: &str,
) -> Result<u64, ContractRuntimeError> {
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "Counter", e))?;
    let buf = ledger::counter_atoms(&cell).map_err(|e| field_err(field, "Counter", e))?;
    let v = walker::walk_counter(&buf).map_err(|e| decode_err(field, e))?;
    u64::try_from(v).map_err(|e| proj_err(field, e))
}

/// Read a `Cell<T>` ledger field at `index` using `TryFrom<RuntimeValue>`.
pub fn read_cell<T, W>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
) -> Result<T, ContractRuntimeError>
where
    T: TryFrom<RuntimeValue, Error = ValueProjectionError>,
    W: Witnesses,
{
    read_cell_with(state, executable, index, field, T::try_from)
}

/// Read a `Cell<T>` ledger field at `index` with a custom projector.
pub fn read_cell_with<T, W, F>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
    project: F,
) -> Result<T, ContractRuntimeError>
where
    W: Witnesses,
    F: FnOnce(RuntimeValue) -> Result<T, ValueProjectionError>,
{
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "Cell", e))?;
    let buf = ledger::cell_atoms(&cell).map_err(|e| field_err(field, "Cell", e))?;
    let desc = match executable.ledger_schema(index) {
        Some(LedgerFieldSchema::Cell { of }) => of,
        other => return Err(schema_err(field, "Cell", other)),
    };
    let v = walker::walk_cell(desc, &buf).map_err(|e| decode_err(field, e))?;
    project(v).map_err(|e| proj_err(field, e))
}

/// Read a `Map<K, V>` ledger field at `index` using `TryFrom<RuntimeValue>`.
pub fn read_map<K, V, W>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
) -> Result<CompactMap<K, V>, ContractRuntimeError>
where
    K: Ord + TryFrom<RuntimeValue, Error = ValueProjectionError>,
    V: TryFrom<RuntimeValue, Error = ValueProjectionError>,
    W: Witnesses,
{
    read_map_with(state, executable, index, field, K::try_from, V::try_from)
}

/// Read a `Map<K, V>` ledger field at `index` with custom key/value projectors.
pub fn read_map_with<K, V, W, FK, FV>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
    mut project_k: FK,
    mut project_v: FV,
) -> Result<CompactMap<K, V>, ContractRuntimeError>
where
    K: Ord,
    W: Witnesses,
    FK: FnMut(RuntimeValue) -> Result<K, ValueProjectionError>,
    FV: FnMut(RuntimeValue) -> Result<V, ValueProjectionError>,
{
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "Map", e))?;
    let entries = ledger::map_entries(&cell).map_err(|e| field_err(field, "Map", e))?;
    let (key_desc, val_desc) = match executable.ledger_schema(index) {
        Some(LedgerFieldSchema::Map { key, value }) => (key, value),
        other => return Err(schema_err(field, "Map", other)),
    };
    let mut map = BTreeMap::new();
    for (k_buf, v_buf) in &entries {
        let k_rv = walker::walk_cell(key_desc, k_buf).map_err(|e| decode_err(field, e))?;
        let k = project_k(k_rv).map_err(|e| proj_err(field, e))?;
        let v_rv = if v_buf.atoms.is_empty() {
            RuntimeValue::Null
        } else {
            walker::walk_cell(val_desc, v_buf).map_err(|e| decode_err(field, e))?
        };
        let v = project_v(v_rv).map_err(|e| proj_err(field, e))?;
        map.insert(k, v);
    }
    Ok(CompactMap::new(map))
}

/// Read a `Set<T>` ledger field at `index` using `TryFrom<RuntimeValue>`.
pub fn read_set<T, W>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
) -> Result<CompactSet<T>, ContractRuntimeError>
where
    T: Ord + TryFrom<RuntimeValue, Error = ValueProjectionError>,
    W: Witnesses,
{
    read_set_with(state, executable, index, field, T::try_from)
}

/// Read a `Set<T>` ledger field at `index` with a custom projector.
pub fn read_set_with<T, W, F>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
    mut project: F,
) -> Result<CompactSet<T>, ContractRuntimeError>
where
    T: Ord,
    W: Witnesses,
    F: FnMut(RuntimeValue) -> Result<T, ValueProjectionError>,
{
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "Set", e))?;
    let entries = ledger::set_entries(&cell).map_err(|e| field_err(field, "Set", e))?;
    let desc = match executable.ledger_schema(index) {
        Some(LedgerFieldSchema::Set { of }) => of,
        other => return Err(schema_err(field, "Set", other)),
    };
    let mut vec = Vec::with_capacity(entries.len());
    for buf in &entries {
        let v = walker::walk_cell(desc, buf).map_err(|e| decode_err(field, e))?;
        vec.push(project(v).map_err(|e| proj_err(field, e))?);
    }
    Ok(CompactSet::new(vec))
}

/// Read a `List<T>` ledger field at `index` using `TryFrom<RuntimeValue>`.
pub fn read_list<T, W>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
) -> Result<CompactList<T>, ContractRuntimeError>
where
    T: TryFrom<RuntimeValue, Error = ValueProjectionError>,
    W: Witnesses,
{
    read_list_with(state, executable, index, field, T::try_from)
}

/// Read a `List<T>` ledger field at `index` with a custom projector.
pub fn read_list_with<T, W, F>(
    state: &ContractState<InMemoryDB>,
    executable: &IrExecutable<W>,
    index: usize,
    field: &str,
    mut project: F,
) -> Result<CompactList<T>, ContractRuntimeError>
where
    W: Witnesses,
    F: FnMut(RuntimeValue) -> Result<T, ValueProjectionError>,
{
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "List", e))?;
    let entries = ledger::list_entries(&cell).map_err(|e| field_err(field, "List", e))?;
    let desc = match executable.ledger_schema(index) {
        Some(LedgerFieldSchema::List { of }) => of,
        other => return Err(schema_err(field, "List", other)),
    };
    let mut vec = Vec::with_capacity(entries.len());
    for buf in &entries {
        let v = walker::walk_cell(desc, buf).map_err(|e| decode_err(field, e))?;
        vec.push(project(v).map_err(|e| proj_err(field, e))?);
    }
    Ok(CompactList::new(vec))
}

/// Read a `MerkleTree` ledger field at `index`.
pub fn read_merkle_tree(
    state: &ContractState<InMemoryDB>,
    index: usize,
    field: &str,
) -> Result<MerkleTreeSnapshot, ContractRuntimeError> {
    let cell = ledger::field_at(state, index).map_err(|e| field_err(field, "MerkleTree", e))?;
    ledger::merkle_tree_snapshot(&cell).map_err(|e| field_err(field, "MerkleTree", e))
}

/// Read a `HistoricMerkleTree` ledger field at `index`.
pub fn read_historic_merkle_tree(
    state: &ContractState<InMemoryDB>,
    index: usize,
    field: &str,
) -> Result<HistoricMerkleTreeSnapshot, ContractRuntimeError> {
    let cell =
        ledger::field_at(state, index).map_err(|e| field_err(field, "HistoricMerkleTree", e))?;
    ledger::historic_merkle_tree_snapshot(&cell)
        .map_err(|e| field_err(field, "HistoricMerkleTree", e))
}
