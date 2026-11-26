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
//!   name. Synchronous `Witnesses::invoke` is called by the runtime
//!   interpreter from inside the future of a host fn (deploy, call,
//!   scoped tx), which wraps that future in [`ferrijs::host::scoped`];
//!   `invoke` reaches the realm's context through
//!   [`ferrijs::host::with_current`] and calls straight in.

use std::collections::HashMap;
use std::sync::Arc;

use ferrijs::host::SendCallback;
use ferrijs::rquickjs::{self, CatchResultExt as _, Ctx, Function, Object, Value};
use moonproof_runtime::ir::error::{IrDriverError, Result as IrResult};
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime_ir::RuntimeValue;

use moonproof_runtime_ir::ir::TypeDescriptor;

use crate::host::json_bridge::{js_to_runtime, runtime_to_js, typed_to_js};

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
/// next}`.
pub struct JsWitnesses {
    callbacks: HashMap<String, SendCallback>,
    arguments: HashMap<String, Vec<TypeDescriptor>>,
    spread: bool,
}

impl std::fmt::Debug for JsWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsWitnesses")
            .field("witnesses", &self.callbacks.keys().collect::<Vec<_>>())
            .field("typed", &self.arguments.keys().collect::<Vec<_>>())
            .field("spread", &self.spread)
            .finish()
    }
}

impl JsWitnesses {
    /// Build a witnesses bundle from a `{name: Function}` map.
    pub fn new(callbacks: HashMap<String, SendCallback>) -> Self {
        Self {
            callbacks,
            arguments: HashMap::new(),
            spread: false,
        }
    }

    /// Call each witness as `(privateState, ...args)`, its arguments
    /// spread, rather than with them as one array.
    #[must_use]
    pub fn with_spread_arguments(mut self) -> Self {
        self.spread = true;
        self
    }

    /// Hand each witness its arguments shaped by their declared types,
    /// keyed by witness name; a witness absent here gets them untyped.
    #[must_use]
    pub fn with_argument_types(mut self, arguments: HashMap<String, Vec<TypeDescriptor>>) -> Self {
        self.arguments = arguments;
        self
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
        let types = self.arguments.get(witness_name).map(Vec::as_slice);
        let spread = self.spread;
        ferrijs::host::with_current(|ctx| call_witness(ctx, cb, witness_name, args, types, spread, private_state))
            .unwrap_or_else(|| {
                Err(IrDriverError::Witness(format!(
                    "JsWitnesses invoked outside a host call (witness `{witness_name}`); \
                     the host fn must drive it inside `ferrijs::host::scoped`"
                )))
            })
    }
}

