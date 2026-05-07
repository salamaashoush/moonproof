//! Generic ledger-field readers — fetch one `StateValue` slot from
//! the contract's root array and surface it as raw atom buffers
//! ([`AtomBuffer`]) for downstream typed decoders.
//!
//! Language-agnostic. The single descriptor walker in
//! [`crate::walker`] turns these atom buffers into
//! [`moonproof_runtime_ir::RuntimeValue`]; per-language emitters
//! (Rust, TypeScript via napi/wasm, Swift/Python/etc via uniffi)
//! project from there into typed shapes. No JSON intermediate, no
//! per-byte hex round-trip.
//!
//! Each `read_<shape>_atoms` covers one storage variant — Counter /
//! Cell / Map / Set / List / MerkleTree / HistoricMerkleTree:
//!
//! - `Counter` / `Cell<T>`: returns one [`AtomBuffer`] containing the
//!   atoms of a single [`AlignedValue`].
//! - `Map<K, V>`: returns one entry per key — `(key_atoms,
//!   value_atoms)` — preserving insertion order.
//! - `Set<T>`: returns one entry per element (encoded on-chain as
//!   `Map<T, Null>` so values are dropped).
//! - `List<T>`: returns one entry per slot (≤ 16).
//! - `MerkleTree<depth, T>` / `HistoricMerkleTree<depth, T>`: returns
//!   a typed snapshot ([`MerkleTreeSnapshot`] /
//!   [`HistoricMerkleTreeSnapshot`]) — the storage shape is
//!   structural, not atom-shaped, so root+height is the canonical
//!   surface.
//!
//! Human-readable display (CLI `contract read --json`, REPL
//! `c.ledger.<field>()`) routes the atoms through the
//! descriptor-aware projector in [`crate::ir::descriptor`] which
//! produces `serde_json::Value`. That projector is shared with the
//! IR executor (popeq result decoding), so it stays generic.

use midnight_base_crypto::fab::{AlignedValue, ValueAtom};
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::StateValue;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime_ir::ir::TypeDescriptor;
use serde_json::Value as JsonValue;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::{HasPublicData, PublicDataProvider};

/// Raw atom buffer — sequence of [`midnight_base_crypto::fab::ValueAtom`]
/// values. Wraps `Vec<ValueAtom>` directly so downstream walkers can
/// pass `&buf.atoms` straight into
/// [`super::ir::descriptor::decode_aligned_value`] without
/// reconstructing a second `Vec<ValueAtom>` per read (saves one
/// per-atom byte-buffer clone on every ledger access).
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

    /// Convert an inline `StateValue` (Map value slot, List entry,
    /// …) into an `AtomBuffer`. `StateValue::Null` becomes an empty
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
/// root + height. Mirrors the midnight-js `MerkleTree` view
/// surface.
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

/// Internal: pull the contract's root `StateValue::Array` and return
/// the cell at `index`. Shared by every reader below.
async fn fetch_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<StateValue<InMemoryDB>> {
    let state = providers
        .public_data()
        .query_contract_state(address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "no contract deployed at {}",
                crate::state::contract_address_to_hex(address),
            ))
        })?;
    let inner = match state.data.get_ref() {
        StateValue::Array(arr) => {
            let len = arr.len();
            arr.get(index).map(|sp| (*sp).clone()).ok_or_else(|| {
                ContractRuntimeError::Provider {
                    provider: "runtime::ledger",
                    message: format!(
                        "ledger field index {index} out of range (state has {len} elements)"
                    ),
                }
            })?
        }
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: format!("expected ledger root to be StateValue::Array, got {other:?}"),
            });
        }
    };
    Ok(inner)
}

/// Read a `Counter`-storage ledger field. The Counter is encoded as
/// a single-cell `AlignedValue`; the atom buffer carries one atom
/// (the u64-bounded count, byte-packed).
pub async fn read_counter_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::Cell(sp) => Ok(AtomBuffer::from_aligned(&**sp)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Counter cell at index {index}, got {other:?}"),
        }),
    }
}

/// Read a `Cell<T>`-storage ledger field. Returns the atoms of the
/// stored `AlignedValue`; the codegen-emitted decoder walks them
/// against the inlined descriptor.
pub async fn read_cell_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::Cell(sp) => Ok(AtomBuffer::from_aligned(&**sp)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Cell at index {index}, got {other:?}"),
        }),
    }
}

/// Read a `Map<K, V>`-storage ledger field. Returns one entry per
/// stored key — `(key_atoms, value_atoms)` — in the iteration order
/// the on-chain `StateValue::Map` exposes (BTree-ordered by serialised
/// key).
pub async fn read_map_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<(AtomBuffer, AtomBuffer)>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Map at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, v_sp) = &*entry;
        out.push((AtomBuffer::from_aligned(&**k_sp), AtomBuffer::from_inline(&*v_sp)?));
    }
    Ok(out)
}

/// Read a `Set<T>`-storage ledger field. On-chain `Set<T>` is a
/// `Map<T, Null>`; we drop the (always-empty) value slot and surface
/// only the keys.
pub async fn read_set_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Set at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, _) = &*entry;
        out.push(AtomBuffer::from_aligned(&**k_sp));
    }
    Ok(out)
}

/// Read a `List<T>`-storage ledger field. On-chain `List<T>` is a
/// `StateValue::Array` of inlined entries (≤ 16); each entry's atoms
/// are returned in storage order.
pub async fn read_list_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Array(arr) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected List at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(arr.len() as usize);
    for item in arr.iter() {
        out.push(AtomBuffer::from_inline(&*item)?);
    }
    Ok(out)
}

/// Read a `MerkleTree<depth, T>`-storage ledger field. The on-chain
/// representation is structural (not atom-shaped); this returns the
/// canonical view (root + height) the codegen-emitted Rust uses.
pub async fn read_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<MerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::BoundedMerkleTree(tree) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected MerkleTree at index {index}, got {cell:?}"),
        });
    };
    Ok(MerkleTreeSnapshot {
        root: merkle_root_bytes(tree),
        height: tree.height(),
    })
}

/// Read a `HistoricMerkleTree<depth, T>`-storage ledger field. The
/// runtime represents this either as a single `BoundedMerkleTree`
/// (no history yet) or a `StateValue::Array` whose first slot is the
/// live tree and remaining slots are the rolling history window.
pub async fn read_historic_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<HistoricMerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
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
            message: format!("expected HistoricMerkleTree at index {index}, got {other:?}"),
        }),
    }
}

fn merkle_root_bytes<A: midnight_storage::Storable<InMemoryDB>>(
    tree: &midnight_transient_crypto::merkle_tree::MerkleTree<A, InMemoryDB>,
) -> Vec<u8> {
    match tree.root() {
        Some(d) => d.0.as_le_bytes().to_vec(),
        None => Vec::new(),
    }
}

/// Project atoms through the descriptor-aware decoder for **display
/// purposes only** (CLI `contract read --json`, REPL
/// `c.ledger.<field>()`). Codegen-emitted typed bindings should walk
/// the atoms directly via their language-specific `AtomCursor`; this
/// helper exists because the dynamic surfaces (CLI / REPL) don't have
/// per-contract typed code at hand and need a generic descriptor-
/// driven projection for human-readable output.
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
    let v = crate::ir::descriptor::decode_aligned_value(descriptor, &atoms, &mut cursor).map_err(
        |e| ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("decoding {descriptor:?}: {e}"),
        },
    )?;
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
