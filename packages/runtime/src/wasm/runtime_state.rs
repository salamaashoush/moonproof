//! wasm bindings for [`moonproof_runtime::ContractRuntimeState`].

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_runtime::ContractRuntimeState as RtState;
use wasm_bindgen::prelude::*;

use crate::wasm::contract_state::ContractStateHandle;

#[wasm_bindgen]
pub struct ContractRuntimeState {
    inner: RtState,
}

#[wasm_bindgen]
impl ContractRuntimeState {
    #[wasm_bindgen(constructor)]
    pub fn new(
        address_bytes: &[u8],
        initial_state: &ContractStateHandle,
    ) -> Result<ContractRuntimeState, JsValue> {
        let address = de_address(address_bytes)?;
        let state = (*initial_state.inner).clone();
        Ok(Self {
            inner: RtState::new(address, state),
        })
    }

    #[wasm_bindgen(js_name = "addressHex")]
    pub fn address_hex(&self) -> String {
        self.inner.address_hex()
    }

    #[wasm_bindgen(js_name = "addressBytes")]
    pub fn address_bytes(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(self.inner.address().0.0.as_slice())
    }

    #[wasm_bindgen(js_name = "currentState")]
    pub fn current_state(&self) -> ContractStateHandle {
        ContractStateHandle::from_rust(self.inner.current_state().clone())
    }

    #[wasm_bindgen(js_name = "lastObservedTxId")]
    pub fn last_observed_tx_id(&self) -> Option<f64> {
        self.inner.last_observed_tx_id().map(|v| v as f64)
    }

    #[wasm_bindgen(js_name = "lastObservedBlockHeight")]
    pub fn last_observed_block_height(&self) -> Option<f64> {
        self.inner.last_observed_block_height().map(|v| v as f64)
    }

    #[wasm_bindgen(js_name = "applyObserved")]
    pub fn apply_observed(
        &mut self,
        new_state: &ContractStateHandle,
        tx_id: f64,
        block_height: f64,
    ) {
        let cs = (*new_state.inner).clone();
        self.inner.apply_observed(cs, tx_id as i64, block_height as i64);
    }
}

fn de_address(bytes: &[u8]) -> Result<ContractAddress, JsValue> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| JsValue::from_str(&format!("ContractAddress deserialize: {e}")))
}
