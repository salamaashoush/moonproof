//! The console's JavaScript realm: one ferrijs [`Runtime`] carrying
//! moonproof's host surface, its policy, and the tokio runtime its
//! event loop and every async host fn run on.
//!
//! Every REPL input is one run of the realm. `globalThis` state, and
//! the lexical declarations of earlier inputs, persist between runs.

use std::io::IsTerminal as _;
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, CatchResultExt as _, CaughtError, Ctx, Value};
use ferrijs_bundle::{Bundler, BundlerOptions, BytecodeCache};
use ferrijs::{
    ConsoleEntry, ConsoleLevel, ConsoleOptions, ConsoleSink, Identity, Limits, Permissions,
    ProcessOptions, RunOptions, Runtime, ScriptError,
};

use crate::host::testing::TestingExtension;
use crate::host::MoonproofExtension;
use crate::session::ReplSession;
use crate::ConsoleArgs;

/// One realm plus the tokio runtime that drives it. The realm is
/// declared first so it is dropped first, while the runtime that owns
/// its event loop is still alive.
pub struct Engine {
    realm: Runtime,
    tokio: tokio::runtime::Runtime,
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
        let realm = tokio
            .block_on(build_realm(args))
            .map_err(|e| anyhow!("building the JavaScript realm: {}", e.message))?;
        Ok(Self { realm, tokio })
    }

    /// Evaluate a single REPL input. Returns the JS value of the last
    /// expression, formatted as the REPL shows values.
    /// `None` means the result was `undefined` — typical for
    /// statements like `let x = 1`.
    pub fn eval(&self, source: &str) -> Result<Option<String>> {
        let source = source.to_owned();
        let run = self.tokio.block_on(self.realm.run(
            RunOptions::default(),
            Box::new(move |ctx| Box::pin(async move { eval_body(&ctx, &source).await })),
        ));
        run.result.map_err(|e| anyhow!("{}", e.message))
    }

    /// Run the file at `path` once. TypeScript and ES modules are bundled
    /// (imports resolved, types stripped, bytecode cached between runs)
    /// and evaluated as a module, printing nothing; a plain script is
    /// evaluated as a REPL input and answers its last value.
    pub fn run_file(&self, path: &Path) -> Result<Option<String>> {
        let path = std::fs::canonicalize(path).with_context(|| format!("reading {}", path.display()))?;
        let source = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        if !ferrijs_bundle::is_typescript_path(&path) && !ferrijs_bundle::source_is_es_module(&source) {
            return self.eval(&source);
        }
        let root = path.parent().map_or_else(std::path::PathBuf::new, Path::to_path_buf);
        let name = path
            .file_name()
            .map_or_else(|| "script.js".to_owned(), |n| n.to_string_lossy().into_owned());
        let bundler = Bundler::new(
            BundlerOptions::default(),
            Arc::clone(self.realm.registry()),
            BytecodeCache::for_app("moonproof"),
        );
        let run = self.tokio.block_on(async {
            let module = bundler
                .compile(std::slice::from_ref(&path), &root, &name)
                .await
                .map_err(|e| anyhow!("{e}"))?;
            Ok::<_, anyhow::Error>(self.realm.eval_module(&module, &[], RunOptions::default()).await)
        })?;
        run.result.map(|_| None).map_err(|e| anyhow!("{}", e.message))
    }

    /// Return the JS `typeof` of `expr`. Falls back to `"undefined"`
    /// when `expr` fails to parse / is undefined / throws — keeps the
    /// completer non-fatal for half-typed expressions.
    pub fn typeof_of(&self, expr: &str) -> String {
        let snippet = format!(
            "(()=>{{try{{return typeof ({});}}catch{{return 'undefined';}}}})()",
            expr
        );
        self.inspect(snippet)
            .unwrap_or_else(|| "undefined".to_owned())
    }

    /// Enumerate own-property names of a JS expression. Used by the
    /// REPL's tab-completion helper: `c.<TAB>` evaluates
    /// `Object.keys(c)` to enumerate the deployed-contract Proxy's
    /// circuit + ledger field names. A failed eval (undefined
    /// expression, parse error) returns an empty list rather than
    /// surfacing — the caller falls back to its static keyword set.
    pub fn keys_of(&self, expr: &str) -> Vec<String> {
        let snippet = format!("(()=>{{try{{return Object.keys(({}));}}catch{{return [];}}}})()", expr);
        self.inspect(snippet).unwrap_or_default()
    }

    /// Evaluate a completer probe on the realm's loop, outside the run
    /// bracket: a keystroke must never arm (or trip) the run deadline.
    fn inspect<T>(&self, snippet: String) -> Option<T>
    where
        T: for<'js> rquickjs::FromJs<'js> + Send + 'static,
    {
        self.tokio
            .block_on(self.realm.with(move |ctx| {
                Box::pin(async move { ctx.eval::<T, _>(snippet).catch(&ctx).ok() })
            }))
            .ok()
            .flatten()
    }

    /// Test-only escape hatch that runs `f` on the realm's event loop
    /// with its context. Used by the witness-bridge tests that need a
    /// `Ctx<'js>` to save script functions without a full deploy
    /// round-trip. A panic inside `f` is carried back to the caller.
    #[cfg(test)]
    pub fn with_ctx<R, F>(&self, f: F) -> R
    where
        R: Send + 'static,
        F: for<'js> FnOnce(&Ctx<'js>) -> R + Send + 'static,
    {
        let outcome = self
            .tokio
            .block_on(self.realm.with(move |ctx| {
                Box::pin(async move {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&ctx)))
                })
            }))
            .expect("the realm's event loop is running");
        match outcome {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}

