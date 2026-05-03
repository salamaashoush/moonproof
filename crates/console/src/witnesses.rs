//! Bridge from JS callbacks to the runtime's [`Witnesses`] trait.
//!
//! Two pieces:
//!
//! - [`DynamicWitnesses`] — a `dyn`-erased newtype that lets the
//!   session store one `IrExecutable<DynamicWitnesses>` whose backing
//!   strategy (no-witnesses / JS callback / future native impl) can
//!   be swapped per-deploy without making `IrExecutable` itself
//!   dynamic.
//!
//! - [`JsWitnesses`] — holds `Persistent<Function>` callbacks per
//!   witness name. Synchronous `Witnesses::invoke` reaches back into
//!   the QuickJS context via a thread-local `JSContext` pointer
//!   ([`ctx_tls`]) the host fn sets before driving
//!   `block_on(deploy_contract)`. The contract: every code path that
//!   may call into a witness must wrap its `block_on` in a
//!   [`ctx_tls::install`] guard so the thread-local is live for the
//!   duration.
//!
//! The thread-local pointer is unsafe in isolation but safe under
//! the invariant above: the host fn holds a `Ctx<'js>` on its stack
//! frame above the `block_on`, the guard scope is strictly nested
//! inside that frame, and `Witnesses::invoke` only fires
//! synchronously from the runtime interpreter (never from a tokio
//! worker; see CLAUDE.md note in this file's audit).

use std::cell::Cell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::Arc;

use moonproof_runtime::ir::error::{IrDriverError, Result as IrResult};
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue;
use rquickjs::{qjs::JSContext, CatchResultExt as _, Ctx, Function, Object, Persistent, Value};

use crate::host::json_bridge::{js_to_runtime, runtime_to_js};

/// Newtype that holds an `Arc<dyn Witnesses>` and delegates. Lets
/// `IrExecutable<DynamicWitnesses>` cover both the no-witness path
/// and any host-supplied impl uniformly without leaking generics
/// into the session.
#[derive(Clone)]
pub struct DynamicWitnesses(pub Arc<dyn Witnesses>);

impl std::fmt::Debug for DynamicWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DynamicWitnesses").finish()
    }
}

impl Witnesses for DynamicWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> IrResult<WitnessResult> {
        self.0.invoke(witness_name, args, private_state)
    }
}