fn call_witness(
    ctx: &Ctx<'_>,
    cb: &SendCallback,
    witness_name: &str,
    args: &RuntimeValue,
    types: Option<&[TypeDescriptor]>,
    spread: bool,
    private_state: &RuntimeValue,
) -> IrResult<WitnessResult> {
    let func = cb
        .restore(ctx)
        .map_err(|e| IrDriverError::Witness(format!("restore witness fn: {e}")))?;
    let ps_js = runtime_to_js(ctx, private_state)
        .map_err(|e| IrDriverError::Witness(format!("encode private_state: {e}")))?;
    let args_js = match (args, types) {
        (RuntimeValue::Array(items), Some(types)) if items.len() == types.len() => {
            typed_args(ctx, items, types)
        }
        _ => runtime_to_js(ctx, args),
    }
    .map_err(|e| IrDriverError::Witness(format!("encode args: {e}")))?;
    let called = if spread {
        let items: Vec<Value> = match args_js.as_array() {
            Some(array) => array.iter().collect::<rquickjs::Result<_>>().map_err(|e| {
                IrDriverError::Witness(format!("spread args: {e}"))
            })?,
            None => Vec::new(),
        };
        func.call((ps_js, rquickjs::function::Rest(items)))
    } else {
        func.call((ps_js, args_js))
    };
    let result_value: Value = called.catch(ctx).map_err(|e| {
        let body = match &e {
            rquickjs::CaughtError::Exception(exc) => exc
                .message()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| exc.to_string()),
            other => format!("{other}"),
        };
        IrDriverError::Witness(format!("witness `{witness_name}` threw: {body}"))
    })?;
    let result_obj = result_value.clone().into_object().ok_or_else(|| {
        IrDriverError::Witness(format!(
            "witness `{witness_name}` returned non-object; \
                 expected `{{observed, next}}`"
        ))
    })?;
    if !result_obj.contains_key("observed").unwrap_or(false) {
        return Err(IrDriverError::Witness(format!(
            "witness `{witness_name}` returned an object without `observed`; \
             expected `{{observed, next}}`: the value the circuit sees and the next private state"
        )));
    }
    let observed_js: Value = result_obj
        .get("observed")
        .map_err(|e| IrDriverError::Witness(format!("get observed: {e}")))?;
    let next_js: Value = result_obj
        .get("next")
        .map_err(|e| IrDriverError::Witness(format!("get next: {e}")))?;
    let observed = js_to_runtime(ctx, observed_js)
        .map_err(|e| IrDriverError::Witness(format!("decode observed: {e}")))?;
    let next_private_state = js_to_runtime(ctx, next_js)
        .map_err(|e| IrDriverError::Witness(format!("decode next: {e}")))?;
    Ok(WitnessResult {
        observed,
        next_private_state,
    })
}

fn typed_args<'js>(
    ctx: &Ctx<'js>,
    items: &[RuntimeValue],
    types: &[TypeDescriptor],
) -> rquickjs::Result<Value<'js>> {
    let out = rquickjs::Array::new(ctx.clone())?;
    for (i, (item, ty)) in items.iter().zip(types).enumerate() {
        out.set(i, typed_to_js(ctx, item, ty)?)?;
    }
    Ok(out.into_value())
}

/// Convenience: collect a `{name: Function}` JS object into the
/// callback map [`JsWitnesses::new`] expects. Returns `Ok(None)` when
/// `obj` is undefined / missing so callers can passthrough to
/// `NoWitnesses` cleanly.
pub fn collect_js_witnesses<'js>(
    ctx: &Ctx<'js>,
    obj: Option<Object<'js>>,
) -> rquickjs::Result<Option<HashMap<String, SendCallback>>> {
    let Some(obj) = obj else {
        return Ok(None);
    };
    let mut out = HashMap::new();
    for entry in obj.props::<String, Function>() {
        let (name, func) = entry?;
        out.insert(name, SendCallback::save(ctx, func)?);
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    use ferrijs::host;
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
            let result =
                host::enter(ctx, || witnesses.invoke("localCount", &rv!([]), &rv!(7))).unwrap();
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
            let result =
                host::enter(ctx, || witnesses.invoke("big", &rv!([]), &rv!(null))).unwrap();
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
            let err =
                host::enter(ctx, || witnesses.invoke("missing", &rv!([]), &rv!(null))).unwrap_err();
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
            let err =
                host::enter(ctx, || witnesses.invoke("boom", &rv!([]), &rv!(null))).unwrap_err();
            let msg = format!("{err}");
            assert!(msg.contains("kaboom"), "got: {msg}");
        });
    }

    #[test]
    fn current_ctx_unset_outside_a_host_call() {
        // Run on a fresh thread so any prior test's TLS state is
        // guaranteed not to leak into this assertion.
        std::thread::spawn(|| {
            assert!(host::with_current(|_| ()).is_none());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn current_ctx_clears_when_the_host_call_returns() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.with_ctx(move |ctx| {
            assert!(host::with_current(|_| ()).is_none());
            host::enter(ctx, || {
                assert!(host::with_current(|_| ()).is_some());
            });
            assert!(host::with_current(|_| ()).is_none());
        });
    }
}
