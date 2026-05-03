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
    /// Return the JS `typeof` of `expr`. Falls back to `"undefined"`
    /// when `expr` fails to parse / is undefined / throws — keeps the
    /// completer non-fatal for half-typed expressions.
    pub fn typeof_of(&self, expr: &str) -> String {
        let snippet = format!(
            "(()=>{{try{{return typeof ({});}}catch{{return 'undefined';}}}})()",
            expr
        );
        self.context
            .with(|ctx| -> rquickjs::Result<String> {
                ctx.eval::<String, _>(snippet.as_bytes())
            })
            .unwrap_or_else(|_| "undefined".to_owned())
    }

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

    /// Test-only escape hatch that runs `f` inside a QuickJS context
    /// scope. Used by the witness-bridge tests that need direct
    /// access to a `Ctx<'js>` to manufacture a `Persistent<Function>`
    /// without going through a full deploy round-trip.
    #[cfg(test)]
    pub fn with_ctx<R>(&self, f: impl FnOnce(&rquickjs::Ctx<'_>) -> R) -> R {
        self.context.with(|ctx| f(&ctx))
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

    let table = Function::new(
        ctx.clone(),
        |args: rquickjs::function::Rest<rquickjs::Value>| {
            let msg = render_table(&args);
            println!("{msg}");
        },
    )
    .context("creating console.table fn")?;

    let dir = Function::new(
        ctx.clone(),
        |args: rquickjs::function::Rest<rquickjs::Value>| {
            let msg = render_dir(&args);
            println!("{msg}");
        },
    )
    .context("creating console.dir fn")?;

    console.set("log", log).context("installing console.log")?;
    console.set("info", info).context("installing console.info")?;
    console.set("warn", warn).context("installing console.warn")?;
    console.set("error", error).context("installing console.error")?;
    console.set("table", table).context("installing console.table")?;
    console.set("dir", dir).context("installing console.dir")?;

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

/// Minimal `console.table` — accepts an array of objects (or a single
/// object) and prints a header + row layout. Falls back to
/// `value_to_display` when the input doesn't match the expected
/// shape, so passing a string / number / null still produces output
/// rather than a panic.
fn render_table(args: &rquickjs::function::Rest<rquickjs::Value>) -> String {
    let Some(first) = args.iter().next() else {
        return String::new();
    };

    let rows: Vec<rquickjs::Object> = if let Some(arr) = first.as_object().and_then(|o| {
        if o.contains_key("length").unwrap_or(false) {
            Some(o.clone())
        } else {
            None
        }
    }) {
        let len = arr.get::<_, u32>("length").unwrap_or(0);
        let mut out = Vec::with_capacity(len as usize);
        for i in 0..len {
            if let Ok(item) = arr.get::<_, rquickjs::Object>(i) {
                out.push(item);
            }
        }
        out
    } else if let Some(obj) = first.as_object() {
        vec![obj.clone()]
    } else {
        return value_to_display(first);
    };

    let mut columns: Vec<String> = Vec::new();
    for row in &rows {
        if let Ok(keys) = row.keys::<String>().collect::<Result<Vec<_>, _>>() {
            for k in keys {
                if !columns.iter().any(|c| c == &k) {
                    columns.push(k);
                }
            }
        }
    }
    if columns.is_empty() {
        return value_to_display(first);
    }

    let mut grid: Vec<Vec<String>> = Vec::with_capacity(rows.len() + 1);
    grid.push(columns.clone());
    for row in &rows {
        let mut cells = Vec::with_capacity(columns.len());
        for col in &columns {
            let cell = match row.get::<_, rquickjs::Value>(col.as_str()) {
                Ok(v) => value_to_display(&v),
                Err(_) => String::new(),
            };
            cells.push(cell);
        }
        grid.push(cells);
    }

    let widths: Vec<usize> = (0..columns.len())
        .map(|i| grid.iter().map(|row| row[i].chars().count()).max().unwrap_or(0))
        .collect();

    let mut out = String::new();
    for (ri, row) in grid.iter().enumerate() {
        for (ci, cell) in row.iter().enumerate() {
            if ci > 0 {
                out.push_str("  ");
            }
            out.push_str(cell);
            let pad = widths[ci].saturating_sub(cell.chars().count());
            for _ in 0..pad {
                out.push(' ');
            }
        }
        out.push('\n');
        if ri == 0 {
            for (ci, w) in widths.iter().enumerate() {
                if ci > 0 {
                    out.push_str("  ");
                }
                for _ in 0..*w {
                    out.push('-');
                }
            }
            out.push('\n');
        }
    }
    out.trim_end().to_owned()
}

/// `console.dir` — pretty-printed JSON dump of every argument.
/// `value_to_display` already routes objects through
/// `JSON.stringify` — `dir` adds whitespace via `JSON.stringify(_, _,
/// 2)` for readability.
fn render_dir(args: &rquickjs::function::Rest<rquickjs::Value>) -> String {
    args.iter()
        .map(|v| {
            v.ctx()
                .json_stringify_replacer_space(
                    v.clone(),
                    rquickjs::Value::new_undefined(v.ctx().clone()),
                    rquickjs::Value::new_int(v.ctx().clone(), 2),
                )
                .ok()
                .flatten()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_else(|| value_to_display(v))
        })
        .collect::<Vec<_>>()
        .join("\n")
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

    #[test]
    fn assert_passes_on_truthy() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.eval("assert(1 + 1 === 2)").unwrap();
    }

    #[test]
    fn assert_throws_on_falsy() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let err = engine.eval("assert(false, 'nope')").unwrap_err();
        assert!(format!("{err:#}").contains("nope"));
    }

    #[test]
    fn assert_eq_handles_bigint() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.eval("assertEq(42n, 42n)").unwrap();
        let err = engine.eval("assertEq(1n, 2n)").unwrap_err();
        assert!(format!("{err:#}").contains("assertEq failed"));
    }

    #[test]
    fn bytes_utf8_round_trips() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("bytes.utf8Decode(bytes.utf8Encode('héllo'))")
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"héllo\""));
    }

    #[test]
    fn bytes_sha256_known_vector() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("hex.encode(bytes.sha256(bytes.utf8Encode('abc')))")
            .unwrap();
        assert_eq!(
            out.as_deref(),
            Some("\"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\"")
        );
    }

    #[test]
    fn bytes_base64_round_trips() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("bytes.base64Encode(bytes.utf8Encode('hello'))")
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"aGVsbG8=\""));
    }

    #[test]
    fn path_join_and_basename() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine.eval("path.basename('/a/b/c.txt')").unwrap();
        assert_eq!(out.as_deref(), Some("\"c.txt\""));
        let joined = engine.eval("path.join('a', 'b', 'c')").unwrap();
        assert!(joined.unwrap().contains("a") && true);
    }

    #[test]
    fn fs_read_write_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hello.txt");
        let path_str = path.to_str().unwrap().replace('\\', "/");
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine
            .eval(&format!("fs.writeFile({:?}, 'hi')", path_str))
            .unwrap();
        let out = engine
            .eval(&format!("fs.readFile({:?})", path_str))
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"hi\""));
    }

    #[test]
    fn time_sleep_returns_after_delay() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let start = std::time::Instant::now();
        engine.eval("await time.sleep(40)").unwrap();
        assert!(start.elapsed() >= std::time::Duration::from_millis(35));
    }

    #[test]
    fn until_resolves_when_predicate_becomes_true() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval(
                "(() => { let i = 0; \
                 globalThis.__pred = () => ++i >= 3; })(); \
                 await until(() => __pred(), { intervalMs: 5, timeoutMs: 200 })",
            )
            .unwrap();
        assert_eq!(out.as_deref(), Some("true"));
    }

    #[test]
    fn until_rejects_on_timeout() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let err = engine
            .eval("await until(() => false, { intervalMs: 5, timeoutMs: 30 })")
            .unwrap_err();
        assert!(format!("{err:#}").contains("timed out"));
    }

    #[test]
    fn process_argv_starts_empty_in_repl_mode() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine.eval("process.argv.length").unwrap();
        assert_eq!(out.as_deref(), Some("0"));
    }

    #[test]
    fn process_env_returns_undefined_for_missing() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("process.env('THIS_DOES_NOT_EXIST_XYZ')")
            .unwrap();
        assert_eq!(out, None);
    }

    #[test]
    fn prove_namespace_methods_are_bound() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval(
                "[typeof prove.k, typeof prove.fetchParams, typeof prove.preimage, \
                 typeof prove.tx, typeof prove.check].join(',')",
            )
            .unwrap();
        assert_eq!(
            out.as_deref(),
            Some("\"function,function,function,function,function\"")
        );
    }

    #[test]
    fn contracts_namespace_exposes_inspect_and_verify() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("[typeof contracts.inspect, typeof contracts.verify].join(',')")
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"function,function\""));
    }

    #[test]
    fn rng_seed_then_bytes_is_deterministic() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        engine.eval("rng.seed(1234n)").unwrap();
        let a = engine
            .eval("hex.encode(rng.bytes(8))")
            .unwrap()
            .unwrap();
        engine.eval("rng.seed(1234n)").unwrap();
        let b = engine
            .eval("hex.encode(rng.bytes(8))")
            .unwrap()
            .unwrap();
        assert_eq!(a, b, "same seed must produce same bytes");
    }

    #[test]
    fn rng_reset_returns_to_entropy_mode() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        assert_eq!(engine.eval("rng.seeded()").unwrap().as_deref(), Some("false"));
        engine.eval("rng.seed(42n)").unwrap();
        assert_eq!(engine.eval("rng.seeded()").unwrap().as_deref(), Some("true"));
        engine.eval("rng.reset()").unwrap();
        assert_eq!(engine.eval("rng.seeded()").unwrap().as_deref(), Some("false"));
    }

    #[test]
    fn rng_seed_accepts_number_bigint_and_string() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        // number
        engine.eval("rng.seed(7)").unwrap();
        // bigint
        engine.eval("rng.seed(7n)").unwrap();
        // decimal string
        engine.eval("rng.seed('7')").unwrap();
    }

    #[test]
    fn scoped_tx_global_is_a_function() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine.eval("typeof scopedTx").unwrap();
        assert_eq!(out.as_deref(), Some("\"function\""));
    }

    #[test]
    fn maintenance_host_fns_bound() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval(
                "[typeof __circuitMaintenanceRemoveVk, \
                  typeof __circuitMaintenanceInsertVk, \
                  typeof __contractMaintenanceReplaceAuthority].join(',')",
            )
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"function,function,function\""));
    }

    #[test]
    fn tx_wait_attached_to_tx_fn() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("typeof tx + '/' + typeof tx.wait")
            .unwrap();
        assert_eq!(out.as_deref(), Some("\"function/function\""));
    }
}
