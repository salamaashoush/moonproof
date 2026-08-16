//! `ContractStateHandle` — opaque wasm-bindgen class wrapping
//! [`moonproof_ledger::onchain_runtime::state::ContractState`] with sync
//! ledger readers. Mirrors `crate::napi::contract_state` exactly:
//! same method names, same semantics.
//!
//! Schemas are bound to the handle by `fromBytesWithSchemas`. The
//! schemas come from the executable's parsed-once
//! `Vec<LedgerFieldSchema>` as a [`LedgerSchemas`] handle.
//! `read_cell_field` / `read_map_field` / `read_set_field` /
//! `read_list_field` dispatch by looking up the matching variant — no
//! descriptor JSON crosses the wasm boundary.

use std::sync::Arc;

use js_sys::{BigInt as JsBigInt, Uint8Array};
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ir_executable::LedgerFieldSchema;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::wasm::runtime_value;

// =====================================================================
// LedgerSchemas — opaque Arc<Vec<Storage>>
// =====================================================================

#[wasm_bindgen]
pub struct LedgerSchemas {
    pub(crate) inner: Arc<Vec<LedgerFieldSchema>>,
}

impl LedgerSchemas {
    pub(crate) fn from_arc(inner: Arc<Vec<LedgerFieldSchema>>) -> Self {
        Self { inner }
    }
}

// =====================================================================
// ContractStateHandle
// =====================================================================

#[wasm_bindgen]
pub struct ContractStateHandle {
    pub(crate) inner: Arc<ContractState<InMemoryDB>>,
    schemas: Option<Arc<Vec<LedgerFieldSchema>>>,
}

impl ContractStateHandle {
    pub(crate) fn from_rust(state: ContractState<InMemoryDB>) -> Self {
        Self {
            inner: Arc::new(state),
            schemas: None,
        }
    }

    pub(crate) fn as_inner(&self) -> &ContractState<InMemoryDB> {
        &self.inner
    }
}

#[wasm_bindgen]
impl ContractStateHandle {
    /// Hex-encoded tagged-serialized `ContractState`. Schema-less.
    #[wasm_bindgen(js_name = "fromHex")]
    pub fn from_hex(hex_str: &str) -> Result<ContractStateHandle, JsValue> {
        let bytes = hex::decode(hex_str)
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.fromHex: {e}")))?;
        Self::from_bytes_slice(&bytes, None)
    }

    /// Tagged-serialized `ContractState` bytes (the indexer's
    /// `contractAction.state` after hex-decode). Schema-less.
    #[wasm_bindgen(js_name = "fromBytes")]
    pub fn from_bytes(bytes: &[u8]) -> Result<ContractStateHandle, JsValue> {
        Self::from_bytes_slice(bytes, None)
    }

    /// Construct from tagged-serialized bytes plus the executable's
    /// parsed-once ledger schemas. Required for typed
    /// `readCellField` / `readMapField` / etc. dispatch.
    #[wasm_bindgen(js_name = "fromBytesWithSchemas")]
    pub fn from_bytes_with_schemas(
        bytes: &[u8],
        schemas: &LedgerSchemas,
    ) -> Result<ContractStateHandle, JsValue> {
        Self::from_bytes_slice(bytes, Some(schemas.inner.clone()))
    }

    /// Hex-encoded variant of `fromBytesWithSchemas`.
    #[wasm_bindgen(js_name = "fromHexWithSchemas")]
    pub fn from_hex_with_schemas(
        hex_str: &str,
        schemas: &LedgerSchemas,
    ) -> Result<ContractStateHandle, JsValue> {
        let bytes = hex::decode(hex_str).map_err(|e| {
            JsValue::from_str(&format!("ContractStateHandle.fromHexWithSchemas: {e}"))
        })?;
        Self::from_bytes_slice(&bytes, Some(schemas.inner.clone()))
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
    pub fn read_cell_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let descriptor = self.cell_descriptor(index, "read_cell_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(descriptor, &buf).map_err(walker_err)?;
        runtime_value::to_js(&v)
    }

    #[wasm_bindgen(js_name = "readMapField")]
    pub fn read_map_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let (key_d, value_d) = self.map_descriptors(index, "read_map_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::map_entries(&cell).map_err(rt_err)?;
        let arr = js_sys::Array::new();
        for (k_buf, v_buf) in &entries {
            let k = rt_walker::walk_cell(key_d, k_buf).map_err(walker_err)?;
            let v = if v_buf.atoms.is_empty() {
                RuntimeValue::Null
            } else {
                rt_walker::walk_cell(value_d, v_buf).map_err(walker_err)?
            };
            let obj = js_sys::Object::new();
            js_sys::Reflect::set(&obj, &JsValue::from_str("key"), &runtime_value::to_js(&k)?)?;
            js_sys::Reflect::set(&obj, &JsValue::from_str("value"), &runtime_value::to_js(&v)?)?;
            arr.push(&obj);
        }
        Ok(arr.into())
    }

    #[wasm_bindgen(js_name = "readSetField")]
    pub fn read_set_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let descriptor = self.collection_descriptor(index, "read_set_field", SchemaKind::Set)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::set_entries(&cell).map_err(rt_err)?;
        let arr = js_sys::Array::new();
        for buf in &entries {
            let v = rt_walker::walk_cell(descriptor, buf).map_err(walker_err)?;
            arr.push(&runtime_value::to_js(&v)?);
        }
        Ok(arr.into())
    }

