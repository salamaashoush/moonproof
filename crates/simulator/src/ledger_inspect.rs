//! Name-based ledger state inspection across all seven Midnight ledger ADTs.
//!
//! Decodes [`ContractState`] slots directly into [`LedgerValue`] using the
//! contract's [`MoonIr`] field descriptors (`Counter`, `Cell`, `Map`, `Set`,
//! `List`, `MerkleTree`, and `HistoricMerkleTree`) without requiring generated
//! per-contract Rust bindings.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::onchain_runtime::state::{ContractState, StateValue};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::merkle_tree::MerkleTree;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker;
use moonproof_runtime_ir::ir::{LedgerField, MoonIr, Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;

use crate::error::{Result, SimulatorError};

/// Decoded value of a single contract ledger field across all seven Midnight
/// ledger ADTs, plus a [`LedgerValue::Raw`] fallback for unrecognized shapes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum LedgerValue {
    /// Unsigned 64-bit `Counter` value.
    Counter(u64),
    /// Single decoded `Cell<T>` value.
    Cell(RuntimeValue),
    /// Deterministic key-value entries of a `Map<K, V>`.
    Map(Vec<(RuntimeValue, RuntimeValue)>),
    /// Deterministic elements of a `Set<T>`.
    Set(Vec<RuntimeValue>),
    /// Ordered elements of a `List<T>`.
    List(Vec<RuntimeValue>),
    /// Snapshot of a `MerkleTree<N, T>` field.
    MerkleTree {
        /// Hex-encoded (`0x...`) rehashed root digest, or empty when blank.
        root: String,
        /// Number of inserted leaves (`first_free` when available, otherwise leaf count).
        size: u64,
        /// Declared tree height / depth.
        depth: u8,
    },
    /// Snapshot of a `HistoricMerkleTree<N, T>` field.
    HistoricMerkleTree {
        /// Hex-encoded (`0x...`) rehashed live root digest, or empty when blank.
        root: String,
        /// Number of inserted leaves (`first_free` when available, otherwise leaf count).
        size: u64,
        /// Declared tree height / depth.
        depth: u8,
        /// Number of retained historical roots.
        history_len: usize,
    },
    /// Fallback debug representation when an on-chain slot does not match its
    /// declared storage shape.
    Raw(String),
}

impl LedgerValue {
    /// Extract the value if this is a [`LedgerValue::Counter`].
    #[must_use]
    pub const fn as_counter(&self) -> Option<u64> {
        match self {
            Self::Counter(n) => Some(*n),
            _ => None,
        }
    }

    /// Borrow the inner value if this is a [`LedgerValue::Cell`].
    #[must_use]
    pub const fn as_cell(&self) -> Option<&RuntimeValue> {
        match self {
            Self::Cell(v) => Some(v),
            _ => None,
        }
    }

    /// Borrow the entries if this is a [`LedgerValue::Map`].
    #[must_use]
    pub fn as_map(&self) -> Option<&[(RuntimeValue, RuntimeValue)]> {
        match self {
            Self::Map(entries) => Some(entries.as_slice()),
            _ => None,
        }
    }

    /// Borrow the elements if this is a [`LedgerValue::Set`].
    #[must_use]
    pub fn as_set(&self) -> Option<&[RuntimeValue]> {
        match self {
            Self::Set(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Borrow the elements if this is a [`LedgerValue::List`].
    #[must_use]
    pub fn as_list(&self) -> Option<&[RuntimeValue]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Render a crisp human-readable representation for logs, assertions, and
    /// state diffs.
    #[must_use]
    pub fn pretty(&self) -> String {
        match self {
            Self::Counter(n) => n.to_string(),
            Self::Cell(v) => v.to_string(),
            Self::Map(entries) => {
                if entries.is_empty() {
                    return "{}".to_owned();
                }
                let mut out = String::from("{");
                for (idx, (k, v)) in entries.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{k} => {v}");
                }
                out.push('}');
                out
            }
            Self::Set(items) => {
                let mut out = String::from("Set{");
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{item}");
                }
                out.push('}');
                out
            }
            Self::List(items) => {
                let mut out = String::from("[");
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{item}");
                }
                out.push(']');
                out
            }
            Self::MerkleTree { root, size, depth } => {
                let root_display = if root.is_empty() {
                    "<empty>"
                } else {
                    root.as_str()
                };
                format!("MerkleTree(depth={depth}, size={size}, root={root_display})")
            }
            Self::HistoricMerkleTree {
                root,
                size,
                depth,
                history_len,
            } => {
                let root_display = if root.is_empty() {
                    "<empty>"
                } else {
                    root.as_str()
                };
                format!(
                    "HistoricMerkleTree(depth={depth}, size={size}, history={history_len}, root={root_display})"
                )
            }
            Self::Raw(raw) => format!("Raw({raw})"),
        }
    }
}