/// JS-callback-backed witness implementation. Each registered
/// callback is a `Persistent<Function>` taking `(privateState, args)`
/// and returning `{observed, next}`. Calls back into JS via the
/// thread-local `Ctx` set by the surrounding host fn.
///
/// `Persistent` doesn't implement `Send + Sync` even with rquickjs's
/// `parallel` feature, but the runtime requires the witnesses bundle
/// to be both. The wrapper makes that promise explicit: every read
/// of the inner `Persistent` happens on the REPL's single eval
/// thread, the same thread that built it. The `Witnesses` trait's
/// `Send + Sync` bound is for trait-object compatibility, not for
/// genuine cross-thread invocation in this binding.
struct SendPersistent(Persistent<Function<'static>>);

// SAFETY: see [`SendPersistent`]. The REPL's eval thread is the only
// caller of `JsWitnesses::invoke`, and the same thread constructs
// every `Persistent` stored here.
unsafe impl Send for SendPersistent {}
unsafe impl Sync for SendPersistent {}

pub struct JsWitnesses {
    callbacks: HashMap<String, SendPersistent>,
}

impl std::fmt::Debug for JsWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsWitnesses")
            .field("witnesses", &self.callbacks.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl JsWitnesses {
    /// Build a witnesses bundle from a `{name: Function}` map.
    pub fn new(callbacks: HashMap<String, Persistent<Function<'static>>>) -> Self {
        Self {
            callbacks: callbacks
                .into_iter()
                .map(|(k, v)| (k, SendPersistent(v)))
                .collect(),
        }
    }
}

impl Witnesses for JsWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        let cb = self.callbacks.get(witness_name).ok_or_else(|| {
            IrDriverError::Witness(format!(
                "no JS callback registered for witness `{witness_name}`; \
                 supply one via `{{witnesses: {{ {witness_name}: (ps, args) => ... }}}}`"
            ))
        })?;
        let raw = ctx_tls::current().ok_or_else(|| {
            IrDriverError::Witness(format!(
                "JsWitnesses invoked outside QuickJS context (witness `{witness_name}`); \
                 host fn forgot to install ctx_tls guard"
            ))
        })?;
        // SAFETY: `raw` was set by [`ctx_tls::install`] from a live
        // `Ctx<'_>` on the calling thread's stack and is cleared by
        // the guard's `Drop`. The runtime interpreter is the only
        // synchronous caller of `invoke`, and it runs on the same
        // thread that drives `block_on`, so the pointer is valid for
        // the duration of this call.
        let ctx: Ctx<'_> = unsafe { Ctx::from_raw(raw) };
        let func = cb
            .0
            .clone()
            .restore(&ctx)
            .map_err(|e| IrDriverError::Witness(format!("restore Persistent fn: {e}")))?;
        let ps_js = runtime_to_js(&ctx, private_state)
            .map_err(|e| IrDriverError::Witness(format!("encode private_state: {e}")))?;
        let args_js = runtime_to_js(&ctx, args)
            .map_err(|e| IrDriverError::Witness(format!("encode args: {e}")))?;
        let result_value: Value = func.call((ps_js, args_js)).catch(&ctx).map_err(|e| {
            let body = match &e {
                rquickjs::CaughtError::Exception(exc) => exc
                    .message()
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| exc.to_string()),
                other => format!("{other}"),
            };
            IrDriverError::Witness(format!("witness `{witness_name}` threw: {body}"))
        })?;
        let result_obj = result_value
            .clone()
            .into_object()
            .ok_or_else(|| {
                IrDriverError::Witness(format!(
                    "witness `{witness_name}` returned non-object; \
                     expected `{{observed, next}}`"
                ))
            })?;
        let observed_js: Value = result_obj
            .get("observed")
            .map_err(|e| IrDriverError::Witness(format!("get observed: {e}")))?;
        let next_js: Value = result_obj
            .get("next")
            .map_err(|e| IrDriverError::Witness(format!("get next: {e}")))?;
        let observed = js_to_runtime(&ctx, observed_js)
            .map_err(|e| IrDriverError::Witness(format!("decode observed: {e}")))?;
        let next_private_state = js_to_runtime(&ctx, next_js)
            .map_err(|e| IrDriverError::Witness(format!("decode next: {e}")))?;
        Ok(WitnessResult {
            observed,
            next_private_state,
        })
    }
}

/// Convenience: collect a `{name: Function}` JS object into the
/// `Persistent`-keyed map [`JsWitnesses::new`] expects. Returns
/// `Ok(None)` when `obj` is undefined / missing so callers can
/// passthrough to `NoWitnesses` cleanly.
pub fn collect_js_witnesses<'js>(
    ctx: &Ctx<'js>,
    obj: Option<Object<'js>>,
) -> rquickjs::Result<Option<HashMap<String, Persistent<Function<'static>>>>> {
    let Some(obj) = obj else {
        return Ok(None);
    };
    let mut out = HashMap::new();
    for entry in obj.props::<String, Function>() {
        let (name, func) = entry?;
        let persistent = Persistent::save(ctx, func);
        out.insert(name, persistent);
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some(out))
}

/// Thread-local QuickJS context pointer used by [`JsWitnesses`] to
/// reach JS from the synchronous `Witnesses::invoke` callback. Set
/// by [`install`] before `block_on`, cleared by the returned guard's
/// `Drop`.
pub mod ctx_tls {
    use super::*;

    thread_local! {
        static CURRENT: Cell<Option<NonNull<JSContext>>> = const { Cell::new(None) };
    }

    /// Set the thread-local to `ctx`'s raw pointer for the lifetime
    /// of the returned guard. The guard restores the previous value
    /// on `Drop`, so nested installs nest correctly even though
    /// `JsWitnesses` only ever observes the innermost.
    #[must_use]
    pub fn install(ctx: &Ctx<'_>) -> CtxGuard {
        let raw = ctx.as_raw();
        let prev = CURRENT.with(|c| {
            let old = c.get();
            c.set(Some(raw));
            old
        });
        CtxGuard { prev }
    }

