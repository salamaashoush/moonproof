//! wasm bindings for [`moonproof_runtime::ledger`]: `StateValueHandle`
//! class + `field_at` + `project_atoms_as_json` free fns.

use std::sync::Arc;

use js_sys::Uint8Array;
use moonproof_ledger::onchain_runtime::state::StateValue;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime_ir::ir::TypeDescriptor;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::wasm::contract_state::ContractStateHandle;
use crate::wasm::runtime_value;

#[derive(Serialize, Deserialize)]
pub struct AtomBufferData {
    pub atoms: Vec<serde_bytes::ByteBuf>,
}

impl AtomBufferData {
    fn from_rust(buf: rt_ledger::AtomBuffer) -> Self {
        Self {
            atoms: buf
                .atoms
                .into_iter()
                .map(|a| serde_bytes::ByteBuf::from(a.0))
                .collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct MapEntryAtomsData {
    pub key: AtomBufferData,
    pub value: AtomBufferData,
}

#[wasm_bindgen]
pub struct StateValueHandle {
    pub(crate) inner: Arc<StateValue<InMemoryDB>>,
}

#[wasm_bindgen]
impl StateValueHandle {
    #[wasm_bindgen]
    pub fn kind(&self) -> String {
        match self.inner.as_ref() {
            StateValue::Null => "Null",
            StateValue::Cell(_) => "Cell",
            StateValue::Map(_) => "Map",
            StateValue::Array(_) => "Array",
            StateValue::BoundedMerkleTree(_) => "BoundedMerkleTree",
            _ => "Other",
        }
        .to_owned()
    }

    #[wasm_bindgen(js_name = "asCounterAtoms")]
    pub fn as_counter_atoms(&self) -> Result<JsValue, JsValue> {
        let buf = rt_ledger::counter_atoms(self.inner.as_ref()).map_err(rt_err)?;
        atoms_to_js(buf)
    }

    #[wasm_bindgen(js_name = "asCellAtoms")]
    pub fn as_cell_atoms(&self) -> Result<JsValue, JsValue> {
        let buf = rt_ledger::cell_atoms(self.inner.as_ref()).map_err(rt_err)?;
        atoms_to_js(buf)
    }

    #[wasm_bindgen(js_name = "asMapEntries")]
    pub fn as_map_entries(&self) -> Result<JsValue, JsValue> {
        let entries = rt_ledger::map_entries(self.inner.as_ref()).map_err(rt_err)?;
        let out: Vec<MapEntryAtomsData> = entries
            .into_iter()
            .map(|(k, v)| MapEntryAtomsData {
                key: AtomBufferData::from_rust(k),
                value: AtomBufferData::from_rust(v),
            })
            .collect();
        let s = serde_wasm_bindgen::Serializer::new()
            .serialize_maps_as_objects(true)
            .serialize_large_number_types_as_bigints(true);
        out.serialize(&s).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    #[wasm_bindgen(js_name = "asSetEntries")]
    pub fn as_set_entries(&self) -> Result<JsValue, JsValue> {
        let entries = rt_ledger::set_entries(self.inner.as_ref()).map_err(rt_err)?;
        let out: Vec<AtomBufferData> = entries.into_iter().map(AtomBufferData::from_rust).collect();
        serde_value(&out)
    }

    #[wasm_bindgen(js_name = "asListEntries")]
    pub fn as_list_entries(&self) -> Result<JsValue, JsValue> {
        let entries = rt_ledger::list_entries(self.inner.as_ref()).map_err(rt_err)?;
        let out: Vec<AtomBufferData> = entries.into_iter().map(AtomBufferData::from_rust).collect();
        serde_value(&out)
    }

    #[wasm_bindgen(js_name = "asMerkleTreeSnapshot")]
    pub fn as_merkle_tree_snapshot(&self) -> Result<JsValue, JsValue> {
        let snap = rt_ledger::merkle_tree_snapshot(self.inner.as_ref()).map_err(rt_err)?;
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

    #[wasm_bindgen(js_name = "asHistoricMerkleTreeSnapshot")]
    pub fn as_historic_merkle_tree_snapshot(&self) -> Result<JsValue, JsValue> {
        let snap = rt_ledger::historic_merkle_tree_snapshot(self.inner.as_ref()).map_err(rt_err)?;
        let live = mk_snap(&snap.live)?;
        let history = js_sys::Array::new();
        for h in &snap.history {
            history.push(&mk_snap(h)?);
        }
        let obj = js_sys::Object::new();
        js_sys::Reflect::set(&obj, &JsValue::from_str("live"), &live)?;
        js_sys::Reflect::set(&obj, &JsValue::from_str("history"), &history.into())?;
        Ok(obj.into())
    }
}

#[wasm_bindgen(js_name = "fieldAt")]
pub fn field_at(
    state: &ContractStateHandle,
    index: u32,
) -> Result<StateValueHandle, JsValue> {
    let sv = rt_ledger::field_at(state.as_inner(), index as usize).map_err(rt_err)?;
    Ok(StateValueHandle {
        inner: Arc::new(sv),
    })
}

#[wasm_bindgen(js_name = "projectAtomsAsJson")]
pub fn project_atoms_as_json(
    descriptor_json: &str,
    buf: JsValue,
) -> Result<JsValue, JsValue> {
    let d: TypeDescriptor = serde_json::from_str(descriptor_json)
        .map_err(|e| JsValue::from_str(&format!("parse descriptor JSON: {e}")))?;
    let data: AtomBufferData = serde_wasm_bindgen::from_value(buf)?;
    let v = rt_ledger::project_atoms_as_json(
        &rt_ledger::AtomBuffer {
            atoms: data
                .atoms
                .into_iter()
                .map(|b| moonproof_ledger::base_crypto::fab::ValueAtom(b.into_vec()))
                .collect(),
        },
        &d,
    )
    .map_err(rt_err)?;
    let rv = moonproof_runtime_ir::RuntimeValue::from(v);
    runtime_value::to_js(&rv)
}

// =====================================================================
// Helpers
// =====================================================================

fn atoms_to_js(buf: rt_ledger::AtomBuffer) -> Result<JsValue, JsValue> {
    serde_value(&AtomBufferData::from_rust(buf))
}

fn serde_value<T: Serialize>(v: &T) -> Result<JsValue, JsValue> {
    let s = serde_wasm_bindgen::Serializer::new()
        .serialize_maps_as_objects(true)
        .serialize_large_number_types_as_bigints(true);
    v.serialize(&s).map_err(|e| JsValue::from_str(&e.to_string()))
}

fn rt_err(e: moonproof_runtime::ContractRuntimeError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn mk_snap(s: &rt_ledger::MerkleTreeSnapshot) -> Result<JsValue, JsValue> {
    let obj = js_sys::Object::new();
    js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("root"),
        &Uint8Array::from(s.root.as_slice()).into(),
    )?;
    js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("height"),
        &JsValue::from_f64(f64::from(s.height)),
    )?;
    Ok(obj.into())
}
