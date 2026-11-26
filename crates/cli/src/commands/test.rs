//! `moonproof test` — language-aware test runner.
//!
//! Dispatches to one of:
//!
//! 1. `[scripts.test]` from `moonproof.toml` (Anchor pattern; runs as
//!    a shell command, fully escape-hatched).
//! 2. The language-default runner picked from `[project] language`:
//!    moonproof's own runner for TypeScript and JavaScript (Playwright's
//!    test API with contract fixtures, on the embedded engine), and
//!    `cargo test`, `pytest`, … for the rest.
//!
//! `--integration` always spins the bollard sandbox and exports
//! `MOONPROOF_{NODE,INDEXER,PROOF_SERVER}_URL` so every host
//! language's tests pick the live endpoints up via env. `--fuzz N`
//! sets `MOONPROOF_FUZZ_RUNS=N`. Same env contract across runners.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use moonproof_harness::SandboxBuilder;
use notify::{EventKind, RecursiveMode, Watcher};

use crate::cli::{BuildArgs, TestArgs};
use crate::commands::build;
use crate::config::resolver::{resolve, ResolvedConfig};

pub fn run(args: TestArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    if !args.no_build {
        // Preflight: ensure compactc has run + codegen output is
        // current. `cargo test` triggers its own `cargo build` step
        // anyway, so the only reason to call build here is the
        // compactc + codegen passes — they're not in the cargo build
        // graph (compactc lives outside cargo entirely).
        eprintln!("moonproof test: preflight build");
        build::run(BuildArgs {
            contract: None,
            no_codegen: false,
            // Skip the trailing `cargo build` — `cargo test` below
            // does its own.
            no_cargo: true,
            ir_source: None,
        })
        .context("preflight `moonproof build` failed")?;
    }

    if args.watch {
        return run_watch(&args, &cfg, &project_root);
    }
    run_once(&args, &cfg, &project_root)
}

/// Per-language test runner. Order: scripts.test override (Anchor
/// pattern) → language default: moonproof's own runner for TypeScript
/// and JavaScript, an external command for every other language.
#[derive(Debug, Clone)]
enum Runner {
    /// moonproof's own runner: Playwright's test API on the embedded
    /// engine, with contract fixtures.
    Builtin,
    External(External),
}

/// A test command moonproof runs as a child process; how `--integration`
/// and `--coverage` adapt depends on which.
#[derive(Debug, Clone)]
enum External {
    /// `[scripts.test] = "..."`. Run via the host shell.
    Shell(String),
    /// `cargo test` family (Rust).
    Cargo,
    /// `pytest` (Python).
    Pytest,
    /// `go test ./...` (Go).
    Go,
    /// `gradle test` (Kotlin).
    Gradle,
    /// `swift test` (Swift).
    Swift,
    /// `dotnet test` (.NET / C#).
    Dotnet,
}

impl External {
    fn label(&self) -> &'static str {
        match self {
            Self::Shell(_) => "scripts.test",
            Self::Cargo => "cargo test",
            Self::Pytest => "pytest",
            Self::Go => "go test",
            Self::Gradle => "gradle test",
            Self::Swift => "swift test",
            Self::Dotnet => "dotnet test",
        }
    }
}

fn pick_runner(cfg: &ResolvedConfig) -> Result<Runner> {
    if let Some(script) = cfg.merged.scripts.get("test").cloned() {
        return Ok(Runner::External(External::Shell(script)));
    }
    let lang = cfg
        .merged
        .project
        .as_ref()
        .and_then(|p| p.language.as_deref())
        .unwrap_or("rust")
        .to_lowercase();
    match lang.as_str() {
        "rust" => Ok(Runner::External(External::Cargo)),
        "typescript" | "javascript" | "ts" | "js" => Ok(Runner::Builtin),
        "python" | "py" => Ok(Runner::External(External::Pytest)),
        "go" => Ok(Runner::External(External::Go)),
        "kotlin" | "kt" => Ok(Runner::External(External::Gradle)),
        "swift" => Ok(Runner::External(External::Swift)),
        "csharp" | "c#" | "dotnet" => Ok(Runner::External(External::Dotnet)),
        other => bail!(
            "no built-in test runner for language `{other}`; \
             declare `[scripts.test]` in moonproof.toml to provide one"
        ),
    }
}

