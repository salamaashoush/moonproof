//! Bindings for [`moonproof_runtime::walker`] — descriptor walker
//! primitives. Mirrors every public item:
//! - storage-shape walkers (`walk_counter` / `walk_cell` / `walk_map` /
//!   `walk_set` / `walk_list` / `walk_merkle_tree` /
//!   `walk_historic_merkle_tree`)
//! - atom-flat encoders (`encode_literal` / `encode_default` /
//!   `encode_uint` / `encode_field` / `encode_bytes` / `encode_bool`)
//! - decoders (`decode_aligned_value_full`, `atom_buffer_to_aligned`,
//!   `json_as_u128`)
//!
//! Atom buffers cross the FFI as [`AtomBuffer`] records (one
//! `Vec<u8>` per atom). `AlignedValue` results cross as
//! tagged-serialize bytes. Descriptors cross as JSON strings (same
//! pattern as the napi side — keeps the bindgen surface narrow).

use moonproof_ledger::base_crypto::fab::{AlignedValue, ValueAtom};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue as IrValue;

use crate::contract_state::{HistoricMerkleTreeSnapshot, MapEntry, MerkleTreeSnapshot};
use crate::error::RuntimeError;
use crate::runtime_value::RuntimeValue;

// =====================================================================
// AtomBuffer wire shape
// =====================================================================

/// Sequence of [`moonproof_ledger::base_crypto::fab::ValueAtom`] values surfaced
/// to hosts as one `Vec<u8>` per atom. Empty buffer = canonical `Null`
/// representation in inlined positions.
#[derive(Clone, uniffi::Record)]
pub struct AtomBuffer {
    pub atoms: Vec<Vec<u8>>,
}

impl AtomBuffer {
    pub fn from_rust(buf: rt_ledger::AtomBuffer) -> Self {
        Self {
            atoms: buf.atoms.into_iter().map(|a| a.0).collect(),
        }
    }

    pub fn into_rust(self) -> rt_ledger::AtomBuffer {
        rt_ledger::AtomBuffer {
            atoms: self.atoms.into_iter().map(ValueAtom).collect(),
        }
    }
}

/// One key/value pair fed into [`walk_map`] — atoms still raw, so the
/// walker can apply the typed descriptors after lookup.
#[derive(Clone, uniffi::Record)]
pub struct MapEntryAtoms {
    pub key: AtomBuffer,
    pub value: AtomBuffer,
}

// =====================================================================
// Storage-shape walkers
// =====================================================================

/// Walk a `Counter` snapshot — always 8-byte unsigned.
#[uniffi::export]
pub fn walk_counter(buf: AtomBuffer) -> Result<RuntimeValue, RuntimeError> {
    let v = rt_walker::walk_counter(&buf.into_rust())?;
    Ok(v.into())
}

/// Walk a `Cell<T>` snapshot — typed by the inline descriptor.
#[uniffi::export]
pub fn walk_cell(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<RuntimeValue, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "cell")?;
    let v = rt_walker::walk_cell(&d, &buf.into_rust())?;
    Ok(v.into())
}

/// Walk a `Map<K, V>` snapshot. Empty value buffer (the on-chain
/// `Set<T>` = `Map<T, Null>` pattern) decodes as `Null`.
#[uniffi::export]
pub fn walk_map(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    key_descriptor_json: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    value_descriptor_json: String,
    entries: Vec<MapEntryAtoms>,
) -> Result<Vec<MapEntry>, RuntimeError> {
    let key_d = parse_descriptor(&key_descriptor_json, "map key")?;
    let val_d = parse_descriptor(&value_descriptor_json, "map value")?;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let k = rt_walker::walk_cell(&key_d, &entry.key.into_rust())?;
        let v_buf = entry.value.into_rust();
        let v = if v_buf.atoms.is_empty() {
            IrValue::Null
        } else {
            rt_walker::walk_cell(&val_d, &v_buf)?
        };
        out.push(MapEntry {
            key: k.into(),
            value: v.into(),
        });
    }
    Ok(out)
}

/// Walk a `Set<T>` snapshot.
#[uniffi::export]
pub fn walk_set(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    entries: Vec<AtomBuffer>,
) -> Result<Vec<RuntimeValue>, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "set")?;
    let mut out = Vec::with_capacity(entries.len());
    for buf in entries {
        let v = rt_walker::walk_cell(&d, &buf.into_rust())?;
        out.push(v.into());
    }
    Ok(out)
}

/// Walk a `List<T>` snapshot.
#[uniffi::export]
pub fn walk_list(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    entries: Vec<AtomBuffer>,
) -> Result<Vec<RuntimeValue>, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "list")?;
    let mut out = Vec::with_capacity(entries.len());
    for buf in entries {
        let v = if buf.atoms.is_empty() {
            IrValue::Null
        } else {
            rt_walker::walk_cell(&d, &buf.into_rust())?
        };
        out.push(v.into());
    }
    Ok(out)
}

/// Walk a `MerkleTree<depth, T>` snapshot.
#[uniffi::export]
pub fn walk_merkle_tree(snap: MerkleTreeSnapshot) -> RuntimeValue {
    let rs = ffi_merkle_to_rust(snap);
    rt_walker::walk_merkle_tree(&rs).into()
}

/// Walk a `HistoricMerkleTree<depth, T>` snapshot.
#[uniffi::export]
pub fn walk_historic_merkle_tree(snap: HistoricMerkleTreeSnapshot) -> RuntimeValue {
    let rs = ffi_historic_to_rust(snap);
    rt_walker::walk_historic_merkle_tree(&rs).into()
}

