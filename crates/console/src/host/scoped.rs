//! `scopedTx(fn, opts?)` — bind to runtime's
//! [`with_contract_scoped_transaction`].
//!
//! Mirrors midnight-js's
//! `withContractScopedTransaction(providers, async (ctx) => { ... }, options?)`.
//! Every circuit call inside the closure routes through
//! [`crate::host::call`]'s scope-aware path so they merge into a
//! single submitted transaction. Without scope, each `await
//! c.<circuit>(...)` is its own tx; inside scope, the whole chain is
//! one atomic `Transaction::ContractCall(...)` per merged batch.

use std::cell::RefCell;
use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use moonproof_runtime::providers::ErasedProviders;
use moonproof_runtime::tx_model::FinalizedCallTxData;
use moonproof_runtime::transaction::{
    with_contract_scoped_transaction, ScopedTransactionOptions, TransactionContextImpl,
};
use moonproof_runtime_ir::RuntimeValue as JsonValue;
use rquickjs::{Ctx, Function, Object, Promise, Value};

use crate::session::ReplSession;
use crate::witnesses::ctx_tls;

use super::throw;

/// Concrete instantiation of `TransactionContextImpl` used by every
/// console-side scoped tx — `serde_json::Value` for both private
/// state and circuit return type, matching what the IR-driven call
/// path uses.
pub(crate) type ConsoleScopedCtx = Arc<TransactionContextImpl<JsonValue, JsonValue>>;

thread_local! {
    /// The scope active on the current eval thread, if any. Set by
    /// [`scoped_tx_run`] for the duration of the user closure;
    /// inspected by [`crate::host::call::invoke_circuit`] so circuit
    /// calls inside the closure route through
    /// `call_with_optional_scope` with the scope ctx attached.
    static CURRENT_SCOPE: RefCell<Option<ConsoleScopedCtx>> = const { RefCell::new(None) };
}

/// Borrow the active scope (if any) for the duration of `f`. Used
/// by `__callCircuit` to thread the scope ctx into the runtime call
/// without exposing the thread-local outside this module.
pub(crate) fn with_current_scope<R>(f: impl FnOnce(Option<&ConsoleScopedCtx>) -> R) -> R {
    CURRENT_SCOPE.with(|cell| {
        let borrow = cell.borrow();
        f(borrow.as_ref())
    })
}

/// RAII guard that installs a scope ctx for as long as it lives.
struct ScopeGuard {
    prev: Option<ConsoleScopedCtx>,
}

impl ScopeGuard {
    fn install(ctx: ConsoleScopedCtx) -> Self {
        let prev = CURRENT_SCOPE.with(|cell| {
            let old = cell.borrow().clone();
            *cell.borrow_mut() = Some(ctx);
            old
        });
        Self { prev }
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        CURRENT_SCOPE.with(|cell| {
            *cell.borrow_mut() = self.prev.take();
        });
    }
}

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let scoped = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              callback: Function<'js>,
              opts: rquickjs::function::Opt<Object<'js>>|
              -> rquickjs::Result<Object<'js>> {
            let scope_name = opts
                .0
                .as_ref()
                .and_then(|o| o.get::<_, String>("scopeName").ok());
            let providers = match resolve_providers(&session) {
                Ok(p) => p,
                Err(e) => return Err(throw(&ctx, e)),
            };
            // Clone ctx + callback into the inner async closure;
            // the original `ctx` is needed afterwards to render the
            // result object.
            let ctx_inner = ctx.clone();
            let runtime = session.runtime().clone();
            let result = runtime.block_on(with_contract_scoped_transaction::<
                JsonValue,
                JsonValue,
                _,
                _,
            >(
                providers,
                move |scope_ctx| async move {
                    let _scope_guard = ScopeGuard::install(scope_ctx);
                    let _ctx_guard = ctx_tls::install(&ctx_inner);
                    invoke_user_fn_to_completion(&ctx_inner, callback)
                        .map_err(|e| moonproof_runtime::error::ContractRuntimeError::Provider {
                            provider: "scopedTx",
                            message: format!("user fn raised: {e:#}"),
                        })?;
                    Ok(())
                },
                ScopedTransactionOptions {
                    scope_name,
                    ..ScopedTransactionOptions::default()
                },
            ));
            let finalized = match result {
                Ok(f) => f,
                Err(e) => return Err(throw(&ctx, anyhow!("scopedTx: {e}"))),
            };
            finalized_to_js(ctx, &finalized)
        },
    )?;
    ctx.globals()
        .set("scopedTx", scoped)
        .context("binding scopedTx global")?;
    Ok(())
}

fn resolve_providers(session: &ReplSession) -> Result<Arc<ErasedProviders>> {
    // Pick any deployed contract's provider stack — they're all
    // built from the same wallet/network and contract scope merges
    // calls regardless of which contract surfaced the providers.
    // If no contract is deployed/joined yet, the user has nothing
    // to route through scope — surface that early.
    let any = session
        .any_deployed()
        .ok_or_else(|| anyhow!("scopedTx requires at least one prior `await deploy(...)` or `await join(...)` so a provider stack is available"))?;
    Ok(any.providers)
}

/// Drive the user JS fn to completion. The fn is called with no
/// args, and may return either a value (sync) or a Promise. In
/// either case, `Promise::finish` pumps the QuickJS job queue until
/// the value settles — host fns inside the closure that `block_on`
/// runtime work fire one at a time via that pump.
fn invoke_user_fn_to_completion<'js>(
    ctx: &Ctx<'js>,
    callback: Function<'js>,
) -> Result<()> {
    let returned: Value<'js> = callback
        .call(())
        .map_err(|e| anyhow!("user fn threw: {e}"))?;
    if let Some(promise) = returned.as_object().and_then(|o| {
        // QuickJS represents a Promise as an Object with a `then`
        // method; reuse rquickjs's typed Promise to drive it.
        Promise::from_value(o.clone().into_value()).ok()
    }) {
        let _: Value<'js> = promise
            .finish()
            .map_err(|e| anyhow!("scoped fn promise rejected: {e}"))?;
    } else if returned.is_promise() {
        let promise: Promise<'js> = Promise::from_value(returned.clone())
            .map_err(|e| anyhow!("expected Promise, got {e}"))?;
        let _: Value<'js> = promise
            .finish()
            .map_err(|e| anyhow!("scoped fn promise rejected: {e}"))?;
    }
    let _ = ctx;
    Ok(())
}

fn finalized_to_js<'js>(
    ctx: Ctx<'js>,
    data: &FinalizedCallTxData<JsonValue, JsonValue>,
) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("txHash", data.finalized.tx_hash.as_str().to_owned())?;
    obj.set("blockHash", data.finalized.block_hash.as_str().to_owned())?;
    obj.set("blockHeight", data.finalized.block_height)?;
    Ok(obj)
}