impl std::fmt::Display for LedgerValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.pretty())
    }
}

/// Decode an [`AlignedValue`] into a [`RuntimeValue`] guided by `desc`.
///
/// Delegates to [`moonproof_runtime::decode_aligned_value_full`] for all
/// supported descriptors (`Boolean`, `Uint`, `Counter`, `Bytes`, `Field`,
/// curve scalars and points, `Struct`, `Tuple`, `Vector`, `Enum`, `Opaque`,
/// `Alias`, `Cell`, and `Contract`). If descriptor decoding fails (for
/// example, on `TypeDescriptor::Unknown` or an unrecognized `Opaque` type),
/// falls back to returning the raw byte atom(s) without losing data.
#[must_use]
pub fn decode_aligned_value_by_descriptor(
    av: &AlignedValue,
    desc: &TypeDescriptor,
) -> RuntimeValue {
    if let Ok(decoded) = moonproof_runtime::decode_aligned_value_full(desc, av) {
        return decoded;
    }
    fallback_raw_aligned_value(av)
}

/// Read a single named ledger field from `state` using its declaration in `ir`.
///
/// Supports flat and nested module index paths (`LedgerField::index`) and all
/// seven Midnight ledger ADTs.
pub fn read_ledger_field(
    ir: &MoonIr,
    state: &ContractState<InMemoryDB>,
    field_name: &str,
) -> Result<LedgerValue> {
    let (pos, field) = ir
        .ledger
        .iter()
        .enumerate()
        .find(|(_, f)| f.name == field_name)
        .ok_or_else(|| {
            let available = ir
                .ledger
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            SimulatorError::InvalidState(format!(
                "ledger field '{field_name}' not found (available: [{available}])"
            ))
        })?;
    decode_ledger_field(state, field, pos)
}

/// Read every ledger field declared in `ir` from `state` in deterministic
/// alphabetical order by field name.
pub fn inspect_ledger(
    ir: &MoonIr,
    state: &ContractState<InMemoryDB>,
) -> Result<BTreeMap<String, LedgerValue>> {
    let mut out = BTreeMap::new();
    for (pos, field) in ir.ledger.iter().enumerate() {
        let value = decode_ledger_field(state, field, pos)?;
        out.insert(field.name.clone(), value);
    }
    Ok(out)
}

fn decode_ledger_field(
    state: &ContractState<InMemoryDB>,
    field: &LedgerField,
    fallback_index: usize,
) -> Result<LedgerValue> {
    let slot = resolve_field_slot(state, field, fallback_index)?;
    Ok(decode_storage_slot(&field.storage, &slot))
}

fn resolve_field_slot(
    state: &ContractState<InMemoryDB>,
    field: &LedgerField,
    fallback_index: usize,
) -> Result<StateValue<InMemoryDB>> {
    if field.index.is_empty() {
        return rt_ledger::field_at(state, fallback_index).map_err(|e| {
            SimulatorError::InvalidState(format!(
                "reading ledger field '{}' at index {fallback_index}: {e}",
                field.name
            ))
        });
    }

    let mut current: StateValue<InMemoryDB> = state.data.get_ref().clone();
    for (depth, &idx) in field.index.iter().enumerate() {
        let StateValue::Array(arr) = &current else {
            return Err(SimulatorError::InvalidState(format!(
                "reading ledger field '{}': expected StateValue::Array at path depth {depth}, got {current:?}",
                field.name
            )));
        };
        let len = arr.len();
        let next = arr.get(idx as usize).cloned().ok_or_else(|| {
            SimulatorError::InvalidState(format!(
                "reading ledger field '{}': index {idx} out of range at depth {depth} (len={len})",
                field.name
            ))
        })?;
        current = next;
    }
    Ok(current)
}

