//! Atom-buffer + merkle-tree snapshot types for ledger reads.
//!
//! The async ledger field readers (`read_counter_atoms`,
//! `read_cell_atoms`, `read_map_atoms`, `read_set_atoms`,
//! `read_list_atoms`, `read_merkle_tree_atoms`,
//! `read_historic_merkle_tree_atoms`) live in
//! [`moonproof_contracts::ledger_readers`] — they require a
//! `PublicDataProvider` which would pull a heavy network dep into
//! this wasm-friendly crate.
//!
//! Each `AtomBuffer` is the language-agnostic surface produced by
//! storage-shape readers; the descriptor walker in
//! [`crate::ir::descriptor`] turns it into a typed
//! [`moonproof_runtime_ir::RuntimeValue`].

use midnight_base_crypto::fab::{AlignedValue, ValueAtom};
use midnight_onchain_runtime::state::{ContractState, StateValue};
use midnight_storage::db::InMemoryDB;
use midnight_storage::Storable;
use midnight_transient_crypto::merkle_tree::MerkleTree;
use moonproof_runtime_ir::ir::TypeDescriptor;
use serde_json::Value as JsonValue;

use crate::error::{ContractRuntimeError, Result};

/// Raw atom buffer — sequence of [`midnight_base_crypto::fab::ValueAtom`]
/// values. Wraps `Vec<ValueAtom>` directly so downstream walkers can
/// pass `&buf.atoms` straight into [`crate::ir::descriptor::decode_aligned_value`]
/// without reconstructing a second `Vec<ValueAtom>` per read.
///
/// Length-zero buffer is the canonical representation of `Null` in
/// inlined positions (e.g. a `Map<K, Null>`-backed `Set` value slot).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AtomBuffer {
    pub atoms: Vec<ValueAtom>,
}

impl AtomBuffer {
    #[must_use]
    pub fn new(atoms: Vec<ValueAtom>) -> Self {
        Self { atoms }
    }

    /// Construct from raw byte buffers (one per atom). Wraps each
    /// buffer in a `ValueAtom` without copying byte contents.
    #[must_use]
    pub fn from_byte_buffers(buffers: Vec<Vec<u8>>) -> Self {
        Self {
            atoms: buffers.into_iter().map(ValueAtom).collect(),
        }
    }

    /// Borrowed view of each atom's raw bytes.
    pub fn byte_buffers(&self) -> impl Iterator<Item = &[u8]> {
        self.atoms.iter().map(|a| a.0.as_slice())
    }

    #[must_use]
    pub fn from_aligned(av: &AlignedValue) -> Self {
        Self {
            atoms: av.value.0.clone(),
        }
    }

    /// Convert an inline `StateValue` (Map value slot, List entry, …)
    /// into an `AtomBuffer`. `StateValue::Null` becomes an empty
    /// buffer so codegen can detect the absence-of-value sentinel
    /// without a separate enum.
    pub fn from_inline(sv: &StateValue<InMemoryDB>) -> Result<Self> {
        match sv {
            StateValue::Cell(av) => Ok(Self::from_aligned(&**av)),
            StateValue::Null => Ok(Self::default()),
            other => Err(ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: format!(
                    "inline StateValue {other:?} has no atom projection \
                     (expected Cell or Null)"
                ),
            }),
        }
    }
}

/// Snapshot of a `MerkleTree<depth, T>` storage field — the live
/// root + height. Mirrors the midnight-js `MerkleTree` view surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerkleTreeSnapshot {
    /// Tree root — 32 bytes when populated, empty when the tree has
    /// no leaves (matches upstream's "Option<Digest>" → empty bytes
    /// fallback).
    pub root: Vec<u8>,
    pub height: u8,
}

/// Snapshot of a `HistoricMerkleTree<depth, T>` storage field — the
/// live tree plus a bounded history window of prior roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoricMerkleTreeSnapshot {
    pub live: MerkleTreeSnapshot,
    pub history: Vec<MerkleTreeSnapshot>,
}

/// Internal helper used by ledger readers (in `moonproof_contracts`) to
/// extract a `MerkleTreeSnapshot` from a midnight-storage tree.
#[doc(hidden)]
pub fn merkle_root_bytes<A: Storable<InMemoryDB>>(
    tree: &MerkleTree<A, InMemoryDB>,
) -> Vec<u8> {
    match tree.root() {
        Some(d) => d.0.as_le_bytes().to_vec(),
        None => Vec::new(),
    }
}

/// Pull the cell at `index` from the contract's root state array.
///
/// Pure-compute helper used by codegen-emitted ledger views: the
/// caller hands in a ContractState already fetched from the indexer
/// (or built locally), and this returns a clone of the inline
/// StateValue at that index.
pub fn field_at(state: &ContractState<InMemoryDB>, index: usize) -> Result<StateValue<InMemoryDB>> {
    match state.data.get_ref() {
        StateValue::Array(arr) => {
            let len = arr.len();
            arr.get(index).map(|sp| (*sp).clone()).ok_or_else(|| {
                ContractRuntimeError::Provider {
                    provider: "runtime::ledger",
                    message: format!(
                        "ledger field index {index} out of range (state has {len} elements)"
                    ),
                }
            })
        }
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected ledger root to be StateValue::Array, got {other:?}"),
        }),
    }
}

