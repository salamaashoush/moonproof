//! Atom-buffer + merkle-tree snapshot types for ledger reads.
//!
//! The async ledger field readers (`read_counter_atoms`,
//! `read_cell_atoms`, `read_map_atoms`, `read_set_atoms`,
//! `read_list_atoms`, `read_merkle_tree_atoms`,
//! `read_historic_merkle_tree_atoms`) live in
//! [`moonproof_host::ledger_readers`] — they require a
//! `PublicDataProvider` which would pull a heavy network dep into
//! this wasm-friendly crate.
//!
//! Each `AtomBuffer` is the language-agnostic surface produced by
//! storage-shape readers; the descriptor walker in
//! [`crate::ir::descriptor`] turns it into a typed
//! [`moonproof_runtime_ir::RuntimeValue`].

use midnight_base_crypto::fab::{AlignedValue, ValueAtom};
use midnight_onchain_runtime::state::StateValue;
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

/// Internal helper used by ledger readers (in `moonproof_host`) to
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