fn decode_storage_slot(storage: &Storage, slot: &StateValue<InMemoryDB>) -> LedgerValue {
    match storage {
        Storage::Counter => decode_counter_slot(slot),
        Storage::Cell { of } => decode_cell_slot(slot, of),
        Storage::Map { key, value } => decode_map_slot(slot, key, value),
        Storage::Set { of } => decode_set_slot(slot, of),
        Storage::List { of } => decode_list_slot(slot, of),
        Storage::MerkleTree { .. } => decode_merkle_tree_slot(slot),
        Storage::HistoricMerkleTree { .. } => decode_historic_merkle_tree_slot(slot),
    }
}

fn decode_counter_slot(slot: &StateValue<InMemoryDB>) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::Counter(0),
        StateValue::Cell(av) => {
            if av.value.0.is_empty() {
                return LedgerValue::Counter(0);
            }
            let buf = rt_ledger::AtomBuffer::from_aligned(av);
            match walker::walk_counter(&buf).ok().and_then(|v| v.as_u64()) {
                Some(n) => LedgerValue::Counter(n),
                None => LedgerValue::Raw(format!("{slot:?}")),
            }
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn decode_cell_slot(slot: &StateValue<InMemoryDB>, desc: &TypeDescriptor) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::Cell(RuntimeValue::Null),
        StateValue::Cell(av) => LedgerValue::Cell(decode_aligned_value_by_descriptor(av, desc)),
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn decode_map_slot(
    slot: &StateValue<InMemoryDB>,
    key_desc: &TypeDescriptor,
    val_desc: &TypeDescriptor,
) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::Map(Vec::new()),
        StateValue::Map(map) => {
            let mut entries = Vec::with_capacity(map.size());
            for entry in map.iter() {
                let (k_sp, v_sp) = &*entry;
                let k = decode_aligned_value_by_descriptor(k_sp, key_desc);
                let v = decode_nested_state_value(v_sp, val_desc);
                entries.push((k, v));
            }
            entries.sort_by(|(ka, va), (kb, vb)| {
                cmp_runtime_value(ka, kb).then_with(|| cmp_runtime_value(va, vb))
            });
            LedgerValue::Map(entries)
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn decode_set_slot(slot: &StateValue<InMemoryDB>, elt_desc: &TypeDescriptor) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::Set(Vec::new()),
        StateValue::Map(map) => {
            let mut items = Vec::with_capacity(map.size());
            for entry in map.iter() {
                let (k_sp, _) = &*entry;
                items.push(decode_aligned_value_by_descriptor(k_sp, elt_desc));
            }
            items.sort_by(cmp_runtime_value);
            LedgerValue::Set(items)
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn decode_list_slot(slot: &StateValue<InMemoryDB>, elt_desc: &TypeDescriptor) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::List(Vec::new()),
        StateValue::Array(arr) => {
            if is_cons_list_node(arr) {
                LedgerValue::List(decode_cons_list(slot, elt_desc))
            } else {
                let mut items = Vec::with_capacity(arr.len());
                for item in arr.iter() {
                    items.push(decode_nested_state_value(&item, elt_desc));
                }
                LedgerValue::List(items)
            }
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn is_cons_list_node(
    arr: &moonproof_ledger::storage::storage::Array<StateValue<InMemoryDB>, InMemoryDB>,
) -> bool {
    arr.len() == 2
        && matches!(arr.get(0), Some(StateValue::Cell(_)))
        && matches!(arr.get(1), Some(StateValue::Null | StateValue::Array(_)))
}

fn decode_cons_list(root: &StateValue<InMemoryDB>, elt_desc: &TypeDescriptor) -> Vec<RuntimeValue> {
    let mut items = Vec::new();
    let mut current = root.clone();
    while let StateValue::Array(ref pair) = current {
        if pair.len() != 2 {
            for item in pair.iter() {
                items.push(decode_nested_state_value(&item, elt_desc));
            }
            break;
        }
        if let Some(head) = pair.get(0) {
            items.push(decode_nested_state_value(head, elt_desc));
        }
        match pair.get(1) {
            Some(StateValue::Null) | None => break,
            Some(tail) => current = tail.clone(),
        }
    }
    items
}

fn decode_merkle_tree_slot(slot: &StateValue<InMemoryDB>) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::MerkleTree {
            root: String::new(),
            size: 0,
            depth: 0,
        },
        StateValue::BoundedMerkleTree(tree) => {
            let (root, depth, leaf_count) = inspect_bounded_tree(tree);
            LedgerValue::MerkleTree {
                root,
                size: leaf_count,
                depth,
            }
        }
        StateValue::Array(arr) => {
            let Some(StateValue::BoundedMerkleTree(tree)) = arr.get(0) else {
                return LedgerValue::Raw(format!("{slot:?}"));
            };
            let (root, depth, leaf_count) = inspect_bounded_tree(tree);
            let size = match arr.get(1) {
                Some(StateValue::Cell(av)) => decode_u64_from_aligned(av).unwrap_or(leaf_count),
                _ => leaf_count,
            };
            LedgerValue::MerkleTree { root, size, depth }
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn decode_historic_merkle_tree_slot(slot: &StateValue<InMemoryDB>) -> LedgerValue {
    match slot {
        StateValue::Null => LedgerValue::HistoricMerkleTree {
            root: String::new(),
            size: 0,
            depth: 0,
            history_len: 0,
        },
        StateValue::BoundedMerkleTree(tree) => {
            let (root, depth, leaf_count) = inspect_bounded_tree(tree);
            LedgerValue::HistoricMerkleTree {
                root,
                size: leaf_count,
                depth,
                history_len: 0,
            }
        }
        StateValue::Array(arr) => {
            let Some(StateValue::BoundedMerkleTree(tree)) = arr.get(0) else {
                return LedgerValue::Raw(format!("{slot:?}"));
            };
            let (root, depth, leaf_count) = inspect_bounded_tree(tree);
            let size = match arr.get(1) {
                Some(StateValue::Cell(av)) => decode_u64_from_aligned(av).unwrap_or(leaf_count),
                _ => leaf_count,
            };
            // On-chain Compact `HistoricMerkleTree` stores
            // `[BoundedMerkleTree, Cell(first_free), Map(history_roots)]`.
            // Also support snapshot arrays `[live_tree, hist_tree_1, ...]`.
            let history_len = if let Some(StateValue::Map(history)) = arr.get(2) {
                history.size()
            } else if let Some(StateValue::Map(history)) = arr.get(1) {
                history.size()
            } else {
                (1..arr.len())
                    .filter(|&i| matches!(arr.get(i), Some(StateValue::BoundedMerkleTree(_))))
                    .count()
            };
            LedgerValue::HistoricMerkleTree {
                root,
                size,
                depth,
                history_len,
            }
        }
        other => LedgerValue::Raw(format!("{other:?}")),
    }
}

fn inspect_bounded_tree(tree: &MerkleTree<(), InMemoryDB>) -> (String, u8, u64) {
    let rehashed = tree.rehash();
    let root_bytes = rt_ledger::merkle_root_bytes(&rehashed);
    let root = if root_bytes.is_empty() {
        String::new()
    } else {
        format!("0x{}", hex::encode(&root_bytes))
    };
    let depth = rehashed.height();
    let leaf_count = u64::try_from(rehashed.iter().count()).unwrap_or(u64::MAX);
    (root, depth, leaf_count)
}

fn decode_u64_from_aligned(av: &AlignedValue) -> Option<u64> {
    if av.value.0.is_empty() {
        return Some(0);
    }
    av.value.0.first().and_then(|atom| u64::try_from(atom).ok())
}

fn decode_nested_state_value(sv: &StateValue<InMemoryDB>, desc: &TypeDescriptor) -> RuntimeValue {
    let unwrapped = unwrap_alias(desc);
    match sv {
        StateValue::Null => RuntimeValue::Null,
        StateValue::Cell(av) => decode_aligned_value_by_descriptor(av, unwrapped),
        StateValue::Map(map) => match unwrapped {
            TypeDescriptor::Set { of } => {
                let mut items = Vec::with_capacity(map.size());
                for entry in map.iter() {
                    let (k_sp, _) = &*entry;
                    items.push(decode_aligned_value_by_descriptor(k_sp, of));
                }
                items.sort_by(cmp_runtime_value);
                RuntimeValue::Array(items)
            }
            TypeDescriptor::Map { key, value } => {
                let mut obj = BTreeMap::new();
                for entry in map.iter() {
                    let (k_sp, v_sp) = &*entry;
                    let k = decode_aligned_value_by_descriptor(k_sp, key);
                    let v = decode_nested_state_value(v_sp, value);
                    obj.insert(stringify_runtime_key(&k), v);
                }
                RuntimeValue::Object(obj)
            }
            _ => {
                let mut obj = BTreeMap::new();
                for entry in map.iter() {
                    let (k_sp, v_sp) = &*entry;
                    let k = fallback_raw_aligned_value(k_sp);
                    let v = decode_nested_state_value(v_sp, &TypeDescriptor::Unknown);
                    obj.insert(stringify_runtime_key(&k), v);
                }
                RuntimeValue::Object(obj)
            }
        },
        StateValue::Array(arr) => match unwrapped {
            TypeDescriptor::List { of } => {
                if is_cons_list_node(arr) {
                    RuntimeValue::Array(decode_cons_list(sv, of))
                } else {
                    RuntimeValue::Array(
                        arr.iter()
                            .map(|item| decode_nested_state_value(&item, of))
                            .collect(),
                    )
                }
            }
            _ => RuntimeValue::Array(
                arr.iter()
                    .map(|item| decode_nested_state_value(&item, &TypeDescriptor::Unknown))
                    .collect(),
            ),
        },
        StateValue::BoundedMerkleTree(tree) => {
            let (root, depth, size) = inspect_bounded_tree(tree);
            let mut obj = BTreeMap::new();
            obj.insert("root".to_owned(), RuntimeValue::String(root));
            obj.insert("depth".to_owned(), RuntimeValue::Int(i128::from(depth)));
            obj.insert("size".to_owned(), RuntimeValue::Int(i128::from(size)));
            RuntimeValue::Object(obj)
        }
        other => RuntimeValue::String(format!("{other:?}")),
    }
}

fn unwrap_alias(mut desc: &TypeDescriptor) -> &TypeDescriptor {
    while let TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } = desc {
        desc = of;
    }
    desc
}

fn fallback_raw_aligned_value(av: &AlignedValue) -> RuntimeValue {
    match av.value.0.as_slice() {
        [] => RuntimeValue::Null,
        [single] => RuntimeValue::Bytes(single.0.clone()),
        many => RuntimeValue::Array(
            many.iter()
                .map(|atom| RuntimeValue::Bytes(atom.0.clone()))
                .collect(),
        ),
    }
}

fn stringify_runtime_key(v: &RuntimeValue) -> String {
    match v {
        RuntimeValue::Null => "null".to_owned(),
        RuntimeValue::Bool(b) => b.to_string(),
        RuntimeValue::Int(i) => i.to_string(),
        RuntimeValue::Bytes(b) => format!("0x{}", hex::encode(b)),
        RuntimeValue::String(s) => s.clone(),
        RuntimeValue::Array(_) | RuntimeValue::Object(_) => v.to_string(),
    }
}

fn runtime_value_rank(v: &RuntimeValue) -> u8 {
    match v {
        RuntimeValue::Null => 0,
        RuntimeValue::Bool(_) => 1,
        RuntimeValue::Int(_) => 2,
        RuntimeValue::Bytes(_) => 3,
        RuntimeValue::String(_) => 4,
        RuntimeValue::Array(_) => 5,
        RuntimeValue::Object(_) => 6,
    }
}

fn cmp_runtime_value(a: &RuntimeValue, b: &RuntimeValue) -> Ordering {
    let rank_cmp = runtime_value_rank(a).cmp(&runtime_value_rank(b));
    if rank_cmp != Ordering::Equal {
        return rank_cmp;
    }
    match (a, b) {
        (RuntimeValue::Bool(x), RuntimeValue::Bool(y)) => x.cmp(y),
        (RuntimeValue::Int(x), RuntimeValue::Int(y)) => x.cmp(y),
        (RuntimeValue::Bytes(x), RuntimeValue::Bytes(y)) => x.cmp(y),
        (RuntimeValue::String(x), RuntimeValue::String(y)) => x.cmp(y),
        (RuntimeValue::Array(xs), RuntimeValue::Array(ys)) => {
            for (x, y) in xs.iter().zip(ys.iter()) {
                let c = cmp_runtime_value(x, y);
                if c != Ordering::Equal {
                    return c;
                }
            }
            xs.len().cmp(&ys.len())
        }
        (RuntimeValue::Object(xs), RuntimeValue::Object(ys)) => {
            for ((kx, vx), (ky, vy)) in xs.iter().zip(ys.iter()) {
                let kc = kx.cmp(ky);
                if kc != Ordering::Equal {
                    return kc;
                }
                let vc = cmp_runtime_value(vx, vy);
                if vc != Ordering::Equal {
                    return vc;
                }
            }
            xs.len().cmp(&ys.len())
        }
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::onchain_runtime::state::ContractMaintenanceAuthority;
    use moonproof_ledger::storage::arena::Sp;
    use moonproof_ledger::storage::storage::{Array as StorageArray, HashMap as StorageMap};
    use moonproof_runtime_ir::ir::{IntLit, StructField};

    fn state_with_slots(slots: Vec<StateValue<InMemoryDB>>) -> ContractState<InMemoryDB> {
        ContractState::<InMemoryDB>::new(
            StateValue::Array(StorageArray::from(slots)),
            StorageMap::new(),
            ContractMaintenanceAuthority::default(),
        )
    }

    fn field(name: &str, index: u32, storage: Storage) -> LedgerField {
        LedgerField {
            name: name.to_owned(),
            index: vec![index],
            exported: true,
            storage,
        }
    }

    #[test]
    fn decode_aligned_value_handles_primitives_and_structs() {
        let desc = TypeDescriptor::Struct {
            name: "Pair".to_owned(),
            elements: vec![
                StructField {
                    name: "flag".to_owned(),
                    field_type: TypeDescriptor::Boolean,
                },
                StructField {
                    name: "amount".to_owned(),
                    field_type: TypeDescriptor::Uint {
                        maxval: IntLit::from_u128(u128::from(u64::MAX)),
                        alignment_bytes: None,
                    },
                },
            ],
        };
        let av = AlignedValue::concat([&AlignedValue::from(true), &AlignedValue::from(123u64)]);
        let rv = decode_aligned_value_by_descriptor(&av, &desc);
        assert_eq!(rv.field("flag"), Some(&RuntimeValue::Bool(true)));
        assert_eq!(rv.field("amount"), Some(&RuntimeValue::Int(123)));
    }

    fn u64_desc() -> TypeDescriptor {
        TypeDescriptor::Uint {
            maxval: IntLit::from_u128(u128::from(u64::MAX)),
            alignment_bytes: None,
        }
    }

    fn all_seven_ir() -> MoonIr {
        let mut ir = MoonIr::new_v3("0.1", "0.1", "0.1");
        ir.add_ledger_field(field("count", 0, Storage::Counter));
        ir.add_ledger_field(field(
            "flag",
            1,
            Storage::Cell {
                of: TypeDescriptor::Boolean,
            },
        ));
        ir.add_ledger_field(field(
            "balances",
            2,
            Storage::Map {
                key: u64_desc(),
                value: u64_desc(),
            },
        ));
        ir.add_ledger_field(field("members", 3, Storage::Set { of: u64_desc() }));
        ir.add_ledger_field(field("queue", 4, Storage::List { of: u64_desc() }));
        ir.add_ledger_field(field(
            "tree",
            5,
            Storage::MerkleTree {
                of: TypeDescriptor::Field,
            },
        ));
        ir.add_ledger_field(field(
            "htree",
            6,
            Storage::HistoricMerkleTree {
                of: TypeDescriptor::Field,
            },
        ));
        ir
    }

    #[test]
    fn inspect_ledger_decodes_all_seven_adts() {
        let ir = all_seven_ir();

        let mut map = StorageMap::new();
        map = map.insert(
            AlignedValue::from(2u64),
            StateValue::Cell(Sp::new(AlignedValue::from(200u64))),
        );
        map = map.insert(
            AlignedValue::from(1u64),
            StateValue::Cell(Sp::new(AlignedValue::from(100u64))),
        );

        let mut set = StorageMap::new();
        set = set.insert(AlignedValue::from(9u64), StateValue::Null);
        set = set.insert(AlignedValue::from(3u64), StateValue::Null);

        let list = StateValue::Array(StorageArray::from(vec![
            StateValue::Cell(Sp::new(AlignedValue::from(10u64))),
            StateValue::Cell(Sp::new(AlignedValue::from(20u64))),
        ]));

        let mt = StateValue::Array(StorageArray::from(vec![
            StateValue::BoundedMerkleTree(MerkleTree::<(), InMemoryDB>::blank(8)),
            StateValue::Cell(Sp::new(AlignedValue::from(4u64))),
        ]));

        let mut history = StorageMap::new();
        history = history.insert(AlignedValue::from(1u64), StateValue::Null);
        let hmt = StateValue::Array(StorageArray::from(vec![
            StateValue::BoundedMerkleTree(MerkleTree::<(), InMemoryDB>::blank(10)),
            StateValue::Cell(Sp::new(AlignedValue::from(2u64))),
            StateValue::Map(history),
        ]));

        let state = state_with_slots(vec![
            StateValue::Cell(Sp::new(AlignedValue::from(7u64))),
            StateValue::Cell(Sp::new(AlignedValue::from(true))),
            StateValue::Map(map),
            StateValue::Map(set),
            list,
            mt,
            hmt,
        ]);

        let inspected = inspect_ledger(&ir, &state).expect("inspect_ledger succeeds");
        assert_eq!(inspected.len(), 7);
        assert_eq!(inspected["count"].as_counter(), Some(7));
        assert_eq!(inspected["flag"].as_cell(), Some(&RuntimeValue::Bool(true)));
        assert_eq!(
            inspected["balances"].as_map(),
            Some(
                &[
                    (RuntimeValue::Int(1), RuntimeValue::Int(100)),
                    (RuntimeValue::Int(2), RuntimeValue::Int(200)),
                ][..]
            )
        );
        assert_eq!(
            inspected["members"].as_set(),
            Some(&[RuntimeValue::Int(3), RuntimeValue::Int(9)][..])
        );
        assert_eq!(
            inspected["queue"].as_list(),
            Some(&[RuntimeValue::Int(10), RuntimeValue::Int(20)][..])
        );
        assert!(matches!(
            inspected["tree"],
            LedgerValue::MerkleTree {
                size: 4,
                depth: 8,
                ..
            }
        ));
        assert!(matches!(
            inspected["htree"],
            LedgerValue::HistoricMerkleTree {
                size: 2,
                depth: 10,
                history_len: 1,
                ..
            }
        ));

        let single = read_ledger_field(&ir, &state, "count").expect("read single field");
        assert_eq!(single, LedgerValue::Counter(7));
        assert!(read_ledger_field(&ir, &state, "does_not_exist").is_err());
    }

    #[test]
    fn pretty_renders_every_variant() {
        assert_eq!(LedgerValue::Counter(5).pretty(), "5");
        assert_eq!(
            LedgerValue::Cell(RuntimeValue::Bool(false)).pretty(),
            "false"
        );
        assert_eq!(
            LedgerValue::Map(vec![(RuntimeValue::Int(1), RuntimeValue::Int(2))]).pretty(),
            "{1 => 2}"
        );
        assert_eq!(
            LedgerValue::Set(vec![RuntimeValue::Int(3)]).pretty(),
            "Set{3}"
        );
        assert_eq!(
            LedgerValue::List(vec![RuntimeValue::Int(4), RuntimeValue::Int(5)]).pretty(),
            "[4, 5]"
        );
        assert_eq!(
            LedgerValue::MerkleTree {
                root: "0xabcd".to_owned(),
                size: 1,
                depth: 8,
            }
            .pretty(),
            "MerkleTree(depth=8, size=1, root=0xabcd)"
        );
        assert_eq!(
            LedgerValue::HistoricMerkleTree {
                root: String::new(),
                size: 0,
                depth: 10,
                history_len: 3,
            }
            .pretty(),
            "HistoricMerkleTree(depth=10, size=0, history=3, root=<empty>)"
        );
        assert_eq!(LedgerValue::Raw("Null".to_owned()).pretty(), "Raw(Null)");
    }
}
