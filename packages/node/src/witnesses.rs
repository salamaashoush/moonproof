//! JS-supplied witness dispatcher.
//!
//! The lifecycle entry points
//! ([`crate::contract::deploy_contract`],
//! [`crate::contract::find_deployed_contract`]) accept a structurally-
//! typed contract carrier `{ runtimeIrCborBytes, witnessesCallback }`.
//! The `witnessesCallback` is the synchronous JS function that
//! codegen-emitted [`Contract`] builds in its constructor — this
//! module wraps that callback as an `Arc<dyn Witnesses>` adapter the
//! host's [`IrExecutable`] can drive.
//!
//! Mirrors the runtime crate's witness adapter (see
//! `packages/runtime/src/napi/witnesses.rs`); we keep our own copy so
//! the host cdylib doesn't depend on the runtime cdylib at link time.

use std::sync::Arc;

use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use moonproof_runtime::{IrDriverError, IrResult};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunction;
use napi_derive::napi;

use crate::runtime_value::RuntimeValue;

/// Witness invocation result returned by the JS callback. Mirrors
/// `@moonproof/runtime`'s record shape so the same callback passed to
/// `IrExecutable.fromCborSlice` works here too.
#[napi(object)]
pub struct WitnessInvocation {
    pub observed: RuntimeValue,
    pub next_private_state: RuntimeValue,
}

/// Arguments handed to the JS witness callback.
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

/// Build a `Witnesses` trait adapter from a JS function. The callback
/// must be **synchronous** — return `WitnessInvocation` directly, not
/// a Promise. The host crate invokes witnesses inside the IR driver
/// (synchronous trait method); blocking on a JS Promise would deadlock
/// the napi worker thread.
pub(crate) fn build_witness_adapter(
    invoke: &Function<'_, WitnessInvokeArgs, WitnessInvocation>,
) -> Result<Arc<WitnessAdapter>> {
    let tsfn = invoke
        .build_threadsafe_function()
        .callee_handled::<false>()
        .weak::<true>()
        .max_queue_size::<0>()
        .build()?;
    Ok(Arc::new(WitnessAdapter {
        invoke: Arc::new(tsfn),
    }))
}

pub(crate) struct WitnessAdapter {
    invoke: Arc<TsfnInvoke>,
}

impl std::fmt::Debug for WitnessAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessAdapter").finish_non_exhaustive()
    }
}

impl RtWitnesses for WitnessAdapter {
    fn invoke(
        &self,
        witness_name: &str,
        args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> IrResult<WitnessResult> {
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
