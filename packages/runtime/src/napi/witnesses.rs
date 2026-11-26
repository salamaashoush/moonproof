//! `Witnesses` napi class — bridges a JS dispatcher callback to the
//! Rust [`moonproof_runtime::witnesses::Witnesses`] trait.
//!
//! JS side hands in a single `invoke` callback that receives
//! `{ witnessName, args, privateState }` and returns
//! `Promise<{ observed, nextPrivateState }>`. The adapter blocks on
//! the returned Promise from inside the synchronous `Witnesses::invoke`
//! trait method via `tokio::task::block_in_place +
//! Handle::current().block_on(...)` — works because napi-rs's
//! `tokio_rt` feature hosts a multi-thread tokio runtime.
//!
//! `RuntimeValue` crosses NAPI as native JS types via [`RuntimeValue`]:
//! `Bytes` ↔ `Uint8Array`, `Int` ↔ `bigint`, `Object` ↔ plain object.

use std::sync::Arc;

use moonproof_runtime::IrDriverError;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunction;
use napi_derive::napi;

use crate::napi::runtime_value::RuntimeValue;

#[napi(object)]
pub struct WitnessInvocation {
    pub observed: RuntimeValue,
    pub next_private_state: RuntimeValue,
}

#[napi(object)]
pub struct WitnessInvokeArgs {
    pub witness_name: String,
    pub args: RuntimeValue,
    pub private_state: RuntimeValue,
}

type TsfnInvoke = ThreadsafeFunction<
    WitnessInvokeArgs,
    WitnessInvocation,
    WitnessInvokeArgs,
    Status,
    false,
    true,
    0,
>;

/// JS-supplied witness dispatcher. Construct with a synchronous
/// callback that routes by `witnessName` and returns the witness's
/// `{ observed, nextPrivateState }` directly (NOT a Promise — wasm
/// can't sync-await Promises and we keep the JS contract uniform
/// across both backends). Pass to
/// [`crate::napi::executable::IrExecutable::from_cbor_slice`].
#[napi]
pub struct Witnesses {
    invoke_cb: Arc<TsfnInvoke>,
}

#[napi]
impl Witnesses {
    #[napi(constructor)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        invoke: Function<'_, WitnessInvokeArgs, WitnessInvocation>,
    ) -> Result<Self> {
        let tsfn = invoke
            .build_threadsafe_function()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build()?;
        Ok(Self {
            invoke_cb: Arc::new(tsfn),
        })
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
    invoke: Arc<TsfnInvoke>,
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
        args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> std::result::Result<WitnessResult, IrDriverError> {
        let cb = Arc::clone(&self.invoke);
        let payload = WitnessInvokeArgs {
            witness_name: witness_name.to_string(),
            args: RuntimeValue(args.clone()),
            private_state: RuntimeValue(private_state.clone()),
        };
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async move {
                cb.call_async(payload)
                    .await
                    .map_err(|e| IrDriverError::Witness(format!("invoke ts call: {e}")))
            })
        })?;
        Ok(WitnessResult {
            observed: result.observed.0,
            next_private_state: result.next_private_state.0,
        })
    }
}
