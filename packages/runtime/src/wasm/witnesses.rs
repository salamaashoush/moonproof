//! `Witnesses` wasm-bindgen class — bridges a JS dispatcher callback
//! to the Rust [`moonproof_runtime::witnesses::Witnesses`] trait.
//!
//! JS supplies a synchronous callback that receives
//! `{ witnessName, args, privateState }` and returns
//! `{ observed, nextPrivateState }` directly (no Promise — wasm can't
//! sync-await Promises and we keep the JS contract uniform with napi).
//!
//! `js_sys::Function` is `!Send`, so the adapter wraps it with an
//! `unsafe impl Send + Sync` — sound on wasm32 where there is one
//! thread.

use std::sync::Arc;

use js_sys::{Function, Object, Reflect};
use moonproof_runtime::IrDriverError;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use moonproof_runtime_ir::RuntimeValue;
use wasm_bindgen::prelude::*;

use crate::wasm::runtime_value;

/// Single-threaded wrapper that lets a `js_sys::Function` cross the
/// `Send + Sync` bound the runtime's `Witnesses` trait requires. Sound
/// because wasm32 runs single-threaded.
pub(crate) struct SendableFunction(pub(crate) Function);

unsafe impl Send for SendableFunction {}
unsafe impl Sync for SendableFunction {}

#[wasm_bindgen]
pub struct Witnesses {
    invoke_cb: Arc<SendableFunction>,
}

#[wasm_bindgen]
impl Witnesses {
    /// Build from a JS callback `({ witnessName, args, privateState })
    /// => { observed, nextPrivateState }`.
    #[wasm_bindgen(constructor)]
    pub fn new(invoke: Function) -> Self {
        Self {
            invoke_cb: Arc::new(SendableFunction(invoke)),
        }
    }
}

impl Witnesses {
    pub(crate) fn as_runtime_adapter(&self) -> Arc<WitnessesAdapter> {
        Arc::new(WitnessesAdapter {
            invoke: Arc::clone(&self.invoke_cb),
        })
    }
}

pub(crate) struct WitnessesAdapter {
    invoke: Arc<SendableFunction>,
}

impl std::fmt::Debug for WitnessesAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessesAdapter").finish_non_exhaustive()
    }
}

impl RtWitnesses for WitnessesAdapter {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> std::result::Result<WitnessResult, IrDriverError> {
        let payload = build_invoke_payload(witness_name, args, private_state)
            .map_err(|e| IrDriverError::Witness(format!("build payload: {e:?}")))?;

        let ret = self
            .invoke
            .0
            .call1(&JsValue::null(), &payload)
            .map_err(|e| IrDriverError::Witness(format!("invoke ts call: {e:?}")))?;

        let observed_js = Reflect::get(&ret, &JsValue::from_str("observed"))
            .map_err(|e| IrDriverError::Witness(format!("get observed: {e:?}")))?;
        let next_js = Reflect::get(&ret, &JsValue::from_str("nextPrivateState"))
            .map_err(|e| IrDriverError::Witness(format!("get nextPrivateState: {e:?}")))?;

        let observed = runtime_value::from_js(observed_js)
            .map_err(|e| IrDriverError::Witness(format!("decode observed: {e:?}")))?;
        let next_private_state = runtime_value::from_js(next_js)
            .map_err(|e| IrDriverError::Witness(format!("decode nextPrivateState: {e:?}")))?;

        Ok(WitnessResult {
            observed,
            next_private_state,
        })
    }
}

fn build_invoke_payload(
    witness_name: &str,
    args: &RuntimeValue,
    private_state: &RuntimeValue,
) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    Reflect::set(
        &obj,
        &JsValue::from_str("witnessName"),
        &JsValue::from_str(witness_name),
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("args"),
        &runtime_value::to_js(args)?,
    )?;
    Reflect::set(
        &obj,
        &JsValue::from_str("privateState"),
        &runtime_value::to_js(private_state)?,
    )?;
    Ok(obj.into())
}
