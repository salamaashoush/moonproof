//! wasm bindings for [`moonproof_runtime::walker`] — descriptor walker
//! primitives.
//!
//! `AtomBuffer` and `MerkleTreeSnapshot`/`HistoricMerkleTreeSnapshot`
//! cross via `serde_wasm_bindgen`.

use js_sys::{BigInt as JsBigInt, Uint8Array};
use moonproof_ledger::base_crypto::fab::{AlignedValue, ValueAtom};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::wasm::runtime_value;

#[derive(Serialize, Deserialize)]
pub struct AtomBufferData {
    pub atoms: Vec<serde_bytes::ByteBuf>,
}

impl AtomBufferData {
    fn into_rust(self) -> rt_ledger::AtomBuffer {
        rt_ledger::AtomBuffer {
            atoms: self
                .atoms
                .into_iter()
                .map(|b| ValueAtom(b.into_vec()))
                .collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct MerkleSnapshotData {
    #[serde(with = "serde_bytes")]
    pub root: Vec<u8>,
    pub height: u32,
}

impl MerkleSnapshotData {
    fn into_rust(self) -> Result<rt_ledger::MerkleTreeSnapshot, JsValue> {
        let height = u8::try_from(self.height).map_err(|_| {
            JsValue::from_str(&format!("merkle tree height {} past u8::MAX", self.height))
        })?;
        Ok(rt_ledger::MerkleTreeSnapshot {
            root: self.root,
            height,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct HistoricMerkleSnapshotData {
    pub live: MerkleSnapshotData,
    pub history: Vec<MerkleSnapshotData>,
}

impl HistoricMerkleSnapshotData {
    fn into_rust(self) -> Result<rt_ledger::HistoricMerkleTreeSnapshot, JsValue> {
        Ok(rt_ledger::HistoricMerkleTreeSnapshot {
            live: self.live.into_rust()?,
            history: self
                .history
                .into_iter()
                .map(MerkleSnapshotData::into_rust)
                .collect::<Result<_, _>>()?,
        })
    }
}

#[wasm_bindgen(js_name = "walkCounter")]
pub fn walk_counter(buf: JsValue) -> Result<JsValue, JsValue> {
    let data: AtomBufferData = serde_wasm_bindgen::from_value(buf)?;
    let v = rt_walker::walk_counter(&data.into_rust()).map_err(walker_err)?;
    runtime_value::to_js(&v)
}

#[wasm_bindgen(js_name = "walkCell")]
pub fn walk_cell(descriptor_json: &str, buf: JsValue) -> Result<JsValue, JsValue> {
    let d = parse_descriptor(descriptor_json, "cell")?;
    let data: AtomBufferData = serde_wasm_bindgen::from_value(buf)?;
    let v = rt_walker::walk_cell(&d, &data.into_rust()).map_err(walker_err)?;
    runtime_value::to_js(&v)
}

#[wasm_bindgen(js_name = "walkSet")]
pub fn walk_set(descriptor_json: &str, entries: JsValue) -> Result<JsValue, JsValue> {
    let d = parse_descriptor(descriptor_json, "set")?;
    let bufs: Vec<AtomBufferData> = serde_wasm_bindgen::from_value(entries)?;
    let arr = js_sys::Array::new();
    for b in bufs {
        let v = rt_walker::walk_cell(&d, &b.into_rust()).map_err(walker_err)?;
        arr.push(&runtime_value::to_js(&v)?);
    }
    Ok(arr.into())
}

#[wasm_bindgen(js_name = "walkList")]
pub fn walk_list(descriptor_json: &str, entries: JsValue) -> Result<JsValue, JsValue> {
    let d = parse_descriptor(descriptor_json, "list")?;
    let bufs: Vec<AtomBufferData> = serde_wasm_bindgen::from_value(entries)?;
    let arr = js_sys::Array::new();
    for b in bufs {
        let buf = b.into_rust();
        let v = if buf.atoms.is_empty() {
            RuntimeValue::Null
        } else {
            rt_walker::walk_cell(&d, &buf).map_err(walker_err)?
        };
        arr.push(&runtime_value::to_js(&v)?);
    }
    Ok(arr.into())
}

#[wasm_bindgen(js_name = "walkMerkleTree")]
pub fn walk_merkle_tree(snap: JsValue) -> Result<JsValue, JsValue> {
    let data: MerkleSnapshotData = serde_wasm_bindgen::from_value(snap)?;
    let v = rt_walker::walk_merkle_tree(&data.into_rust()?);
    runtime_value::to_js(&v)
}

#[wasm_bindgen(js_name = "walkHistoricMerkleTree")]
pub fn walk_historic_merkle_tree(snap: JsValue) -> Result<JsValue, JsValue> {
    let data: HistoricMerkleSnapshotData = serde_wasm_bindgen::from_value(snap)?;
    let v = rt_walker::walk_historic_merkle_tree(&data.into_rust()?);
    runtime_value::to_js(&v)
}

#[wasm_bindgen(js_name = "encodeLiteral")]
pub fn encode_literal(descriptor_json: &str, value: JsValue) -> Result<Uint8Array, JsValue> {
    let d = parse_descriptor(descriptor_json, "literal")?;
    let v = runtime_value::from_js(value)?;
    let av = rt_walker::encode_literal(&d, &v).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "encodeDefault")]
pub fn encode_default(descriptor_json: &str) -> Result<Uint8Array, JsValue> {
    let d = parse_descriptor(descriptor_json, "default")?;
    let av = rt_walker::encode_default(&d).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "encodeUint")]
pub fn encode_uint(maxval_decimal: &str, value: JsValue) -> Result<Uint8Array, JsValue> {
    let n: ethnum::I256 = maxval_decimal
        .parse()
        .map_err(|e| JsValue::from_str(&format!("encodeUint maxval_decimal: {e}")))?;
    let maxval = moonproof_runtime_ir::ir::IntLit(n);
    let v = runtime_value::from_js(value)?;
    let av = rt_walker::encode_uint(&maxval, &v).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "encodeField")]
pub fn encode_field(value: JsValue) -> Result<Uint8Array, JsValue> {
    let v = runtime_value::from_js(value)?;
    let av = rt_walker::encode_field(&v).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "encodeBytes")]
pub fn encode_bytes(length: u32, value: JsValue) -> Result<Uint8Array, JsValue> {
    let v = runtime_value::from_js(value)?;
    let av = rt_walker::encode_bytes(length, &v).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "encodeBool")]
pub fn encode_bool(value: JsValue) -> Result<Uint8Array, JsValue> {
    let v = runtime_value::from_js(value)?;
    let av = rt_walker::encode_bool(&v).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "decodeAlignedValueFull")]
pub fn decode_aligned_value_full(
    descriptor_json: &str,
    aligned_value_bytes: &[u8],
) -> Result<JsValue, JsValue> {
    let d = parse_descriptor(descriptor_json, "decode_aligned_value_full")?;
    let av: AlignedValue = tagged_deserialize(&mut &aligned_value_bytes[..])
        .map_err(|e| JsValue::from_str(&format!("AlignedValue deserialize: {e}")))?;
    let v = rt_walker::decode_aligned_value_full(&d, &av).map_err(walker_err)?;
    runtime_value::to_js(&v)
}

#[wasm_bindgen(js_name = "atomBufferToAligned")]
pub fn atom_buffer_to_aligned(
    descriptor_json: &str,
    buf: JsValue,
) -> Result<Uint8Array, JsValue> {
    let d = parse_descriptor(descriptor_json, "atom_buffer_to_aligned")?;
    let data: AtomBufferData = serde_wasm_bindgen::from_value(buf)?;
    let av = rt_walker::atom_buffer_to_aligned(&d, &data.into_rust()).map_err(walker_err)?;
    ser_aligned(&av)
}

#[wasm_bindgen(js_name = "jsonAsU128")]
pub fn json_as_u128(value: JsValue) -> Result<JsBigInt, JsValue> {
    let v = runtime_value::from_js(value)?;
    let n = rt_walker::json_as_u128(&v).map_err(walker_err)?;
    JsBigInt::new(&JsValue::from_str(&n.to_string())).map_err(JsValue::from)
}

fn parse_descriptor(json: &str, what: &'static str) -> Result<TypeDescriptor, JsValue> {
    serde_json::from_str(json)
        .map_err(|e| JsValue::from_str(&format!("parse {what} descriptor JSON: {e}")))
}

fn walker_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn ser_aligned(av: &AlignedValue) -> Result<Uint8Array, JsValue> {
    let mut out = Vec::new();
    tagged_serialize(av, &mut out)
        .map_err(|e| JsValue::from_str(&format!("AlignedValue serialize: {e}")))?;
    Ok(Uint8Array::from(out.as_slice()))
}
