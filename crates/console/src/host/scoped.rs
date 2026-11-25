//! `scopedTx(fn, opts?)` — bind to runtime's
//! [`with_contract_scoped_transaction`].
//!
//! Mirrors midnight-js's
//! `withContractScopedTransaction(providers, async (ctx) => { ... }, options?)`.
//! Every circuit call made while the closure runs routes through
//! [`crate::host::call`]'s scope-aware path so they merge into a
//! single submitted transaction. Without scope, each `await
//! c.<circuit>(...)` is its own tx; inside scope, the whole chain is
//! one atomic `Transaction::ContractCall(...)` per merged batch.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use ferrijs::host::Callback;
use ferrijs::rquickjs::{self, function::Opt, Ctx, Function, Object, Promise};
use moonproof_contracts::providers::ErasedProviders;
use moonproof_contracts::transaction::{
    with_contract_scoped_transaction, ScopedTransactionOptions, TransactionContextImpl,
};

use crate::session::ReplSession;

/// Concrete instantiation of `TransactionContextImpl` used by every
/// console-side scoped tx.
pub(crate) type ConsoleScopedCtx = Arc<TransactionContextImpl>;

/// The scopes open in the realm, innermost last. Realm state rather
/// than a thread-local: the closure's circuit calls are futures of
/// their own on the event loop, and only the realm is common to them.
#[derive(Default)]
struct ActiveScopes(Vec<ConsoleScopedCtx>);

/// The innermost scope open in this realm, if any. Read by
/// `__callCircuit` when script makes the call.
pub(crate) fn current_scope(ctx: &Ctx<'_>) -> Option<ConsoleScopedCtx> {
    ferrijs::host::with(ctx, |scopes: &mut ActiveScopes| scopes.0.last().cloned()).flatten()
}

/// Keeps a scope open for as long as it lives.
struct ScopeGuard<'js> {
    ctx: Ctx<'js>,
    scope: ConsoleScopedCtx,
}

impl<'js> ScopeGuard<'js> {
    fn open(ctx: &Ctx<'js>, scope: ConsoleScopedCtx) -> Self {
        let pushed = scope.clone();
        ferrijs::host::with_or_default(ctx, |scopes: &mut ActiveScopes| scopes.0.push(pushed));
        Self {
            ctx: ctx.clone(),
            scope,
        }
    }
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        // Two `scopedTx` calls awaited together close in either order,
        // so this removes its own scope rather than the innermost one.
        ferrijs::host::with(&self.ctx, |scopes: &mut ActiveScopes| {
            if let Some(at) = scopes.0.iter().rposition(|s| Arc::ptr_eq(s, &self.scope)) {
                scopes.0.remove(at);
            }
        });
    }
}

pub fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    ctx.globals()
        .set("scopedTx", Function::new(ctx.clone(), scoped_tx)?)
}

fn scoped_tx<'js>(
    ctx: Ctx<'js>,
    callback: Function<'js>,
    opts: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let scope_name = opts
        .0
        .as_ref()
        .and_then(|o| o.get::<_, String>("scopeName").ok());
    let session = super::session(&ctx)?;
    let callback = Callback::save(&ctx, callback);
    let run_ctx = ctx.clone();
    let work = ferrijs::host::scoped(&ctx, async move {
        let providers = resolve_providers(&session)?;
        let _turn = session.signing_turn().await?;
        with_contract_scoped_transaction(
            providers,
            move |scope_ctx| async move {
                let _scope = ScopeGuard::open(&run_ctx, scope_ctx);
                callback
                    .call_async(&run_ctx, ())
                    .await
                    .map(drop)
                    .map_err(
                        |e| moonproof_contracts::error::ContractRuntimeError::Provider {
                            provider: "scopedTx",
                            message: format!("user fn raised: {}", thrown_message(&run_ctx, e)),
                        },
                    )
            },
            ScopedTransactionOptions {
                scope_name,
                ..ScopedTransactionOptions::default()
            },
        )
        .await
        .map_err(|e| anyhow!("scopedTx: {e}"))
    });
    super::promise(&ctx, work, |ctx, finalized| {
        super::to_js(ctx, &super::FinalizedView::from(&finalized.finalized))
    })
}

/// What the user closure threw or rejected with, as text.
fn thrown_message(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    use ferrijs::JsResultExt as _;
    Err::<(), _>(error)
        .or_script_error(ctx)
        .err()
        .map(|e| e.message)
        .unwrap_or_default()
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