// =====================================================================
// Atom-flat encoders / decoders
// =====================================================================

/// Encode a [`RuntimeValue`] under the typed descriptor into the
/// canonical `AlignedValue` shape. Result is the tagged-serialize
/// bytes.
#[uniffi::export]
pub fn encode_literal(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    value: RuntimeValue,
) -> Result<Vec<u8>, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "literal")?;
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("encode_literal: parse RuntimeValue: {e}"))
    })?;
    let av = rt_walker::encode_literal(&d, &v)?;
    ser_aligned(&av)
}

/// Encode the IR's "default value" for the descriptor.
#[uniffi::export]
pub fn encode_default(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
) -> Result<Vec<u8>, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "default")?;
    let av = rt_walker::encode_default(&d)?;
    ser_aligned(&av)
}

/// Encode an unsigned integer under a `Uint` descriptor's `maxval`.
/// `maxval_decimal` is the decimal-string repr of the IR's `IntLit`
/// upper bound (e.g. `"65535"` for a `Uint<0..65535>`).
#[uniffi::export]
pub fn encode_uint(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    maxval_decimal: String,
    value: RuntimeValue,
) -> Result<Vec<u8>, RuntimeError> {
    let n: ethnum::I256 = maxval_decimal.parse().map_err(|e| {
        RuntimeError::runtime(format!("encode_uint maxval_decimal: {e}"))
    })?;
    let maxval = moonproof_runtime_ir::ir::IntLit(n);
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("encode_uint: parse RuntimeValue: {e}"))
    })?;
    let av = rt_walker::encode_uint(&maxval, &v)?;
    ser_aligned(&av)
}

/// Encode a `Field` (32-byte BLS scalar).
#[uniffi::export]
pub fn encode_field(value: RuntimeValue) -> Result<Vec<u8>, RuntimeError> {
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("encode_field: parse RuntimeValue: {e}"))
    })?;
    let av = rt_walker::encode_field(&v)?;
    ser_aligned(&av)
}

/// Encode a fixed-length `Bytes<N>` value.
#[uniffi::export]
pub fn encode_bytes(length: u32, value: RuntimeValue) -> Result<Vec<u8>, RuntimeError> {
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("encode_bytes: parse RuntimeValue: {e}"))
    })?;
    let av = rt_walker::encode_bytes(length, &v)?;
    ser_aligned(&av)
}

/// Encode a boolean.
#[uniffi::export]
pub fn encode_bool(value: RuntimeValue) -> Result<Vec<u8>, RuntimeError> {
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("encode_bool: parse RuntimeValue: {e}"))
    })?;
    let av = rt_walker::encode_bool(&v)?;
    ser_aligned(&av)
}

/// Decode a tagged-serialized `AlignedValue` back into a
/// [`RuntimeValue`] under the typed descriptor.
#[uniffi::export]
pub fn decode_aligned_value_full(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    aligned_value_bytes: Vec<u8>,
) -> Result<RuntimeValue, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "decode_aligned_value_full")?;
    let av: AlignedValue = tagged_deserialize(&mut aligned_value_bytes.as_slice())
        .map_err(|e| RuntimeError::runtime(format!("AlignedValue deserialize: {e}")))?;
    let v = rt_walker::decode_aligned_value_full(&d, &av)?;
    Ok(v.into())
}

/// Reconstruct an `AlignedValue` from an [`AtomBuffer`]; returns the
/// tagged-serialize bytes.
#[uniffi::export]
pub fn atom_buffer_to_aligned(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    descriptor_json: String,
    buf: AtomBuffer,
) -> Result<Vec<u8>, RuntimeError> {
    let d = parse_descriptor(&descriptor_json, "atom_buffer_to_aligned")?;
    let av = rt_walker::atom_buffer_to_aligned(&d, &buf.into_rust())?;
    ser_aligned(&av)
}

/// Project a `RuntimeValue::Int` (or numeric string) into a `u128`
/// rendered as a decimal string.
#[uniffi::export]
pub fn json_as_u128(value: RuntimeValue) -> Result<String, RuntimeError> {
    let v = crate::runtime_value::into_ir_value(value).map_err(|e| {
        RuntimeError::runtime(format!("json_as_u128: parse RuntimeValue: {e}"))
    })?;
    let n = rt_walker::json_as_u128(&v)?;
    Ok(n.to_string())
}

// =====================================================================
// Helpers
// =====================================================================

fn parse_descriptor(
    json: &str,
    what: &'static str,
) -> Result<TypeDescriptor, RuntimeError> {
    serde_json::from_str(json).map_err(|e| {
        RuntimeError::runtime(format!("parse {what} descriptor JSON: {e}"))
    })
}

fn ser_aligned(av: &AlignedValue) -> Result<Vec<u8>, RuntimeError> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| RuntimeError::runtime(format!("AlignedValue serialize: {e}")))?;
    Ok(out)
}

fn ffi_merkle_to_rust(snap: MerkleTreeSnapshot) -> rt_ledger::MerkleTreeSnapshot {
    rt_ledger::MerkleTreeSnapshot {
        root: snap.root,
        height: u8::try_from(snap.height).unwrap_or(u8::MAX),
    }
}

fn ffi_historic_to_rust(snap: HistoricMerkleTreeSnapshot) -> rt_ledger::HistoricMerkleTreeSnapshot {
    rt_ledger::HistoricMerkleTreeSnapshot {
        live: ffi_merkle_to_rust(snap.live),
        history: snap.history.into_iter().map(ffi_merkle_to_rust).collect(),
    }
}
