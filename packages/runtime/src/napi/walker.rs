//! Bindings for [`moonproof_runtime::walker`] — descriptor walker
//! primitives. Mirrors every public item: the storage-shape walkers
//! (`walk_counter` / `walk_cell` / `walk_map` / `walk_set` / `walk_list`
//! / `walk_merkle_tree` / `walk_historic_merkle_tree`) plus the
//! atom-flat encoders (`encode_literal` / `encode_default` /
//! `encode_uint` / `encode_field` / `encode_bytes` / `encode_bool`)
//! and decoders (`decode_aligned_value_full`,
//! `atom_buffer_to_aligned`, `json_as_u128`).
//!
//! Atom buffers cross NAPI as [`AtomBuffer`] records (one `Uint8Array` per
//! atom). `AlignedValue` results cross as tagged-serialize bytes so
//! the JS side can hand them straight to the on-chain VM-shape APIs
//! without reaching for midnight crates directly.

use moonproof_ledger::base_crypto::fab::{AlignedValue, ValueAtom};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::contract_state::{HistoricMerkleTreeSnapshot, MapEntry, MerkleTreeSnapshot};
use crate::napi::runtime_value::RuntimeValue;

// =====================================================================
// AtomBuffer wire shape
// =====================================================================

/// Sequence of [`moonproof_ledger::base_crypto::fab::ValueAtom`] values surfaced
/// to JS as one `Uint8Array` per atom. Empty buffer = canonical `Null`
/// representation in inlined positions (e.g. a `Map<K, Null>`-backed
/// `Set` value slot).
#[napi(object)]
pub struct AtomBuffer {
    pub atoms: Vec<Uint8Array>,
}

impl AtomBuffer {
    pub(crate) fn from_rust(buf: rt_ledger::AtomBuffer) -> Self {
        Self {
            atoms: buf
                .atoms
                .into_iter()
                .map(|a| Uint8Array::from(a.0))
                .collect(),
        }
    }

    pub(crate) fn into_rust(self) -> rt_ledger::AtomBuffer {
        rt_ledger::AtomBuffer {
            atoms: self
                .atoms
                .into_iter()
                .map(|b| ValueAtom(b.to_vec()))
                .collect(),
        }
    }
}

// =====================================================================
// Storage-shape walkers
// =====================================================================

/// Walk a `Counter` snapshot — always 8-byte unsigned. Returns the
/// projected [`moonproof_runtime_ir::RuntimeValue::Int`].
#[napi]
pub fn walk_counter(buf: AtomBuffer) -> Result<RuntimeValue> {
    let v = rt_walker::walk_counter(&buf.into_rust()).map_err(walker_err)?;
    Ok(RuntimeValue(v))
}

/// Walk a `Cell<T>` snapshot — typed by the inline descriptor.
#[napi]
pub fn walk_cell(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<RuntimeValue> {
    let d = parse_descriptor(&descriptor_json, "cell")?;
    let v = rt_walker::walk_cell(&d, &buf.into_rust()).map_err(walker_err)?;
    Ok(RuntimeValue(v))
}

/// Walk a `Map<K, V>` snapshot. Values use the descriptor walker — an
/// empty atom buffer in the value slot decodes as
/// [`moonproof_runtime_ir::RuntimeValue::Null`], matching the on-chain
/// `Set<T>` = `Map<T, Null>` pattern.
#[napi]
pub fn walk_map(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    key_descriptor_json: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value_descriptor_json: String,
    entries: Vec<MapEntryAtoms>,
) -> Result<Vec<MapEntry>> {
    let key_d = parse_descriptor(&key_descriptor_json, "map key")?;
    let val_d = parse_descriptor(&value_descriptor_json, "map value")?;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let k = rt_walker::walk_cell(&key_d, &entry.key.into_rust()).map_err(walker_err)?;
        let v_buf = entry.value.into_rust();
        let v = if v_buf.atoms.is_empty() {
            moonproof_runtime_ir::RuntimeValue::Null
        } else {
            rt_walker::walk_cell(&val_d, &v_buf).map_err(walker_err)?
        };
        out.push(MapEntry {
            key: RuntimeValue(k),
            value: RuntimeValue(v),
        });
    }
    Ok(out)
}

/// Walk a `Set<T>` snapshot.
#[napi]
pub fn walk_set(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    entries: Vec<AtomBuffer>,
) -> Result<Vec<RuntimeValue>> {
    let d = parse_descriptor(&descriptor_json, "set")?;
    let mut out = Vec::with_capacity(entries.len());
    for buf in entries {
        let v = rt_walker::walk_cell(&d, &buf.into_rust()).map_err(walker_err)?;
        out.push(RuntimeValue(v));
    }
    Ok(out)
}

/// Walk a `List<T>` snapshot.
#[napi]
pub fn walk_list(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    entries: Vec<AtomBuffer>,
) -> Result<Vec<RuntimeValue>> {
    let d = parse_descriptor(&descriptor_json, "list")?;
    let mut out = Vec::with_capacity(entries.len());
    for buf in entries {
        let v = if buf.atoms.is_empty() {
            moonproof_runtime_ir::RuntimeValue::Null
        } else {
            rt_walker::walk_cell(&d, &buf.into_rust()).map_err(walker_err)?
        };
        out.push(RuntimeValue(v));
    }
    Ok(out)
}

/// Walk a `MerkleTree<depth, T>` snapshot into a typed
/// `moonproof_runtime_ir::RuntimeValue::Object { root: bytes, height: int }`.
#[napi]
pub fn walk_merkle_tree(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    snap: MerkleTreeSnapshot,
) -> Result<RuntimeValue> {
    let rs = napi_merkle_snap_to_rust(&snap)?;
    Ok(RuntimeValue(rt_walker::walk_merkle_tree(&rs)))
}