    #[wasm_bindgen(js_name = "readListField")]
    pub fn read_list_field(&self, index: u32) -> Result<JsValue, JsValue> {
        let descriptor = self.collection_descriptor(index, "read_list_field", SchemaKind::List)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::list_entries(&cell).map_err(rt_err)?;
        let arr = js_sys::Array::new();
        for buf in &entries {
            let v = if buf.atoms.is_empty() {
                RuntimeValue::Null
            } else {
                rt_walker::walk_cell(descriptor, buf).map_err(walker_err)?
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
        let descriptor: TypeDescriptor = serde_json::from_str(descriptor_json)
            .map_err(|e| JsValue::from_str(&format!("parse descriptor JSON: {e}")))?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(&descriptor, &buf).map_err(walker_err)?;
        runtime_value::to_js(&v)
    }
}

// =====================================================================
// Schema lookup helpers
// =====================================================================

enum SchemaKind {
    Set,
    List,
}

impl ContractStateHandle {
    fn from_bytes_slice(
        bytes: &[u8],
        schemas: Option<Arc<Vec<LedgerFieldSchema>>>,
    ) -> Result<Self, JsValue> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut std::io::Cursor::new(bytes))
            .map_err(|e| JsValue::from_str(&format!("ContractStateHandle.fromBytes: {e}")))?;
        Ok(Self {
            inner: Arc::new(state),
            schemas,
        })
    }

    fn schema_at(&self, index: u32, what: &'static str) -> Result<&LedgerFieldSchema, JsValue> {
        let schemas = self.schemas.as_deref().ok_or_else(|| {
            JsValue::from_str(&format!(
                "{what}: ContractStateHandle has no schemas bound — \
                 construct via ContractStateHandle.fromBytesWithSchemas"
            ))
        })?;
        schemas.get(index as usize).ok_or_else(|| {
            JsValue::from_str(&format!(
                "{what}: ledger field index {index} out of range \
                 (handle has {} schemas)",
                schemas.len()
            ))
        })
    }

    fn cell_descriptor(
        &self,
        index: u32,
        what: &'static str,
    ) -> Result<&TypeDescriptor, JsValue> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Cell { of } => Ok(of),
            other => Err(JsValue::from_str(&format!(
                "{what}: expected `Cell` storage at index {index}, got `{}`",
                other.kind()
            ))),
        }
    }

    fn map_descriptors(
        &self,
        index: u32,
        what: &'static str,
    ) -> Result<(&TypeDescriptor, &TypeDescriptor), JsValue> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Map { key, value } => Ok((key, value)),
            other => Err(JsValue::from_str(&format!(
                "{what}: expected `Map` storage at index {index}, got `{}`",
                other.kind()
            ))),
        }
    }

    fn collection_descriptor(
        &self,
        index: u32,
        what: &'static str,
        kind: SchemaKind,
    ) -> Result<&TypeDescriptor, JsValue> {
        let s = self.schema_at(index, what)?;
        match (s, &kind) {
            (LedgerFieldSchema::Set { of }, SchemaKind::Set)
            | (LedgerFieldSchema::List { of }, SchemaKind::List) => Ok(of),
            (other, _) => {
                let expected = match kind {
                    SchemaKind::Set => "Set",
                    SchemaKind::List => "List",
                };
                Err(JsValue::from_str(&format!(
                    "{what}: expected `{expected}` storage at index {index}, got `{}`",
                    other.kind()
                )))
            }
        }
    }
}

// =====================================================================
// Helpers
// =====================================================================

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