fn run_once(args: &TestArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    let runner = match pick_runner(cfg)? {
        Runner::Builtin => return run_builtin(args, cfg, project_root),
        Runner::External(external) => external,
    };

    if args.coverage {
        return run_coverage(args, &runner, project_root);
    }

    if args.integration {
        return run_integration(args, &runner, project_root);
    }

    let mut cmd = build_runner_cmd(&runner, args, project_root, /*integration=*/ false);
    eprintln!("moonproof test: invoking {}", runner.label());
    let status = cmd.status().with_context(|| format!("spawning {}", runner.label()))?;
    if !status.success() {
        bail!("{} failed (exit {})", runner.label(), status.code().unwrap_or(-1));
    }
    Ok(())
}

fn run_coverage(args: &TestArgs, runner: &External, project_root: &Path) -> Result<()> {
    match runner {
        External::Cargo => {
            let probe = Command::new("cargo")
                .args(["llvm-cov", "--version"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if !probe.map(|s| s.success()).unwrap_or(false) {
                bail!(
                    "--coverage requires `cargo-llvm-cov` on PATH; install with: \
                     cargo install cargo-llvm-cov"
                );
            }
            let mut cmd = Command::new("cargo");
            cmd.current_dir(project_root)
                .arg("llvm-cov")
                .args(["--workspace", "--lcov", "--output-path", "lcov.info"]);
            if let Some(filter) = &args.filter {
                cmd.arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            if !args.passthrough.is_empty() {
                cmd.arg("--").args(&args.passthrough);
            }
            run_status(cmd, "cargo llvm-cov")?;
            println!("coverage report written to lcov.info");
            Ok(())
        }
        External::Pytest => {
            // Requires `pytest-cov`; surface the install hint on
            // missing.
            let probe = Command::new("python")
                .args(["-c", "import pytest_cov"])
                .status();
            if !probe.map(|s| s.success()).unwrap_or(false) {
                bail!(
                    "--coverage requires `pytest-cov` installed; \
                     pip install pytest-cov"
                );
            }
            let mut cmd = Command::new("pytest");
            cmd.current_dir(project_root)
                .args(["--cov", "--cov-report=lcov:lcov.info"]);
            if let Some(filter) = &args.filter {
                cmd.arg("-k").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            run_status(cmd, "pytest --cov")
        }
        External::Go => {
            // `go test -coverprofile=lcov.info` is profile-format,
            // not lcov; surface the limitation but proceed.
            let mut cmd = Command::new("go");
            cmd.current_dir(project_root)
                .args(["test", "-coverprofile=cover.out", "./..."]);
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            run_status(cmd, "go test -coverprofile")?;
            println!(
                "coverage profile written to cover.out (use `go tool cover -html=cover.out` to view)"
            );
            Ok(())
        }
        other => bail!(
            "--coverage is not yet wired for {}; declare \
             `[scripts.test]` to provide a coverage-aware test \
             command instead",
            other.label()
        ),
    }
}

fn run_integration(args: &TestArgs, runner: &External, project_root: &Path) -> Result<()> {
    println!("starting bollard sandbox for `--integration`");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime for sandbox")?;
    let sandbox = rt
        .block_on(moonproof_harness::Sandbox::start_with(SandboxBuilder::new()))
        .context("starting sandbox")?;

    let node_url = sandbox
        .node_rpc_url()
        .unwrap_or_else(|| "ws://127.0.0.1:9944".to_owned());
    // Indexer base URL needs the `/api/v4/graphql` suffix appended —
    // the harness returns the bare host:port, but every consumer
    // (wallet sync, fetch_chain_parameters) expects the full GraphQL
    // endpoint. Mirrors `crates/test::sandbox_network()`.
    let indexer_base = sandbox
        .indexer_http_url()
        .unwrap_or_else(|| "http://127.0.0.1:8088".to_owned());
    let indexer_url = if indexer_base.contains("/api/v") {
        indexer_base
    } else {
        format!("{indexer_base}/api/v4/graphql")
    };
    let proof_url = sandbox
        .proof_server_url()
        .map(str::to_owned)
        .unwrap_or_else(|| "http://127.0.0.1:6300".to_owned());

    let mut cmd = build_runner_cmd(runner, args, project_root, /*integration=*/ true);
    cmd.env("MOONPROOF_NODE_URL", node_url)
        .env("MOONPROOF_INDEXER_URL", indexer_url)
        .env("MOONPROOF_PROOF_SERVER_URL", proof_url);
    eprintln!("moonproof test --integration: invoking {}", runner.label());
    let result = run_status(cmd, runner.label());

    println!("tearing down sandbox");
    let _ = rt.block_on(sandbox.shutdown());
    result
}

fn build_runner_cmd(
    runner: &External,
    args: &TestArgs,
    project_root: &Path,
    integration: bool,
) -> Command {
    match runner {
        External::Shell(script) => {
            // Run the user-supplied script through `sh -c` so any
            // shell features (pipes, env interpolation) work.
            let mut cmd = Command::new("sh");
            cmd.current_dir(project_root)
                .arg("-c")
                .arg(expand_script(script, args, integration));
            apply_fuzz_env(&mut cmd, args);
            cmd
        }
        External::Cargo => {
            let mut cmd = Command::new("cargo");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            let mut after_dash: Vec<String> = Vec::new();
            if integration {
                after_dash.push("--ignored".to_owned());
            }
            after_dash.extend(args.passthrough.iter().cloned());
            if !after_dash.is_empty() {
                cmd.arg("--");
                for a in after_dash {
                    cmd.arg(a);
                }
            }
            cmd
        }
        External::Pytest => {
            let mut cmd = Command::new("pytest");
            cmd.current_dir(project_root);
            if let Some(filter) = &args.filter {
                cmd.arg("-k").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        External::Go => {
            let mut cmd = Command::new("go");
            cmd.current_dir(project_root).args(["test", "./..."]);
            if let Some(filter) = &args.filter {
                cmd.arg("-run").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        External::Gradle => {
            let mut cmd = Command::new("gradle");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg(format!("--tests={filter}"));
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        External::Swift => {
            let mut cmd = Command::new("swift");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        External::Dotnet => {
            let mut cmd = Command::new("dotnet");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
    }
}

fn expand_script(script: &str, args: &TestArgs, integration: bool) -> String {
    // Tiny templating so `[scripts.test]` can opt into integration /
    // filter / fuzz routing without authoring two scripts.
    let filter = args.filter.clone().unwrap_or_default();
    let integration = if integration { "1" } else { "" };
    script
        .replace("$FILTER", &filter)
        .replace("$INTEGRATION", integration)
}

fn apply_fuzz_env(cmd: &mut Command, args: &TestArgs) {
    if let Some(runs) = args.fuzz_runs {
        cmd.env("MOONPROOF_FUZZ_RUNS", runs.to_string());
    }
}

fn run_status(mut cmd: Command, label: &str) -> Result<()> {
    let status = cmd.status().with_context(|| format!("spawning {label}"))?;
    if !status.success() {
        bail!("{label} failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
}

fn run_watch(args: &TestArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    println!("moonproof test --watch: initial pass");
    let _ = run_once(args, cfg, project_root);

    let (tx, rx) = channel();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(ev) => {
                let _ = tx.send(ev);
            }
            Err(e) => eprintln!("watch error: {e}"),
        })?;

    let watched: Vec<PathBuf> = vec![
        project_root.join("src"),
        project_root.join("tests"),
        project_root.join("contracts"),
        project_root.join("managed"),
        project_root.join("Cargo.toml"),
        project_root.join("moonproof.toml"),
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect();

    if watched.is_empty() {
        bail!("nothing to watch — no src/, tests/, contracts/, or zk/ in {}",
              project_root.display());
    }
    for p in &watched {
        watcher
            .watch(p, RecursiveMode::Recursive)
            .with_context(|| format!("watching {}", p.display()))?;
    }
    println!("watching {} path(s); ctrl-c to exit", watched.len());

    let debounce = Duration::from_millis(300);
    while let Ok(ev) = rx.recv() {
        if !is_relevant(&ev) {
            continue;
        }
        let deadline = Instant::now() + debounce;
        while let Some(_extra) = wait_for_event(&rx, deadline) {}
        println!("change detected; re-running");
        if let Err(e) = run_once(args, cfg, project_root) {
            eprintln!("test error: {e:#}");
        }
    }
    Ok(())
}

fn is_relevant(ev: &notify::Event) -> bool {
    matches!(
        ev.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) && ev.paths.iter().any(|p| {
        let s = p.to_string_lossy();
        s.ends_with(".rs")
            || s.ends_with(".compact")
            || s.ends_with("Cargo.toml")
            || s.ends_with("moonproof.toml")
            || s.ends_with("runtime-ir.cbor")
            || s.ends_with("manifest.toml")
    })
}

fn wait_for_event(
    rx: &std::sync::mpsc::Receiver<notify::Event>,
    deadline: Instant,
) -> Option<notify::Event> {
    let now = Instant::now();
    if now >= deadline {
        return None;
    }
    rx.recv_timeout(deadline - now).ok()
}

/// Run the project's TypeScript and JavaScript tests on the runtime's own
/// runner (`bun test`, or vitest under Node) with `moonproof/test` bound,
/// as `[test]` and the command line describe. With `--coverage`, each
/// worker writes its circuit counts and the run reports their sum.
fn run_builtin(args: &TestArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    if args.integration {
        bail!(
            "`--integration` drives an external test command; \
             TypeScript tests choose their chain with `--chain` or `[test] use.chainKind`"
        );
    }
    for (used, flag) in [
        (args.list, "--list"),
        (!args.project.is_empty(), "--project"),
        (args.forbid_only, "--forbid-only"),
    ] {
        if used {
            bail!("{flag} is not offered for TypeScript tests, which run on bun test or vitest");
        }
    }
    let section = &cfg.merged.test;
    let number = |key: &str| section.get(key).and_then(toml::Value::as_integer).and_then(|n| u64::try_from(n).ok());
    let chain = args
        .chain
        .clone()
        .or_else(|| {
            section
                .get("use")
                .and_then(|u| u.get("chainKind"))
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "simulator".to_owned());
    let output_dir = project_root.join(section.get("outputDir").and_then(toml::Value::as_str).unwrap_or("test-results"));
    let coverage_dir = args.coverage.then(|| output_dir.join("coverage-parts"));
    if let Some(dir) = coverage_dir.as_ref().filter(|d| d.exists()) {
        std::fs::remove_dir_all(dir).with_context(|| format!("clearing {}", dir.display()))?;
    }
    let run = crate::js::TestRun {
        // Files named after `--` replace the configured directory.
        paths: if args.passthrough.iter().any(|a| !a.starts_with('-')) {
            Vec::new()
        } else {
            section
                .get("testDir")
                .and_then(toml::Value::as_str)
                .map_or_else(Vec::new, |dir| vec![project_root.join(dir)])
        },
        name_pattern: args.filter.clone(),
        workers: args.workers.or_else(|| number("workers").and_then(|n| u32::try_from(n).ok())),
        retries: args.retries.or_else(|| number("retries").and_then(|n| u32::try_from(n).ok())),
        timeout_ms: number("timeout"),
        shard: args.shard.clone(),
        update_snapshots: args.update_snapshots.is_some(),
        chain,
        wallet: args.wallet.clone(),
        coverage_dir: coverage_dir.clone(),
        passthrough: args
            .reporter
            .iter()
            .map(|r| format!("--reporter={r}"))
            .chain(args.passthrough.iter().cloned())
            .collect(),
    };
    let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
    let status = runtime
        .test(&run)?
        .current_dir(project_root)
        .status()
        .context("starting the test runner")?;
    if let Some(dir) = &coverage_dir {
        report_coverage(dir, &output_dir)?;
    }
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => bail!("tests failed (exit {code})"),
        None => bail!("the test runner was ended by a signal"),
    }
}

/// Print the run's circuit coverage, summed over its workers' files in
/// `parts`, and write it to `coverage.json` in `output_dir` for CI.
fn report_coverage(parts: &Path, output_dir: &Path) -> Result<()> {
    if !parts.is_dir() {
        println!("\nCircuit coverage: no contract was called");
        return Ok(());
    }
    let coverage = moonproof_testkit::Coverage::read_from(parts).context("reading the workers' coverage")?;
    print!("\n{}", coverage.summary());
    let path = output_dir.join("coverage.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&coverage.report())?)
        .with_context(|| format!("writing {}", path.display()))?;
    println!("  written to {}", path.display());
    Ok(())
}