/// Decode a `Counter`-storage cell into its [`AtomBuffer`].
pub fn counter_atoms(sv: &StateValue<InMemoryDB>) -> Result<AtomBuffer> {
    match sv {
        StateValue::Cell(av) => Ok(AtomBuffer::from_aligned(&**av)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Counter cell, got {other:?}"),
        }),
    }
}

/// Decode a `Cell<T>`-storage cell into its [`AtomBuffer`].
pub fn cell_atoms(sv: &StateValue<InMemoryDB>) -> Result<AtomBuffer> {
    match sv {
        StateValue::Cell(av) => Ok(AtomBuffer::from_aligned(&**av)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Cell, got {other:?}"),
        }),
    }
}

/// Decode a `Map<K, V>`-storage cell into one entry per stored key.
pub fn map_entries(sv: &StateValue<InMemoryDB>) -> Result<Vec<(AtomBuffer, AtomBuffer)>> {
    let StateValue::Map(map) = sv else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Map, got {sv:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, v_sp) = &*entry;
        out.push((AtomBuffer::from_aligned(&**k_sp), AtomBuffer::from_inline(&v_sp)?));
    }
    Ok(out)
}

/// Decode a `Set<T>`-storage cell into one entry per element.
pub fn set_entries(sv: &StateValue<InMemoryDB>) -> Result<Vec<AtomBuffer>> {
    let StateValue::Map(map) = sv else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Set, got {sv:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, _) = &*entry;
        out.push(AtomBuffer::from_aligned(&**k_sp));
    }
    Ok(out)
}

/// Decode a `List<T>`-storage cell into one entry per slot.
pub fn list_entries(sv: &StateValue<InMemoryDB>) -> Result<Vec<AtomBuffer>> {
    let StateValue::Array(arr) = sv else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected List, got {sv:?}"),
        });
    };
    let mut out = Vec::with_capacity(arr.len() as usize);
    for item in arr.iter() {
        out.push(AtomBuffer::from_inline(&item)?);
    }
    Ok(out)
}

/// Decode a `MerkleTree<depth, T>`-storage cell into its snapshot.
pub fn merkle_tree_snapshot(sv: &StateValue<InMemoryDB>) -> Result<MerkleTreeSnapshot> {
    let StateValue::BoundedMerkleTree(tree) = sv else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected MerkleTree, got {sv:?}"),
        });
    };
    Ok(MerkleTreeSnapshot {
        root: merkle_root_bytes(tree),
        height: tree.height(),
    })
}

/// Decode a `HistoricMerkleTree<depth, T>`-storage cell into its snapshot.
pub fn historic_merkle_tree_snapshot(
    sv: &StateValue<InMemoryDB>,
) -> Result<HistoricMerkleTreeSnapshot> {
    match sv {
        StateValue::BoundedMerkleTree(mt) => Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: merkle_root_bytes(mt),
                height: mt.height(),
            },
            history: Vec::new(),
        }),
        StateValue::Array(arr) => {
            let live_sp = arr.get(0).ok_or_else(|| ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: "HistoricMerkleTree array empty".to_owned(),
            })?;
            let live = match &*live_sp {
                StateValue::BoundedMerkleTree(mt) => MerkleTreeSnapshot {
                    root: merkle_root_bytes(mt),
                    height: mt.height(),
                },
                other => {
                    return Err(ContractRuntimeError::Provider {
                        provider: "runtime::ledger",
                        message: format!(
                            "HistoricMerkleTree slot 0 was not a MerkleTree: {other:?}"
                        ),
                    });
                }
            };
            let mut history = Vec::new();
            for i in 1..arr.len() {
                if let Some(slot) = arr.get(i) {
                    if let StateValue::BoundedMerkleTree(mt) = &*slot {
                        history.push(MerkleTreeSnapshot {
                            root: merkle_root_bytes(mt),
                            height: mt.height(),
                        });
                    }
                }
            }
            Ok(HistoricMerkleTreeSnapshot { live, history })
        }
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected HistoricMerkleTree, got {other:?}"),
        }),
    }
}

/// Project atoms through the descriptor-aware decoder for **display
/// purposes only** (CLI `contract read --json`, REPL
/// `c.ledger.<field>()`).
///
/// Reuses [`crate::ir::descriptor::decode_aligned_value`] — the same
/// projector the IR executor uses to decode popeq results — so
/// display shape and on-chain shape stay in lockstep.
pub fn project_atoms_as_json(
    buf: &AtomBuffer,
    descriptor: &TypeDescriptor,
) -> Result<JsonValue> {
    let atoms: &[ValueAtom] = &buf.atoms;
    let mut cursor = 0;
    let v =
        crate::ir::descriptor::decode_aligned_value(descriptor, atoms, &mut cursor).map_err(|e| {
            ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: format!("decoding {descriptor:?}: {e}"),
            }
        })?;
    if cursor < atoms.len() {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!(
                "atom buffer had {} atoms, descriptor consumed {}",
                atoms.len(),
                cursor
            ),
        });
    }
    Ok(v.into())
}
