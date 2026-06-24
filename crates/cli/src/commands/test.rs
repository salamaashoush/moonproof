//! `moonproof test` — language-aware test runner.
//!
//! Dispatches to one of:
//!
//! 1. `[scripts.test]` from `moonproof.toml` (Anchor pattern; runs as
//!    a shell command, fully escape-hatched).
//! 2. The language-default runner picked from `[project] language`
//!    (`cargo test`, `bun test`, `pytest`, …).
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
/// pattern) → language-default (cargo / bun / pytest / …). The
/// `Mode` returned says how to invoke + how `--integration` /
/// `--coverage` adapt for that runner.
#[derive(Debug, Clone)]
enum Runner {
    /// `[scripts.test] = "..."`. Run via the host shell.
    Shell(String),
    /// `cargo test` family (Rust).
    Cargo,
    /// `bun test` (TypeScript / JavaScript).
    Bun,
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

impl Runner {
    fn label(&self) -> &'static str {
        match self {
            Self::Shell(_) => "scripts.test",
            Self::Cargo => "cargo test",
            Self::Bun => "bun test",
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
        return Ok(Runner::Shell(script));
    }
    let lang = cfg
        .merged
        .project
        .as_ref()
        .and_then(|p| p.language.as_deref())
        .unwrap_or("rust")
        .to_lowercase();
    match lang.as_str() {
        "rust" => Ok(Runner::Cargo),
        "typescript" | "javascript" | "ts" | "js" => Ok(Runner::Bun),
        "python" | "py" => Ok(Runner::Pytest),
        "go" => Ok(Runner::Go),
        "kotlin" | "kt" => Ok(Runner::Gradle),
        "swift" => Ok(Runner::Swift),
        "csharp" | "c#" | "dotnet" => Ok(Runner::Dotnet),
        other => bail!(
            "no built-in test runner for language `{other}`; \
             declare `[scripts.test]` in moonproof.toml to provide one"
        ),
    }
}

fn run_once(args: &TestArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    let runner = pick_runner(cfg)?;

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

fn run_coverage(args: &TestArgs, runner: &Runner, project_root: &Path) -> Result<()> {
    match runner {
        Runner::Cargo => {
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
        Runner::Bun => {
            // bun supports `bun test --coverage` natively (v1.1+).
            let mut cmd = Command::new("bun");
            cmd.current_dir(project_root).args(["test", "--coverage"]);
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            run_status(cmd, "bun test --coverage")
        }
        Runner::Pytest => {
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
        Runner::Go => {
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

fn run_integration(args: &TestArgs, runner: &Runner, project_root: &Path) -> Result<()> {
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
    runner: &Runner,
    args: &TestArgs,
    project_root: &Path,
    integration: bool,
) -> Command {
    match runner {
        Runner::Shell(script) => {
            // Run the user-supplied script through `sh -c` so any
            // shell features (pipes, env interpolation) work.
            let mut cmd = Command::new("sh");
            cmd.current_dir(project_root)
                .arg("-c")
                .arg(expand_script(script, args, integration));
            apply_fuzz_env(&mut cmd, args);
            cmd
        }
        Runner::Cargo => {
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
        Runner::Bun => {
            let mut cmd = Command::new("bun");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        Runner::Pytest => {
            let mut cmd = Command::new("pytest");
            cmd.current_dir(project_root);
            if let Some(filter) = &args.filter {
                cmd.arg("-k").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        Runner::Go => {
            let mut cmd = Command::new("go");
            cmd.current_dir(project_root).args(["test", "./..."]);
            if let Some(filter) = &args.filter {
                cmd.arg("-run").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        Runner::Gradle => {
            let mut cmd = Command::new("gradle");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg(format!("--tests={filter}"));
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        Runner::Swift => {
            let mut cmd = Command::new("swift");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            apply_fuzz_env(&mut cmd, args);
            cmd.args(&args.passthrough);
            cmd
        }
        Runner::Dotnet => {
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

