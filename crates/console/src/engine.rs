//! QuickJS engine wiring: builds the runtime + context, installs the
//! console.log shim from `preamble.js`, evaluates user-typed source.
//!
//! The Day 1-2 scaffold runs the engine in synchronous mode — every
//! expression is evaluated to completion on the calling thread. The
//! async bridge (`AsyncRuntime`/`AsyncContext`) is wired in once the
//! first host function that returns a `Promise` lands.

use anyhow::{anyhow, Context as _, Result};
use rquickjs::{CatchResultExt as _, Context, Function, Object, Runtime};

use crate::host;
use crate::session::ReplSession;
use crate::ConsoleArgs;

const PREAMBLE: &str = include_str!("preamble.js");

/// Owned QuickJS runtime + context plus the parent tokio runtime that
/// drives host-fn async work. Single-threaded; the REPL serialises
/// every eval through the same context so global state (declarations,
/// loaded IRs, deployed contracts) persists between prompts.
pub struct Engine {
    _runtime: Runtime,
    context: Context,
    _tokio: tokio::runtime::Runtime,
    _session: ReplSession,
}

impl Engine {
    /// Build a fresh engine. `args` carries the network / wallet
    /// hints from the CLI; the embedded session resolves them lazily
    /// when a host fn first needs them.
    pub fn new(args: ConsoleArgs) -> Result<Self> {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("moonproof-console")
            .build()
            .context("building tokio runtime")?;
        let session = ReplSession::new(args, tokio.handle().clone());

        let runtime = Runtime::new().context("creating QuickJS runtime")?;
        let context = Context::full(&runtime).context("creating QuickJS context")?;

        context.with(|ctx| -> Result<()> {
            install_console(&ctx).context("installing console shim")?;
            host::install(&ctx, session.clone()).context("installing host fns")?;
            ctx.eval::<(), _>(PREAMBLE)
                .catch(&ctx)
                .map_err(|e| anyhow!("evaluating preamble.js: {e}"))?;
            Ok(())
        })?;

        Ok(Self {
            _runtime: runtime,
            context,
            _tokio: tokio,
            _session: session,
        })
    }

    /// Evaluate a single REPL input line. Returns the JS value of the
    /// last expression, formatted via the preamble's `__format`
    /// helper. `None` means the result was `undefined` — typical for
    /// statements like `let x = 1`.
    /// Enumerate own-property names of a JS expression. Used by the
    /// REPL's tab-completion helper: `c.<TAB>` evaluates
    /// `Object.keys(c)` to enumerate the deployed-contract Proxy's
    /// circuit + ledger field names. A failed eval (undefined
    /// expression, parse error) returns an empty list rather than
    /// surfacing — the caller falls back to its static keyword set.
    pub fn keys_of(&self, expr: &str) -> Vec<String> {
        let snippet = format!("(()=>{{try{{return Object.keys(({}));}}catch{{return [];}}}})()", expr);
        let result: Result<Vec<String>> = self.context.with(|ctx| -> Result<Vec<String>> {
            let arr: rquickjs::Array = ctx
                .eval(snippet.as_bytes())
                .catch(&ctx)
                .map_err(|e| format_caught_error(&e))?;
            let mut out = Vec::with_capacity(arr.len());
            for i in 0..arr.len() {
                if let Ok(s) = arr.get::<String>(i) {
                    out.push(s);
                }
            }
            Ok(out)
        });
        result.unwrap_or_default()
    }

    pub fn eval(&self, source: &str) -> Result<Option<String>> {
        self.context.with(|ctx| -> Result<Option<String>> {
            // Evaluate in promise mode so top-level `await` parses
            // and so any host fn that returns a Promise (or a sync
            // value the user `await`s) finishes here on the calling
            // thread. `Promise::finish` pumps the QuickJS job queue
            // until the promise settles — adequate for the REPL's
            // sync/blocking host fns. Futures-driven host fns will
            // move to `AsyncContext` when they land.
            //
            // QuickJS's async eval wraps the result as `{value: X}`
            // (or `{}` for statements that produce no value), so
            // unwrap to the inner field before handing it to the
            // preamble's `__format` helper.
            let promise = ctx
                .eval_promise(source)
                .catch(&ctx)
                .map_err(|e| format_caught_error(&e))?;
            let wrapped: rquickjs::Value = promise
                .finish()
                .catch(&ctx)
                .map_err(|e| format_caught_error(&e))?;
            let value = unwrap_async_eval_result(&ctx, wrapped)?;
            if value.is_undefined() {
                return Ok(None);
            }
            let globals = ctx.globals();
            let formatter: Function = globals
                .get("__format")
                .context("preamble missing __format")?;
            let rendered: String = formatter
                .call((value,))
                .catch(&ctx)
                .map_err(|e| format_caught_error(&e))?;
            Ok(Some(rendered))
        })
    }
}

