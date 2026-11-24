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
//! - [`JsWitnesses`] — holds a saved script function per witness
//!   name. Synchronous `Witnesses::invoke` reaches back into the
//!   QuickJS context via a thread-local `JSContext` pointer
//!   ([`ctx_tls`]). A host fn whose future may call into a witness
//!   (deploy, call, scoped tx) wraps it in [`ctx_tls::scoped`], which
//!   sets the pointer for the duration of each poll and clears it
//!   before the poll returns.
//!
//! The thread-local pointer is unsafe in isolation but safe under
//! that invariant: the realm's event loop polls the future with the
//! runtime lock held and the `Ctx` alive in the future itself, the
//! pointer is only set while that poll runs on this thread, and
//! `Witnesses::invoke` only fires synchronously from the runtime
//! interpreter inside the poll, never from a task of its own.

use std::cell::Cell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::Arc;

use ferrijs::host::Callback;
use ferrijs::rquickjs::{self, qjs::JSContext, CatchResultExt as _, Ctx, Function, Object, Value};
use moonproof_runtime::ir::error::{IrDriverError, Result as IrResult};
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue;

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
/// callback takes `(privateState, args)` and returns `{observed,
/// next}`. Calls back into JS via the thread-local `Ctx` set by the
/// surrounding host fn.
///
/// A saved script function (`Persistent` underneath) doesn't
/// implement `Send + Sync` even with rquickjs's `parallel` feature,
/// but the runtime requires the witnesses bundle to be both. The
/// wrapper makes that promise explicit: the callback is only restored
/// and called inside a poll of the realm's event loop, under the
/// runtime lock, which is what serialises every access to it. The
/// `Witnesses` trait's `Send + Sync` bound is for trait-object
/// compatibility, not for genuine concurrent invocation.
struct SendCallback(Callback);

// SAFETY: see [`SendCallback`]. Every restore and call happens with
// the realm's runtime lock held, inside a poll [`ctx_tls::scoped`]
// set the context pointer for.
unsafe impl Send for SendCallback {}
unsafe impl Sync for SendCallback {}

pub struct JsWitnesses {
    callbacks: HashMap<String, SendCallback>,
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
    pub fn new(callbacks: HashMap<String, Callback>) -> Self {
        Self {
            callbacks: callbacks
                .into_iter()
                .map(|(k, v)| (k, SendCallback(v)))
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
        // `Ctx<'_>` for the duration of the poll this call runs in, and
        // is cleared by the guard's `Drop` when the poll returns. The
        // runtime interpreter is the only synchronous caller of
        // `invoke`, and it runs inside that poll, so the pointer is
        // valid for the duration of this call.
        let ctx: Ctx<'_> = unsafe { Ctx::from_raw(raw) };
        let func = cb
            .0
            .restore(&ctx)
            .map_err(|e| IrDriverError::Witness(format!("restore witness fn: {e}")))?;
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
/// callback map [`JsWitnesses::new`] expects. Returns `Ok(None)` when
/// `obj` is undefined / missing so callers can passthrough to
/// `NoWitnesses` cleanly.
pub fn collect_js_witnesses<'js>(
    ctx: &Ctx<'js>,
    obj: Option<Object<'js>>,
) -> rquickjs::Result<Option<HashMap<String, Callback>>> {
    let Some(obj) = obj else {
        return Ok(None);
    };
    let mut out = HashMap::new();
    for entry in obj.props::<String, Function>() {
        let (name, func) = entry?;
        out.insert(name, Callback::save(ctx, func));
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some(out))
}

/// Thread-local QuickJS context pointer used by [`JsWitnesses`] to
/// reach JS from the synchronous `Witnesses::invoke` callback. Set
/// by [`install`] (per poll, through [`scoped`]), cleared by the
/// returned guard's `Drop`.
pub mod ctx_tls {
    use std::future::Future;

    use super::*;

    /// `future`, with the context pointer set for the duration of
    /// every poll. Per poll rather than once around the whole future:
    /// between polls the event loop runs other jobs, and the task that
    /// owns the loop may resume on another worker thread.
    pub fn scoped<'js, F>(ctx: &Ctx<'js>, future: F) -> impl Future<Output = F::Output> + 'js
    where
        F: Future + 'js,
    {
        let ctx = ctx.clone();
        let mut future = Box::pin(future);
        std::future::poll_fn(move |cx| {
            let _guard = install(&ctx);
            future.as_mut().poll(cx)
        })
    }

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
        let source = source.to_owned();
        engine.with_ctx(move |ctx| {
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
        engine.with_ctx(move |ctx| {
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
        engine.with_ctx(move |ctx| {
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
        engine.with_ctx(move |ctx| {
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
        engine.with_ctx(move |ctx| {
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
        engine.with_ctx(move |ctx| {
            assert!(ctx_tls::current().is_none());
            {
                let _guard = ctx_tls::install(ctx);
                assert!(ctx_tls::current().is_some());
            }
            assert!(ctx_tls::current().is_none());
        });
    }
}