/// Walk a `HistoricMerkleTree<depth, T>` snapshot.
#[napi]
pub fn walk_historic_merkle_tree(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    snap: HistoricMerkleTreeSnapshot,
) -> Result<RuntimeValue> {
    let rs = napi_historic_snap_to_rust(&snap)?;
    Ok(RuntimeValue(rt_walker::walk_historic_merkle_tree(&rs)))
}

// =====================================================================
// Atom-flat encoders / decoders
// =====================================================================

/// Encode a [`RuntimeValue`] under the typed descriptor into the
/// canonical [`AlignedValue`] shape the on-chain VM consumes.
/// Result is the tagged-serialize bytes — JS callers hand those
/// straight back to any `*_bytes`-shaped API.
#[napi]
pub fn encode_literal(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<Uint8Array> {
    let d = parse_descriptor(&descriptor_json, "literal")?;
    let av = rt_walker::encode_literal(&d, &value.0).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Encode the IR's "default value" for the descriptor — useful for
/// producing zero-state baselines.
#[napi]
pub fn encode_default(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
) -> Result<Uint8Array> {
    let d = parse_descriptor(&descriptor_json, "default")?;
    let av = rt_walker::encode_default(&d).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Encode an unsigned integer under a `Uint` descriptor's `maxval`.
/// `maxval_decimal` is the decimal-string repr of the IR's `IntLit`
/// upper bound (e.g. `"65535"` for a `Uint<0..65535>`).
#[napi]
pub fn encode_uint(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    maxval_decimal: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<Uint8Array> {
    let n: ethnum::I256 = maxval_decimal
        .parse()
        .map_err(|e| Error::from_reason(format!("encode_uint maxval_decimal: {e}")))?;
    let maxval = moonproof_runtime_ir::ir::IntLit(n);
    let av = rt_walker::encode_uint(&maxval, &value.0).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Encode a `Field` (32-byte BLS scalar).
#[napi]
pub fn encode_field(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<Uint8Array> {
    let av = rt_walker::encode_field(&value.0).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Encode a fixed-length `Bytes<N>` value.
#[napi]
pub fn encode_bytes(
    length: u32,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<Uint8Array> {
    let av = rt_walker::encode_bytes(length, &value.0).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Encode a boolean.
#[napi]
pub fn encode_bool(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<Uint8Array> {
    let av = rt_walker::encode_bool(&value.0).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Decode a tagged-serialized [`AlignedValue`] back into a
/// [`RuntimeValue`] under the typed descriptor. Inverse of
/// [`encode_literal`].
#[napi]
pub fn decode_aligned_value_full(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    aligned_value_bytes: Uint8Array,
) -> Result<RuntimeValue> {
    let d = parse_descriptor(&descriptor_json, "decode_aligned_value_full")?;
    let av: AlignedValue = tagged_deserialize(&mut aligned_value_bytes.as_ref())
        .map_err(|e| Error::from_reason(format!("AlignedValue deserialize: {e}")))?;
    let v = rt_walker::decode_aligned_value_full(&d, &av).map_err(walker_err)?;
    Ok(RuntimeValue(v))
}

/// Reconstruct an [`AlignedValue`] from an [`AtomBuffer`] (the shape
/// produced by storage-shape readers). Returns the tagged-serialize
/// bytes.
#[napi]
pub fn atom_buffer_to_aligned(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<Uint8Array> {
    let d = parse_descriptor(&descriptor_json, "atom_buffer_to_aligned")?;
    let av = rt_walker::atom_buffer_to_aligned(&d, &buf.into_rust()).map_err(walker_err)?;
    ser_aligned(&av)
}

/// Project a [`moonproof_runtime_ir::RuntimeValue::Int`] (or numeric string) into a `u128`
/// — used by encoders that need a width-typed integer.
#[napi]
pub fn json_as_u128(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: RuntimeValue,
) -> Result<BigInt> {
    let v = rt_walker::json_as_u128(&value.0).map_err(walker_err)?;
    Ok(BigInt::from(v))
}

// =====================================================================
// Map-walker entry record
// =====================================================================

/// One key/value pair fed into [`walk_map`] — atoms still raw, so the
/// walker can apply the typed descriptors after lookup.
#[napi(object)]
pub struct MapEntryAtoms {
    pub key: AtomBuffer,
    pub value: AtomBuffer,
}

// =====================================================================
// Helpers
// =====================================================================

fn parse_descriptor(json: &str, what: &'static str) -> Result<TypeDescriptor> {
    serde_json::from_str(json)
        .map_err(|e| Error::from_reason(format!("parse {what} descriptor JSON: {e}")))
}

fn walker_err(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

fn ser_aligned(av: &AlignedValue) -> Result<Uint8Array> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| Error::from_reason(format!("AlignedValue serialize: {e}")))?;
    Ok(Uint8Array::from(out))
}

fn napi_merkle_snap_to_rust(snap: &MerkleTreeSnapshot) -> Result<rt_ledger::MerkleTreeSnapshot> {
    let height = u8::try_from(snap.height).map_err(|_| {
        Error::from_reason(format!("merkle tree height {} past u8::MAX", snap.height))
    })?;
    Ok(rt_ledger::MerkleTreeSnapshot {
        root: snap.root.to_vec(),
        height,
    })
}

fn napi_historic_snap_to_rust(
    snap: &HistoricMerkleTreeSnapshot,
) -> Result<rt_ledger::HistoricMerkleTreeSnapshot> {
    Ok(rt_ledger::HistoricMerkleTreeSnapshot {
        live: napi_merkle_snap_to_rust(&snap.live)?,
        history: snap
            .history
            .iter()
            .map(napi_merkle_snap_to_rust)
            .collect::<Result<_>>()?,
    })
}