/// The realm the console runs in. The grants reproduce what the
/// console's scripts could always reach: the whole filesystem for read
/// and write, the whole environment, and (new with `fetch`) any host.
/// Nothing else: no `child_process`, no `os` facts.
async fn build_realm(args: ConsoleArgs) -> Result<Runtime, ScriptError> {
    let permissions = Permissions::none()
        .allow_all_read()
        .allow_all_write()
        .allow_all_env()
        .allow_all_net();
    let mut argv = Vec::new();
    if let Some(exec) = &args.exec {
        argv.push(exec.display().to_string());
        argv.extend(args.script_args.iter().cloned());
    }
    let session = ReplSession::new(args);
    Runtime::builder()
        .permissions(permissions)
        // A REPL input that deploys a contract or waits on `until(...)`
        // runs as long as the network takes, so no run has a deadline.
        .limits(Limits {
            timeout: None,
            ..Limits::default()
        })
        .identity(Identity::new("moonproof", env!("CARGO_PKG_VERSION")))
        .process(ProcessOptions {
            argv,
            ..ProcessOptions::default()
        })
        .console(ConsoleOptions {
            sink: Some(Arc::new(TerminalConsole)),
            ..ConsoleOptions::default()
        })
        .fs_global(true)
        .on_uncaught(|error| eprintln!("uncaught {}", error.message))
        .on_exit(exit_process)
        .extension(TestingExtension::from_working_directory())
        .extension(MoonproofExtension::new(session))
        .build()
        .await
}

/// `process.exit(code)` ends the console process, as it does under
/// Node: the console is the process the script was started as, and
/// `--exec` scripts use it to set their exit status.
fn exit_process(code: i32) {
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code);
}

/// One REPL input. Evaluated as global code in promise mode so
/// top-level `await` parses and top-level `let` / `const` persist
/// into the next input, the way they do at Node's prompt.
async fn eval_body(ctx: &Ctx<'_>, source: &str) -> Result<Option<String>, ScriptError> {
    let caught =
        |e: rquickjs::Error| ScriptError::from_caught(ctx, CaughtError::from_error(ctx, e), source);
    let promise = ctx.eval_promise(source).map_err(caught)?;
    let wrapped: Value<'_> = promise.into_future().await.map_err(caught)?;
    let value = unwrap_async_eval_result(ctx, wrapped).map_err(caught)?;
    if value.is_undefined() {
        return Ok(None);
    }
    let rendered = crate::host::util::format_value(ctx, &value).map_err(caught)?;
    Ok(Some(rendered))
}

