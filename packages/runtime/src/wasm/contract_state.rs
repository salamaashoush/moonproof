//! `ContractStateHandle` — opaque wasm-bindgen class wrapping
//! [`midnight_onchain_runtime::state::ContractState`] with sync
//! ledger readers. Mirrors `crate::napi::contract_state` exactly:
//! same method names, same semantics.

use std::sync::Arc;

use js_sys::{BigInt as JsBigInt, Uint8Array};
use midnight_onchain_runtime::state::ContractState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::wasm::runtime_value;

#[wasm_bindgen]
pub struct ContractStateHandle {
    pub(crate) inner: Arc<ContractState<InMemoryDB>>,
}

impl ContractStateHandle {
    pub(crate) fn from_rust(state: ContractState<InMemoryDB>) -> Self {
        Self {
            inner: Arc::new(state),
        }
    }

    pub(crate) fn as_inner(&self) -> &ContractState<InMemoryDB> {
        &self.inner
    }
}

#[wasm_bindgen]
impl ContractStateHandle {
    /// Hex-encoded tagged-serialized `ContractState`.
    #[wasm_bindgen(js_name = "fromHex")]
    pub fn from_hex(hex_str: &str) -> Result<ContractStateHandle, JsValue> {
        let bytes = hex::decode(hex_str)
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.fromHex: {e}")))?;
        Self::from_bytes_slice(&bytes)
    }

    /// Tagged-serialized `ContractState` bytes (the indexer's
    /// `contractAction.state` after hex-decode).
    #[wasm_bindgen(js_name = "fromBytes")]
    pub fn from_bytes(bytes: &[u8]) -> Result<ContractStateHandle, JsValue> {
        Self::from_bytes_slice(bytes)
    }

    #[wasm_bindgen(js_name = "toHex")]
    pub fn to_hex(&self) -> Result<String, JsValue> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.toHex: {e}")))?;
        Ok(hex::encode(out))
    }

    #[wasm_bindgen(js_name = "toBytes")]
    pub fn to_bytes(&self) -> Result<Uint8Array, JsValue> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.toBytes: {e}")))?;
        Ok(Uint8Array::from(out.as_slice()))
    }

    #[wasm_bindgen(js_name = "readCounterField")]
    pub fn read_counter_field(&self, index: u32) -> Result<JsBigInt, JsValue> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::counter_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_counter(&buf).map_err(walker_err)?;
        runtime_int_to_bigint(&v, "Counter")
    }

    #[wasm_bindgen(js_name = "readCellField")]
    pub fn read_cell_field(
        &self,
        index: u32,
        descriptor_json: &str,
    ) -> Result<JsValue, JsValue> {
        let descriptor = parse_descriptor(descriptor_json, "cell")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(&descriptor, &buf).map_err(walker_err)?;
        runtime_value::to_js(&v)
    }

    #[wasm_bindgen(js_name = "readMapField")]
    pub fn read_map_field(
        &self,
        index: u32,
        key_descriptor_json: &str,
        value_descriptor_json: &str,
    ) -> Result<JsValue, JsValue> {
        let key_d = parse_descriptor(key_descriptor_json, "map key")?;
        let value_d = parse_descriptor(value_descriptor_json, "map value")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::map_entries(&cell).map_err(rt_err)?;
        let mut out: Vec<MapEntry> = Vec::with_capacity(entries.len());
        for (k_buf, v_buf) in &entries {
            let k = rt_walker::walk_cell(&key_d, k_buf).map_err(walker_err)?;
            let v = if v_buf.atoms.is_empty() {
                RuntimeValue::Null
            } else {
                rt_walker::walk_cell(&value_d, v_buf).map_err(walker_err)?
            };
            out.push(MapEntry {
                key: runtime_value::to_js(&k)?,
                value: runtime_value::to_js(&v)?,
            });
        }
        // Serialize as plain JS array of {key, value} objects via
        // serde-wasm-bindgen — but MapEntry holds JsValue, not
        // serializable. Build the array by hand.
        let arr = js_sys::Array::new();
        for e in out {
            let obj = js_sys::Object::new();
            js_sys::Reflect::set(&obj, &JsValue::from_str("key"), &e.key)?;
            js_sys::Reflect::set(&obj, &JsValue::from_str("value"), &e.value)?;
            arr.push(&obj);
        }
        Ok(arr.into())
    }

    #[wasm_bindgen(js_name = "readSetField")]
    pub fn read_set_field(
        &self,
        index: u32,
        descriptor_json: &str,
    ) -> Result<JsValue, JsValue> {
        let descriptor = parse_descriptor(descriptor_json, "set")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::set_entries(&cell).map_err(rt_err)?;
        let arr = js_sys::Array::new();
        for buf in &entries {
            let v = rt_walker::walk_cell(&descriptor, buf).map_err(walker_err)?;
            arr.push(&runtime_value::to_js(&v)?);
        }
        Ok(arr.into())
    }

    #[wasm_bindgen(js_name = "readListField")]
    pub fn read_list_field(
        &self,
        index: u32,
        descriptor_json: &str,
    ) -> Result<JsValue, JsValue> {
        let descriptor = parse_descriptor(descriptor_json, "list")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::list_entries(&cell).map_err(rt_err)?;
        let arr = js_sys::Array::new();
        for buf in &entries {
            let v = if buf.atoms.is_empty() {
                RuntimeValue::Null
            } else {
                rt_walker::walk_cell(&descriptor, buf).map_err(walker_err)?
            };
            arr.push(&runtime_value::to_js(&v)?);
        }
        Ok(arr.into())
    }

    #[wasm_bindgen(js_name = "readMerkleTreeField")]
    pub fn read_merkle_tree_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::merkle_tree_snapshot(&cell).map_err(rt_err)?;
        merkle_snapshot_to_js(&snap)
    }

    #[wasm_bindgen(js_name = "readHistoricMerkleTreeField")]
    pub fn read_historic_merkle_tree_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::historic_merkle_tree_snapshot(&cell).map_err(rt_err)?;
        let live = merkle_snapshot_to_js(&snap.live)?;
        let history = js_sys::Array::new();
        for h in &snap.history {
            history.push(&merkle_snapshot_to_js(h)?);
        }
        let obj = js_sys::Object::new();
        js_sys::Reflect::set(&obj, &JsValue::from_str("live"), &live)?;
        js_sys::Reflect::set(&obj, &JsValue::from_str("history"), &history.into())?;
        Ok(obj.into())
    }

    #[wasm_bindgen(js_name = "projectFieldAsRuntimeValue")]
    pub fn project_field_as_runtime_value(
        &self,
        index: u32,
        descriptor_json: &str,
    ) -> Result<JsValue, JsValue> {
        self.read_cell_field(index, descriptor_json)
    }
}

