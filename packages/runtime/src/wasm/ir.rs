//! wasm bindings for `RuntimeIrHandle` — parsed runtime-ir.cbor with
//! introspection. Mirrors `crate::napi::ir`.

use std::sync::Arc;

use moonproof_runtime_ir::RuntimeIr;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct RuntimeIrHandle {
    inner: Arc<RuntimeIr>,
}

#[wasm_bindgen]
impl RuntimeIrHandle {
    #[wasm_bindgen(js_name = "fromCbor")]
    pub fn from_cbor(bytes: &[u8]) -> Result<RuntimeIrHandle, JsValue> {
        let ir = moonproof_runtime_ir::from_cbor_slice(bytes)
            .map_err(|e| JsValue::from_str(&format!("RuntimeIrHandle.fromCbor: {e}")))?;
        Ok(Self {
            inner: Arc::new(ir),
        })
    }

    #[wasm_bindgen(js_name = "compilerVersion")]
    pub fn compiler_version(&self) -> String {
        self.inner.compiler_version.clone()
    }

    #[wasm_bindgen(js_name = "schemaVersion")]
    pub fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }

    #[wasm_bindgen(js_name = "languageVersion")]
    pub fn language_version(&self) -> String {
        self.inner.language_version.clone()
    }

    #[wasm_bindgen(js_name = "runtimeVersion")]
    pub fn runtime_version(&self) -> String {
        self.inner.runtime_version.clone()
    }

    #[wasm_bindgen(js_name = "circuitNames")]
    pub fn circuit_names(&self) -> Vec<JsValue> {
        self.inner
            .circuits
            .iter()
            .map(|c| JsValue::from_str(&c.name))
            .collect()
    }

    #[wasm_bindgen(js_name = "witnessNames")]
    pub fn witness_names(&self) -> Vec<JsValue> {
        self.inner
            .witnesses
            .iter()
            .map(|w| JsValue::from_str(&w.name))
            .collect()
    }

    #[wasm_bindgen(js_name = "ledgerFieldNames")]
    pub fn ledger_field_names(&self) -> Vec<JsValue> {
        self.inner
            .ledger
            .iter()
            .map(|f| JsValue::from_str(&f.name))
            .collect()
    }

    #[wasm_bindgen(js_name = "nativeNames")]
    pub fn native_names(&self) -> Vec<JsValue> {
        self.inner
            .natives
            .iter()
            .map(|n| JsValue::from_str(&n.name))
            .collect()
    }

    /// Names of the exported provable circuits — the subset that
    /// produces proofs.
    pub fn provable_circuit_ids(&self) -> Vec<JsValue> {
        self.inner
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| JsValue::from_str(&c.name))
            .collect()
    }

    /// The full parsed IR re-encoded as JSON — diagnostic /
    /// inspection aid.
    pub fn to_json(&self) -> Result<String, JsValue> {
        serde_json::to_string(&*self.inner)
            .map_err(|e| JsValue::from_str(&format!("RuntimeIrHandle.to_json: {e}")))
    }
}
