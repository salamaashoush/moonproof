//! Typed reads of a contract's ledger fields.

use moonproof_ledger::onchain_runtime::state::{ContractState, StateValue};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ledger as cells;
use moonproof_runtime::walker;
use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{LedgerField, Storage};

/// The cell `field` names: its index path followed through the nested
/// state arrays a module layout produces.
fn cell(state: &ContractState<InMemoryDB>, field: &LedgerField) -> Result<StateValue<InMemoryDB>, String> {
    let mut current: StateValue<InMemoryDB> = state.data.get_ref().clone();
    for (depth, index) in field.index.iter().enumerate() {
        let StateValue::Array(items) = &current else {
            return Err(format!("expected a state array at depth {depth}, found {current:?}"));
        };
        let len = items.len();
        current = items
            .get(*index as usize)
            .map(|item| (*item).clone())
            .ok_or_else(|| format!("index {index} out of range at depth {depth} (length {len})"))?;
    }
    Ok(current)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// `field`'s value in `state`, decoded by its declared storage type: the
/// same decoding whether the state came from the in-process chain or a
/// network's indexer.
///
/// # Errors
///
/// When the field's cell is missing or does not decode as its type.
pub fn read(state: &ContractState<InMemoryDB>, field: &LedgerField) -> Result<RuntimeValue, String> {
    let cell = cell(state, field)?;
    match &field.storage {
        Storage::Counter => walker::walk_counter(&cells::counter_atoms(&cell).map_err(text)?).map_err(text),
        Storage::Cell { of } => walker::walk_cell(of, &cells::cell_atoms(&cell).map_err(text)?).map_err(text),
        Storage::Map { key, value } => {
            walker::walk_map(key, value, &cells::map_entries(&cell).map_err(text)?).map_err(text)
        },
        Storage::Set { of } => walker::walk_set(of, &cells::set_entries(&cell).map_err(text)?).map_err(text),
        Storage::List { of } => walker::walk_list(of, &cells::list_entries(&cell).map_err(text)?).map_err(text),
        Storage::MerkleTree { .. } => Ok(walker::walk_merkle_tree(&cells::merkle_tree_snapshot(&cell).map_err(text)?)),
        Storage::HistoricMerkleTree { .. } => Ok(walker::walk_historic_merkle_tree(
            &cells::historic_merkle_tree_snapshot(&cell).map_err(text)?,
        )),
    }
}