/// QuickJS's `JS_EVAL_FLAG_ASYNC` always resolves with an object
/// `{value: X}` (or `{}` for statements). Strip that wrapper so the
/// REPL's pretty-printer sees the original last-expression value.
fn unwrap_async_eval_result<'js>(
    ctx: &rquickjs::Ctx<'js>,
    value: rquickjs::Value<'js>,
) -> Result<rquickjs::Value<'js>> {
    if let Some(obj) = value.as_object() {
        if obj.contains_key("value")? {
            return Ok(obj.get("value")?);
        }
        // Empty wrapper object — script produced no value (statement
        // like `let x = 1`). Surface as undefined so the REPL omits
        // the print.
        return Ok(rquickjs::Value::new_undefined(ctx.clone()));
    }
    Ok(value)
}

/// Render a `CaughtError` so REPL output shows the JS exception
/// message directly instead of rquickjs's debug-printed
/// `String(Ok("…"))` wrapper. Falls back to the catch-all Display
/// for non-string exceptions (Error objects already format
/// readably; raw values render via JSON.stringify).
fn format_caught_error(err: &rquickjs::CaughtError<'_>) -> anyhow::Error {
    use rquickjs::CaughtError;

    match err {
        CaughtError::Exception(exc) => {
            let message = exc.message();
            let body = match message {
                Some(m) if !m.is_empty() => m,
                _ => exc.to_string(),
            };
            anyhow!("{body}")
        }
        CaughtError::Value(v) => {
            if let Some(s) = v.as_string() {
                if let Ok(rendered) = s.to_string() {
                    return anyhow!("{rendered}");
                }
            }
            anyhow!("{err}")
        }
        other => anyhow!("{other}"),
    }
}

/// Install a minimal `console` object exposing `log`, `error`, `warn`,
/// `info`. Each routes through `tracing` so REPL output and harness
/// logs share a sink.
fn install_console(ctx: &rquickjs::Ctx<'_>) -> Result<()> {
    let console = Object::new(ctx.clone()).context("constructing console object")?;

    let log = Function::new(ctx.clone(), |args: rquickjs::function::Rest<rquickjs::Value>| {
        let msg = render_args(&args);
        println!("{msg}");
    })
    .context("creating console.log fn")?;

    let info = Function::new(
        ctx.clone(),
        |args: rquickjs::function::Rest<rquickjs::Value>| {
            let msg = render_args(&args);
            tracing::info!(target: "moonproof::console", "{msg}");
            println!("{msg}");
        },
    )
    .context("creating console.info fn")?;

    let warn = Function::new(
        ctx.clone(),
        |args: rquickjs::function::Rest<rquickjs::Value>| {
            let msg = render_args(&args);
            tracing::warn!(target: "moonproof::console", "{msg}");
            eprintln!("{msg}");
        },
    )
    .context("creating console.warn fn")?;

    let error = Function::new(
        ctx.clone(),
        |args: rquickjs::function::Rest<rquickjs::Value>| {
            let msg = render_args(&args);
            tracing::error!(target: "moonproof::console", "{msg}");
            eprintln!("{msg}");
        },
    )
    .context("creating console.error fn")?;

    console.set("log", log).context("installing console.log")?;
    console.set("info", info).context("installing console.info")?;
    console.set("warn", warn).context("installing console.warn")?;
    console.set("error", error).context("installing console.error")?;

    ctx.globals()
        .set("console", console)
        .context("binding console global")?;
    Ok(())
}

fn render_args(args: &rquickjs::function::Rest<rquickjs::Value>) -> String {
    args.iter()
        .map(value_to_display)
        .collect::<Vec<_>>()
        .join(" ")
}

fn value_to_display(v: &rquickjs::Value) -> String {
    if let Some(s) = v.as_string() {
        return s.to_string().unwrap_or_default();
    }
    if let Some(n) = v.as_number() {
        return format_number(n);
    }
    if let Some(b) = v.as_bool() {
        return b.to_string();
    }
    if v.is_null() {
        return "null".to_owned();
    }
    if v.is_undefined() {
        return "undefined".to_owned();
    }
    if let Some(big) = v.as_big_int() {
        return match big.clone().to_i64() {
            Ok(n) => format!("{n}n"),
            Err(_) => "<bigint>".to_owned(),
        };
    }
    // Fall back to JSON stringify for arrays/objects when possible;
    // otherwise show the type tag. Real pretty-printing comes later.
    match v.ctx().json_stringify(v.clone()) {
        Ok(Some(s)) => s.to_string().unwrap_or_default(),
        _ => format!("[{:?}]", v.type_of()),
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.is_finite() && n.abs() < 1e16 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        assert_eq!(engine.eval("1 + 1").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn returns_none_for_undefined() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        assert_eq!(engine.eval("let x = 5").unwrap(), None);
    }

    #[test]
    fn formats_bigint_with_n_suffix() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        assert_eq!(engine.eval("42n + 1n").unwrap().as_deref(), Some("43n"));
    }

    #[test]
    fn formats_array_via_preamble() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine.eval("[1, 2, 3]").unwrap().unwrap();
        assert!(out.contains('1') && out.contains('3'));
    }

    #[test]
    fn surfaces_runtime_error() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let err = engine.eval("never_defined_xyz").unwrap_err();
        assert!(format!("{err:#}").contains("never_defined_xyz"));
    }

    #[test]
    fn state_persists_across_eval_calls() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.eval("globalThis.counter = 0").unwrap();
        engine.eval("counter += 7").unwrap();
        assert_eq!(engine.eval("counter").unwrap().as_deref(), Some("7"));
    }
}