    pub fn current() -> Option<NonNull<JSContext>> {
        CURRENT.with(|c| c.get())
    }

    /// Restore the prior thread-local value when dropped. Holding
    /// the guard means the pointer is "live" for callers; consumers
    /// must not let the guard outlive the `Ctx` it was built from.
    pub struct CtxGuard {
        prev: Option<NonNull<JSContext>>,
    }

    impl Drop for CtxGuard {
        fn drop(&mut self) {
            CURRENT.with(|c| c.set(self.prev));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use moonproof_runtime::witnesses::Witnesses;

    use crate::engine::Engine;
    use crate::ConsoleArgs;

    /// Test-local helper: build a RuntimeValue via JSON literal syntax.
    macro_rules! rv {
        ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
    }

    fn build_witnesses(engine: &Engine, source: &str) -> JsWitnesses {
        engine.with_ctx(|ctx| {
            let obj: rquickjs::Object = ctx.eval(source).unwrap();
            let collected = collect_js_witnesses(ctx, Some(obj)).unwrap().unwrap();
            JsWitnesses::new(collected)
        })
    }

    #[test]
    fn js_witness_round_trips_observed_and_next() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let witnesses = build_witnesses(
            &engine,
            "({ localCount: (ps, args) => ({observed: (ps ?? 0) + 1, next: (ps ?? 0) + 1}) })",
        );
        engine.with_ctx(|ctx| {
            let _guard = ctx_tls::install(ctx);
            let result = witnesses
                .invoke("localCount", &rv!([]), &rv!(7))
                .unwrap();
            assert_eq!(result.observed, rv!(8));
            assert_eq!(result.next_private_state, rv!(8));
        });
    }

    #[test]
    fn js_witness_handles_bigint_round_trip() {
        // The js↔runtime bridge walks JS values directly (no JSON
        // intermediate), so a JS BigInt survives as a typed
        // [`RuntimeValue::Int`] rather than the old string fallback
        // that JSON.stringify forced.
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let witnesses = build_witnesses(
            &engine,
            "({ big: (_ps, _a) => ({observed: 1234567890123456789n, next: null}) })",
        );
        engine.with_ctx(|ctx| {
            let _guard = ctx_tls::install(ctx);
            let result = witnesses
                .invoke("big", &rv!([]), &rv!(null))
                .unwrap();
            assert_eq!(
                result.observed,
                moonproof_runtime_ir::RuntimeValue::Int(1_234_567_890_123_456_789i128)
            );
        });
    }

    #[test]
    fn missing_witness_callback_surfaces_clear_error() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let witnesses = build_witnesses(&engine, "({ existing: () => ({observed: 1, next: null}) })");
        engine.with_ctx(|ctx| {
            let _guard = ctx_tls::install(ctx);
            let err = witnesses
                .invoke("missing", &rv!([]), &rv!(null))
                .unwrap_err();
            let msg = format!("{err}");
            assert!(msg.contains("missing"), "got: {msg}");
        });
    }

    #[test]
    fn witness_throw_is_surfaced() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let witnesses = build_witnesses(
            &engine,
            "({ boom: () => { throw new Error('kaboom') } })",
        );
        engine.with_ctx(|ctx| {
            let _guard = ctx_tls::install(ctx);
            let err = witnesses
                .invoke("boom", &rv!([]), &rv!(null))
                .unwrap_err();
            let msg = format!("{err}");
            assert!(msg.contains("kaboom"), "got: {msg}");
        });
    }

    #[test]
    fn ctx_tls_unset_when_no_guard_installed() {
        // Run on a fresh thread so any prior test's TLS state is
        // guaranteed not to leak into this assertion.
        std::thread::spawn(|| {
            assert!(ctx_tls::current().is_none());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn ctx_tls_guard_clears_on_drop() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.with_ctx(|ctx| {
            assert!(ctx_tls::current().is_none());
            {
                let _guard = ctx_tls::install(ctx);
                assert!(ctx_tls::current().is_some());
            }
            assert!(ctx_tls::current().is_none());
        });
    }
}