impl ContractStateHandle {
    fn from_bytes_slice(bytes: &[u8]) -> Result<Self, JsValue> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut std::io::Cursor::new(bytes))
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.fromBytes: {e}")))?;
        Ok(Self {
            inner: Arc::new(state),
        })
    }
}

// =====================================================================
// Helpers
// =====================================================================

struct MapEntry {
    key: JsValue,
    value: JsValue,
}

fn parse_descriptor(json: &str, what: &'static str) -> Result<TypeDescriptor, JsValue> {
    serde_json::from_str(json)
        .map_err(|e| JsValue::from_str(&format!("parse {what} descriptor JSON: {e}")))
}

fn rt_err(e: moonproof_runtime::ContractRuntimeError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn walker_err(e: moonproof_runtime::IrDriverError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn runtime_int_to_bigint(v: &RuntimeValue, what: &'static str) -> Result<JsBigInt, JsValue> {
    match v {
        RuntimeValue::Int(i) => {
            let s = i.to_string();
            JsBigInt::new(&JsValue::from_str(&s)).map_err(JsValue::from)
        }
        other => Err(JsValue::from_str(&format!(
            "expected {what} to project as Int, got {other:?}"
        ))),
    }
}

fn merkle_snapshot_to_js(snap: &rt_ledger::MerkleTreeSnapshot) -> Result<JsValue, JsValue> {
    let obj = js_sys::Object::new();
    js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("root"),
        &Uint8Array::from(snap.root.as_slice()).into(),
    )?;
    js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("height"),
        &JsValue::from_f64(f64::from(snap.height)),
    )?;
    Ok(obj.into())
}

// Avoid unused-import warnings — Serialize is used transitively via
// runtime_value::to_js.
#[allow(dead_code)]
fn _phantom_serialize<S: Serialize>(_: &S) {}