/// QuickJS's `JS_EVAL_FLAG_ASYNC` always resolves with an object
/// `{value: X}` (or `{}` for statements). Strip that wrapper so the
/// REPL's pretty-printer sees the original last-expression value.
fn unwrap_async_eval_result<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
) -> rquickjs::Result<Value<'js>> {
    if let Some(obj) = value.as_object() {
        if obj.contains_key("value")? {
            return obj.get("value");
        }
        // Empty wrapper object — script produced no value (statement
        // like `let x = 1`). Surface as undefined so the REPL omits
        // the print.
        return Ok(Value::new_undefined(ctx.clone()));
    }
    Ok(value)
}

/// `console.*` straight to the terminal as each call happens, on the
/// stream Node would use. `info`, `warn` and `error` are mirrored into
/// `tracing` so REPL output and harness logs share a sink.
#[derive(Debug)]
struct TerminalConsole;

impl ConsoleSink for TerminalConsole {
    fn emit(&self, entry: &ConsoleEntry) {
        use std::io::Write as _;
        let message = &entry.message;
        match entry.level {
            ConsoleLevel::Info => tracing::info!(target: "moonproof::console", "{message}"),
            ConsoleLevel::Warn => tracing::warn!(target: "moonproof::console", "{message}"),
            ConsoleLevel::Error => tracing::error!(target: "moonproof::console", "{message}"),
            _ => {}
        }
        let _ = if to_stderr(entry.level) {
            writeln!(std::io::stderr(), "{message}")
        } else {
            writeln!(std::io::stdout(), "{message}")
        };
    }

    fn styled_for(&self, level: ConsoleLevel) -> bool {
        if to_stderr(level) {
            std::io::stderr().is_terminal()
        } else {
            std::io::stdout().is_terminal()
        }
    }
}

fn to_stderr(level: ConsoleLevel) -> bool {
    match level {
        ConsoleLevel::Warn | ConsoleLevel::Error | ConsoleLevel::Trace | ConsoleLevel::System => {
            true
        }
        ConsoleLevel::Log | ConsoleLevel::Info | ConsoleLevel::Debug => false,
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
    fn formats_array() {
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
            .eval(&format!("fs.writeFileSync({:?}, 'hi')", path_str))
            .unwrap();
        let out = engine
            .eval(&format!("fs.readFileSync({:?}, 'utf8')", path_str))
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
        let out = engine.eval("process.argv.slice(2).length").unwrap();
        assert_eq!(out.as_deref(), Some("0"));
    }

    #[test]
    fn process_env_returns_undefined_for_missing() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let out = engine
            .eval("process.env.THIS_DOES_NOT_EXIST_XYZ")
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
    fn surface_is_native_classes_without_hidden_globals() {
        let engine = Engine::new(ConsoleArgs::default()).unwrap();
        let hidden = engine
            .eval("Object.getOwnPropertyNames(globalThis).filter((k) => k.startsWith('__')).join(',')")
            .unwrap();
        assert_eq!(hidden.as_deref(), Some("\"\""));
        let classes = engine
            .eval("[Chain, Contract, IrHandle, DeployedHandle].map((c) => typeof c).join(',')")
            .unwrap();
        assert_eq!(classes.as_deref(), Some("\"function,function,function,function\""));
        let refused = engine
            .eval("(() => { try { new DeployedHandle(); return 'built'; } catch (e) { return e.message; } })()")
            .unwrap()
            .unwrap();
        assert!(refused.contains("comes from deploy()"), "{refused}");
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
