//! Typed reads of a contract's ledger fields.

use moonproof_ledger::onchain_runtime::state::{ContractState, StateValue};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ledger as cells;
use moonproof_runtime::walker;
use moonproof_runtime_ir::ir::{LedgerField, Storage};
use moonproof_runtime_ir::RuntimeValue;

/// The cell `field` names: its index path followed through the nested
/// state arrays a module layout produces.
fn cell(
    state: &ContractState<InMemoryDB>,
    field: &LedgerField,
) -> Result<StateValue<InMemoryDB>, String> {
    let mut current: StateValue<InMemoryDB> = state.data.get_ref().clone();
    for (depth, index) in field.index.iter().enumerate() {
        let StateValue::Array(items) = &current else {
            return Err(format!(
                "expected a state array at depth {depth}, found {current:?}"
            ));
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
pub fn read(
    state: &ContractState<InMemoryDB>,
    field: &LedgerField,
) -> Result<RuntimeValue, String> {
    let cell = cell(state, field)?;
    match &field.storage {
        Storage::Counter => {
            walker::walk_counter(&cells::counter_atoms(&cell).map_err(text)?).map_err(text)
        }
        Storage::Cell { of } => {
            walker::walk_cell(of, &cells::cell_atoms(&cell).map_err(text)?).map_err(text)
        }
        Storage::Map { key, value } => {
            walker::walk_map(key, value, &cells::map_entries(&cell).map_err(text)?).map_err(text)
        }
        Storage::Set { of } => {
            walker::walk_set(of, &cells::set_entries(&cell).map_err(text)?).map_err(text)
        }
        Storage::List { of } => {
            walker::walk_list(of, &cells::list_entries(&cell).map_err(text)?).map_err(text)
        }
        Storage::MerkleTree { .. } => Ok(walker::walk_merkle_tree(
            &cells::merkle_tree_snapshot(&cell).map_err(text)?,
        )),
        Storage::HistoricMerkleTree { .. } => Ok(walker::walk_historic_merkle_tree(
            &cells::historic_merkle_tree_snapshot(&cell).map_err(text)?,
        )),
    }
}

/// The path from `leaf` to the root of Merkle-tree field `field`, as
/// Compact's `MerkleTreePath` struct, `{ leaf, path: [{ sibling: { field },
/// goes_left }] }`: what a witness hands a circuit to prove membership
/// with `merkleTreePathRoot` and `checkRoot`. The leaf is hashed as the
/// tree's `insert` hashes it, and found by its value or, given `index`,
/// at that position. `None` when the tree holds no such leaf.
///
/// # Errors
///
/// When `field` is not a Merkle tree or the leaf does not encode as the
/// tree's element type.
pub fn merkle_path(
    state: &ContractState<InMemoryDB>,
    field: &LedgerField,
    leaf: &RuntimeValue,
    index: Option<u64>,
) -> Result<Option<RuntimeValue>, String> {
    use moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue;
    use moonproof_ledger::transient_crypto::merkle_tree::leaf_hash;

    let (Storage::MerkleTree { of } | Storage::HistoricMerkleTree { of }) = &field.storage else {
        return Err(format!(
            "`{}` is a {}, not a Merkle tree",
            field.name,
            field.storage.kind()
        ));
    };
    let cell = cell(state, field)?;
    let tree = match &cell {
        StateValue::BoundedMerkleTree(tree) => tree.rehash(),
        StateValue::Array(items) => match items.get(0) {
            Some(StateValue::BoundedMerkleTree(tree)) => tree.rehash(),
            other => return Err(format!("expected the live tree in slot 0, found {other:?}")),
        },
        other => return Err(format!("expected a Merkle tree, found {other:?}")),
    };
    let encoded = walker::encode_literal(of, leaf).map_err(text)?;
    let hash = leaf_hash(&ValueReprAlignedValue(encoded));
    let found = match index {
        Some(index) => tree
            .path_for_leaf(index, hash)
            .ok()
            .filter(|_| tree.index(index).is_some_and(|(leaf, ())| leaf == hash)),
        None => tree.find_path_for_hashed_leaf_within_range(hash, ..),
    };
    Ok(found.map(|path| {
        let entries = path
            .path
            .iter()
            .map(|entry| {
                let digest = [(
                    "field".to_owned(),
                    RuntimeValue::Bytes(entry.sibling.0.as_le_bytes()),
                )];
                RuntimeValue::Object(
                    [
                        (
                            "sibling".to_owned(),
                            RuntimeValue::Object(digest.into_iter().collect()),
                        ),
                        ("goes_left".to_owned(), RuntimeValue::Bool(entry.goes_left)),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect();
        RuntimeValue::Object(
            [
                ("leaf".to_owned(), leaf.clone()),
                ("path".to_owned(), RuntimeValue::Array(entries)),
            ]
            .into_iter()
            .collect(),
        )
    }))
}
