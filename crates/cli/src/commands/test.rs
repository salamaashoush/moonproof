//! `moonproof test` — language-aware test runner.
//!
//! Dispatches to one of:
//!
//! 1. `[scripts.test]` from `moonproof.toml` (runs via the host shell,
//!    full escape hatch).
//! 2. The language-default runner picked from `[project] language`:
//!    - TypeScript / JavaScript: Bun (`bun test`) or Node (`vitest`)
//!      with `moonproof/test` bound.
//!    - Rust: `cargo test`
//!    - Python: `pytest` (or `python3 -m pytest` / `unittest`)
//!    - Go: `go test ./...`
//!    - Kotlin / Java: `gradle test`
//!    - Swift: `swift test`
//!    - C# / .NET: `dotnet test`
//!    - Ruby: `rspec` (if `spec/` exists) or `ruby` Minitest runner
//!
//! Every runner receives the same environment contract:
//! `MOONPROOF_PROJECT_ROOT`, `MOONPROOF_CHAIN`, `MOONPROOF_WALLET`,
//! `MOONPROOF_FUZZ_RUNS`, and (with `--coverage`) `MOONPROOF_COVERAGE_OUT`
//! so circuit coverage is collected and reported identically across all
//! supported languages. `--integration` spins the bollard sandbox and
//! exports `MOONPROOF_{NODE,INDEXER,PROOF_SERVER}_URL`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use moonproof_harness::SandboxBuilder;
use notify::{EventKind, RecursiveMode, Watcher};

use crate::cli::{BuildArgs, CoverageFormat, PrivacyAuditArg, TestArgs};
use crate::commands::build;
use crate::config::resolver::{resolve, ResolvedConfig};
use crate::output;

pub fn run(args: &TestArgs, verbose: u8) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    if !args.no_build {
        // Preflight: ensure compactc has run + codegen output is
        // current. `cargo test` triggers its own `cargo build` step
        // anyway, so skip the trailing cargo build here.
        output::edim("moonproof test: preflight build");
        build::run(&BuildArgs {
            contract: None,
            no_codegen: false,
            no_cargo: true,
            skip_zk: args.skip_zk,
        })
        .context("preflight `moonproof build` failed")?;
    }

    if args.watch {
        return run_watch(args, &cfg, &project_root, verbose);
    }
    run_once(args, &cfg, &project_root, verbose)
}

/// Resolve the `MOONPROOF_TRACE` env value from `--trace` and global `-v`
/// verbosity (`-vv` → `calls`, `-vvv` or `--trace` → `full`).
fn effective_trace_env(args: &TestArgs, verbose: u8) -> Option<&'static str> {
    if args.trace || verbose >= 3 {
        Some("full")
    } else if verbose == 2 {
        Some("calls")
    } else {
        None
    }
}

/// Resolve the active privacy-audit mode from CLI `--privacy-audit` or
/// `[test] privacy_audit` in `moonproof.toml`.
fn resolved_privacy_audit(args: &TestArgs, cfg: &ResolvedConfig) -> Option<PrivacyAuditArg> {
    if let Some(flag) = args.privacy_audit {
        return Some(flag);
    }
    match cfg
        .merged
        .test
        .privacy_audit
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("fail") => Some(PrivacyAuditArg::Fail),
        Some("report") => Some(PrivacyAuditArg::Report),
        _ => None,
    }
}

/// Comma-separated `[audit] allow` patterns forwarded as `MOONPROOF_AUDIT_ALLOW`.
fn effective_audit_allow_env(cfg: &ResolvedConfig) -> Option<String> {
    let allow = &cfg.merged.audit.as_ref()?.allow;
    if allow.is_empty() {
        None
    } else {
        Some(allow.join(","))
    }
}

/// Per-language test runner. Order: `[scripts.test]` override → language
/// default (Bun/Node for TS/JS, native test runner for all other languages).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Runner {
    /// TypeScript / JavaScript runner (`bun test` or `vitest`) with
    /// `moonproof/test` bound.
    Builtin,
    External(External),
}

/// A test command moonproof runs as a child process; how `--integration`
/// and `--coverage` adapt depends on which.
#[derive(Debug, Clone, PartialEq, Eq)]
enum External {
    /// `[scripts.test] = "..."`. Run via the host shell.
    Shell(String),
    /// `cargo test` family (Rust).
    Cargo,
    /// `pytest` (Python).
    Pytest,
    /// `go test ./...` (Go).
    Go,
    /// `gradle test` (Kotlin / Java).
    Gradle,
    /// `swift test` (Swift).
    Swift,
    /// `dotnet test` (.NET / C#).
    Dotnet,
    /// `rspec` or `ruby` Minitest (Ruby).
    Ruby,
    /// `flutter test` or `dart test` (Dart / Flutter).
    Dart,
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
            Self::Ruby => "ruby test",
            Self::Dart => "dart test",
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
        "rust" | "rs" => Ok(Runner::External(External::Cargo)),
        "typescript" | "javascript" | "ts" | "js" => Ok(Runner::Builtin),
        "python" | "py" => Ok(Runner::External(External::Pytest)),
        "go" | "golang" => Ok(Runner::External(External::Go)),
        "kotlin" | "kt" | "java" => Ok(Runner::External(External::Gradle)),
        "swift" => Ok(Runner::External(External::Swift)),
        "csharp" | "c#" | "cs" | "dotnet" => Ok(Runner::External(External::Dotnet)),
        "ruby" | "rb" => Ok(Runner::External(External::Ruby)),
        "dart" | "flutter" => Ok(Runner::External(External::Dart)),
        other => bail!(
            "no built-in test runner for language `{other}`; \
             declare `[scripts.test]` in moonproof.toml to provide one"
        ),
    }
}

fn resolved_chain(args: &TestArgs, cfg: &ResolvedConfig) -> String {
    args.chain
        .clone()
        .or_else(|| cfg.merged.test.effective_chain().map(str::to_owned))
        .unwrap_or_else(|| "simulator".to_owned())
}

fn output_dir(cfg: &ResolvedConfig, project_root: &Path) -> PathBuf {
    project_root.join(
        cfg.merged
            .test
            .output_dir
            .as_deref()
            .unwrap_or("test-results"),
    )
}

fn prepare_parts_dir(output_dir: &Path, name: &str) -> Result<PathBuf> {
    let dir = output_dir.join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("clearing {}", dir.display()))?;
    }
    Ok(dir)
}

fn prepare_coverage_dir(output_dir: &Path) -> Result<PathBuf> {
    prepare_parts_dir(output_dir, "coverage-parts")
}

fn prepare_audit_dir(output_dir: &Path) -> Result<PathBuf> {
    prepare_parts_dir(output_dir, "audit-parts")
}

fn run_once(args: &TestArgs, cfg: &ResolvedConfig, project_root: &Path, verbose: u8) -> Result<()> {
    let runner = match pick_runner(cfg)? {
        Runner::Builtin => return run_builtin(args, cfg, project_root, verbose),
        Runner::External(external) => external,
    };

    let out_dir = output_dir(cfg, project_root);
    let privacy_mode = resolved_privacy_audit(args, cfg);
    let audit_dir = if privacy_mode.is_some() {
        Some(prepare_audit_dir(&out_dir)?)
    } else {
        None
    };

    let status_res = if args.coverage {
        run_coverage(
            args,
            &runner,
            cfg,
            project_root,
            &out_dir,
            audit_dir.as_deref(),
            verbose,
        )
    } else if args.integration {
        run_integration(
            args,
            &runner,
            cfg,
            project_root,
            audit_dir.as_deref(),
            verbose,
        )
    } else {
        let (cmd, label) = build_runner_cmd(
            &runner,
            args,
            cfg,
            project_root,
            /*integration=*/ false,
            None,
            audit_dir.as_deref(),
            verbose,
        );
        eprintln!(
            "{}",
            output::style::dim(&format!("moonproof test: invoking {label}"))
        );
        run_status(cmd, label)
    };

    let audit_res = if let Some(dir) = &audit_dir {
        report_privacy_audit(dir, &out_dir, privacy_mode)
    } else {
        Ok(())
    };
    status_res?;
    audit_res
}

fn run_coverage(
    args: &TestArgs,
    runner: &External,
    cfg: &ResolvedConfig,
    project_root: &Path,
    out_dir: &Path,
    audit_dir: Option<&Path>,
    verbose: u8,
) -> Result<()> {
    let cov_dir = prepare_coverage_dir(out_dir)?;

    let status_res = match runner {
        External::Cargo => {
            run_coverage_cargo(args, cfg, project_root, &cov_dir, audit_dir, verbose)
        }
        External::Pytest => {
            run_coverage_pytest(args, cfg, project_root, &cov_dir, audit_dir, verbose)
        }
        External::Go => {
            let mut cmd = Command::new("go");
            cmd.current_dir(project_root).args([
                "test",
                "-count=1",
                "-coverprofile=cover.out",
                "./...",
            ]);
            if let Some(filter) = &args.filter {
                cmd.arg("-run").arg(filter);
            }
            apply_common_env(
                &mut cmd,
                args,
                cfg,
                project_root,
                Some(&cov_dir),
                audit_dir,
                verbose,
            );
            cmd.args(&args.passthrough);
            let res = run_status(cmd, "go test -coverprofile");
            if res.is_ok() {
                println!(
                    "coverage profile written to cover.out (use `go tool cover -html=cover.out` to view)"
                );
            }
            res
        }
        // Kotlin, Swift, C#, Ruby, and custom shell scripts all receive
        // `MOONPROOF_COVERAGE_OUT` and feed unified circuit coverage.
        External::Gradle
        | External::Swift
        | External::Dotnet
        | External::Ruby
        | External::Dart
        | External::Shell(_) => {
            let (cmd, label) = build_runner_cmd(
                runner,
                args,
                cfg,
                project_root,
                false,
                Some(&cov_dir),
                audit_dir,
                verbose,
            );
            eprintln!(
                "{}",
                output::style::dim(&format!("moonproof test --coverage: invoking {label}"))
            );
            run_status(cmd, label)
        }
    };

    let min_pct = args.coverage_min.or(cfg.merged.test.coverage_min);
    let cov_res = if cov_dir.is_dir() {
        report_coverage(&cov_dir, out_dir, args.coverage_format, min_pct)
    } else {
        Ok(())
    };
    status_res?;
    cov_res
}

fn run_coverage_cargo(
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    cov_dir: &Path,
    audit_dir: Option<&Path>,
    verbose: u8,
) -> Result<()> {
    let has_llvm_cov = Command::new("cargo")
        .args(["llvm-cov", "--version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_llvm_cov {
        output::hint(
            "cargo-llvm-cov not installed; collecting circuit coverage only \
             (install with `cargo install cargo-llvm-cov` for Rust line coverage)",
        );
        let (cmd, label) = build_runner_cmd(
            &External::Cargo,
            args,
            cfg,
            project_root,
            false,
            Some(cov_dir),
            audit_dir,
            verbose,
        );
        return run_status(cmd, label);
    }
    let mut cmd = Command::new("cargo");
    cmd.current_dir(project_root).arg("llvm-cov").args([
        "--workspace",
        "--lcov",
        "--output-path",
        "lcov.info",
    ]);
    if let Some(filter) = &args.filter {
        cmd.arg(filter);
    }
    apply_common_env(
        &mut cmd,
        args,
        cfg,
        project_root,
        Some(cov_dir),
        audit_dir,
        verbose,
    );
    if !args.passthrough.is_empty() {
        cmd.arg("--").args(&args.passthrough);
    }
    let res = run_status(cmd, "cargo llvm-cov");
    if res.is_ok() {
        println!("coverage report written to lcov.info");
    }
    res
}

fn run_coverage_pytest(
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    cov_dir: &Path,
    audit_dir: Option<&Path>,
    verbose: u8,
) -> Result<()> {
    let has_pytest_cov = Command::new(python_binary())
        .args(["-c", "import pytest_cov"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_pytest_cov {
        output::hint(
            "pytest-cov not installed; collecting circuit coverage only \
             (install with `pip install pytest-cov` for Python line coverage)",
        );
        let (cmd, label) = build_runner_cmd(
            &External::Pytest,
            args,
            cfg,
            project_root,
            false,
            Some(cov_dir),
            audit_dir,
            verbose,
        );
        eprintln!(
            "{}",
            output::style::dim(&format!("moonproof test --coverage: invoking {label}"))
        );
        return run_status(cmd, label);
    }
    let mut cmd = pytest_command(project_root);
    cmd.args(["--cov", "--cov-report=lcov:lcov.info"]);
    if let Some(filter) = &args.filter {
        cmd.arg("-k").arg(filter);
    }
    apply_common_env(
        &mut cmd,
        args,
        cfg,
        project_root,
        Some(cov_dir),
        audit_dir,
        verbose,
    );
    cmd.args(&args.passthrough);
    let res = run_status(cmd, "pytest --cov");
    if res.is_ok() {
        println!("coverage report written to lcov.info");
    }
    res
}

fn run_integration(
    args: &TestArgs,
    runner: &External,
    cfg: &ResolvedConfig,
    project_root: &Path,
    audit_dir: Option<&Path>,
    verbose: u8,
) -> Result<()> {
    eprintln!(
        "{}",
        output::style::dim("starting bollard sandbox for `--integration`")
    );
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
        .map_or_else(|| "http://127.0.0.1:6300".to_owned(), str::to_owned);

    let (mut cmd, label) = build_runner_cmd(
        runner,
        args,
        cfg,
        project_root,
        /*integration=*/ true,
        None,
        audit_dir,
        verbose,
    );
    cmd.env("MOONPROOF_NODE_URL", node_url)
        .env("MOONPROOF_INDEXER_URL", indexer_url)
        .env("MOONPROOF_PROOF_SERVER_URL", proof_url);
    eprintln!(
        "{}",
        output::style::dim(&format!("moonproof test --integration: invoking {label}"))
    );
    let result = run_status(cmd, label);

    eprintln!("{}", output::style::dim("tearing down sandbox"));
    let _ = rt.block_on(sandbox.shutdown());
    result
}

fn python_binary() -> &'static str {
    if has_program("python3") {
        "python3"
    } else {
        "python"
    }
}

fn has_program(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn pytest_command(project_root: &Path) -> Command {
    let mut cmd = if has_program("pytest") {
        Command::new("pytest")
    } else {
        let mut c = Command::new(python_binary());
        c.args(["-m", "pytest"]);
        c
    };
    cmd.current_dir(project_root);
    cmd
}

fn build_ruby_cmd(args: &TestArgs, project_root: &Path) -> Command {
    let use_bundle = project_root.join("Gemfile.lock").is_file() && has_program("bundle");
    let has_rspec = project_root.join("spec").is_dir() && (use_bundle || has_program("rspec"));

    let mut cmd = if has_rspec {
        let mut c = if use_bundle {
            let mut b = Command::new("bundle");
            b.args(["exec", "rspec"]);
            b
        } else {
            Command::new("rspec")
        };
        if let Some(filter) = &args.filter {
            c.arg("-e").arg(filter);
        }
        c.args(&args.passthrough);
        c
    } else {
        let mut c = if use_bundle {
            let mut b = Command::new("bundle");
            b.args(["exec", "ruby"]);
            b
        } else {
            Command::new("ruby")
        };
        c.args([
            "-Ilib",
            "-Itest",
            "-Itests",
            "-e",
            "files = Dir.glob('{test,tests}/**/{test_*,*_test}.rb').sort; \
             abort('no Ruby test files found under test/ or tests/') if files.empty?; \
             files.each { |f| require File.expand_path(f) }",
        ]);
        if args.filter.is_some() || !args.passthrough.is_empty() {
            c.arg("--");
            if let Some(filter) = &args.filter {
                c.arg("-n").arg(format!("/{filter}/"));
            }
            c.args(&args.passthrough);
        }
        c
    };
    cmd.current_dir(project_root);
    cmd
}

fn build_dotnet_cmd(args: &TestArgs, project_root: &Path) -> Command {
    let mut cmd = Command::new("dotnet");
    cmd.current_dir(project_root).arg("test");
    let has_sln = std::fs::read_dir(project_root).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("sln") || ext.eq_ignore_ascii_case("slnx")
                })
        })
    });
    if !has_sln && project_root.join("tests").is_dir() {
        cmd.arg("tests");
    }
    if let Some(filter) = &args.filter {
        cmd.arg("--filter").arg(filter);
    }
    cmd.args(&args.passthrough);
    cmd
}

fn build_dart_cmd(args: &TestArgs, project_root: &Path) -> Command {
    let is_flutter = std::fs::read_to_string(project_root.join("pubspec.yaml"))
        .is_ok_and(|s| s.contains("sdk: flutter"));
    let mut cmd = if is_flutter && has_program("flutter") {
        Command::new("flutter")
    } else {
        Command::new("dart")
    };
    cmd.current_dir(project_root).arg("test");
    if let Some(filter) = &args.filter {
        cmd.args(["--name", filter]);
    }
    cmd.args(&args.passthrough);
    cmd
}

fn build_cargo_cmd(args: &TestArgs, project_root: &Path, integration: bool) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(project_root).arg("test");

    let (cargo_args, mut harness_args) = split_cargo_passthrough(&args.passthrough);
    cmd.args(&cargo_args);
    if let Some(filter) = &args.filter {
        cmd.arg(filter);
    }
    if integration
        && !harness_args
            .iter()
            .any(|a| a == "--ignored" || a == "--include-ignored")
    {
        harness_args.insert(0, "--ignored".to_owned());
    }
    if !harness_args.is_empty() {
        cmd.arg("--").args(&harness_args);
    }
    cmd
}

/// Partition `moonproof test -- <passthrough>` arguments for `cargo test`:
/// - If `<passthrough>` contains a literal `--`, everything before it goes to
///   `cargo test` and everything after it goes to the test harness binary.
/// - Otherwise, known Cargo flags (`-p`/`--package`, `--test`, `--lib`,
///   `--workspace`, `--features`, `--release`, etc.) go before `--`, and
///   remaining flags (e.g. `--nocapture`, `--test-threads`) go after `--`.
fn split_cargo_passthrough(passthrough: &[String]) -> (Vec<String>, Vec<String>) {
    const TAKES_VALUE: &[&str] = &[
        "-p",
        "--package",
        "--test",
        "--bin",
        "--example",
        "--bench",
        "--features",
        "-F",
        "--profile",
        "--target",
        "--manifest-path",
        "-j",
        "--jobs",
    ];
    const BOOLEAN_FLAGS: &[&str] = &[
        "--lib",
        "--bins",
        "--examples",
        "--tests",
        "--benches",
        "--all-targets",
        "--doc",
        "--workspace",
        "--all",
        "--no-run",
        "--no-fail-fast",
        "--no-default-features",
        "--all-features",
        "--release",
        "--offline",
        "--locked",
        "--frozen",
        "--quiet",
        "-q",
        "--verbose",
        "-v",
    ];

    if let Some(sep) = passthrough.iter().position(|a| a == "--") {
        return (passthrough[..sep].to_vec(), passthrough[sep + 1..].to_vec());
    }

    let mut cargo_args = Vec::new();
    let mut harness_args = Vec::new();
    let mut i = 0;
    while i < passthrough.len() {
        let arg = &passthrough[i];
        if TAKES_VALUE.contains(&arg.as_str()) {
            cargo_args.push(arg.clone());
            if let Some(val) = passthrough.get(i + 1) {
                cargo_args.push(val.clone());
                i += 2;
                continue;
            }
        } else if TAKES_VALUE
            .iter()
            .any(|flag| arg.starts_with(&format!("{flag}=")))
            || BOOLEAN_FLAGS.contains(&arg.as_str())
        {
            cargo_args.push(arg.clone());
        } else {
            harness_args.push(arg.clone());
        }
        i += 1;
    }
    (cargo_args, harness_args)
}

fn has_pytest() -> bool {
    has_program("pytest")
        || Command::new(python_binary())
            .args(["-c", "import pytest"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

fn build_python_cmd(
    args: &TestArgs,
    project_root: &Path,
    use_pytest: bool,
) -> (Command, &'static str) {
    if use_pytest {
        let mut cmd = pytest_command(project_root);
        if let Some(filter) = &args.filter {
            cmd.arg("-k").arg(filter);
        }
        cmd.args(&args.passthrough);
        (cmd, "pytest")
    } else {
        let mut cmd = Command::new(python_binary());
        cmd.current_dir(project_root)
            .args(["-m", "unittest", "discover", "-s", "tests", "-v"]);
        if let Some(filter) = &args.filter {
            cmd.arg("-k").arg(filter);
        }
        cmd.args(&args.passthrough);
        (cmd, "unittest")
    }
}

#[allow(clippy::too_many_arguments)]
fn build_runner_cmd(
    runner: &External,
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    integration: bool,
    coverage_dir: Option<&Path>,
    audit_dir: Option<&Path>,
    verbose: u8,
) -> (Command, &'static str) {
    let (mut cmd, label) = match runner {
        External::Shell(script) => {
            // Run the user-supplied script through `sh -c` so any
            // shell features (pipes, env interpolation) work.
            let mut cmd = Command::new("sh");
            cmd.current_dir(project_root)
                .arg("-c")
                .arg(expand_script(script, args, integration));
            (cmd, runner.label())
        }
        External::Cargo => (
            build_cargo_cmd(args, project_root, integration),
            runner.label(),
        ),
        External::Pytest => {
            // Prefer pytest when installed; fall back to Python's stdlib
            // `unittest discover` so a fresh Python checkout works without
            // extra global dev-dependencies.
            build_python_cmd(args, project_root, has_pytest())
        }
        External::Go => {
            let mut cmd = Command::new("go");
            // `-count=1` disables Go's test cache so coverage and
            // dynamic privacy-audit outputs are always written.
            cmd.current_dir(project_root)
                .args(["test", "-count=1", "./..."]);
            if let Some(filter) = &args.filter {
                cmd.arg("-run").arg(filter);
            }
            cmd.args(&args.passthrough);
            (cmd, runner.label())
        }
        External::Gradle => {
            let mut cmd = if project_root.join("gradlew").is_file() {
                Command::new(project_root.join("gradlew"))
            } else {
                Command::new("gradle")
            };
            // `--rerun-tasks` prevents Gradle from skipping `:test` as
            // UP-TO-DATE when collecting coverage or privacy-audit data.
            cmd.current_dir(project_root)
                .args(["--rerun-tasks", "test"]);
            if let Some(filter) = &args.filter {
                cmd.arg(format!("--tests={filter}"));
            }
            cmd.args(&args.passthrough);
            (cmd, runner.label())
        }
        External::Swift => {
            let mut cmd = Command::new("swift");
            cmd.current_dir(project_root).arg("test");
            if let Some(filter) = &args.filter {
                cmd.arg("--filter").arg(filter);
            }
            cmd.args(&args.passthrough);
            (cmd, runner.label())
        }
        External::Dotnet => (build_dotnet_cmd(args, project_root), runner.label()),
        External::Ruby => (build_ruby_cmd(args, project_root), runner.label()),
        External::Dart => (build_dart_cmd(args, project_root), runner.label()),
    };
    apply_common_env(
        &mut cmd,
        args,
        cfg,
        project_root,
        coverage_dir,
        audit_dir,
        verbose,
    );
    (cmd, label)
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

#[allow(clippy::too_many_arguments)]
fn apply_common_env(
    cmd: &mut Command,
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    coverage_dir: Option<&Path>,
    audit_dir: Option<&Path>,
    verbose: u8,
) {
    cmd.env("MOONPROOF_PROJECT_ROOT", project_root);
    let chain = resolved_chain(args, cfg);
    cmd.env("MOONPROOF_CHAIN", &chain);
    if chain != "simulator" {
        cmd.env("MOONPROOF_NETWORK", &chain);
    }
    if let Some(wallet) = &args.wallet {
        cmd.env("MOONPROOF_WALLET", wallet);
    }
    if let Some(runs) = args.fuzz_runs {
        cmd.env("MOONPROOF_FUZZ_RUNS", runs.to_string());
    }
    if let Some(dir) = coverage_dir {
        cmd.env("MOONPROOF_COVERAGE_OUT", dir);
    }
    if let Some(trace) = effective_trace_env(args, verbose) {
        cmd.env("MOONPROOF_TRACE", trace);
    }
    if let Some(audit) = resolved_privacy_audit(args, cfg).map(PrivacyAuditArg::as_env_str) {
        cmd.env("MOONPROOF_PRIVACY_AUDIT", audit);
    }
    if let Some(dir) = audit_dir {
        cmd.env("MOONPROOF_AUDIT_OUT", dir);
    }
    if let Some(allow) = effective_audit_allow_env(cfg) {
        cmd.env("MOONPROOF_AUDIT_ALLOW", allow);
    }
}

fn run_status(mut cmd: Command, label: &str) -> Result<()> {
    let status = cmd.status().with_context(|| format!("spawning {label}"))?;
    if !status.success() {
        bail!("{label} failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
}

fn run_watch(
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    verbose: u8,
) -> Result<()> {
    eprintln!(
        "{}",
        output::style::dim("moonproof test --watch: initial pass")
    );
    let _ = run_once(args, cfg, project_root, verbose);

    let (tx, rx) = channel();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(ev) => {
                let _ = tx.send(ev);
            }
            Err(e) => eprintln!("watch error: {e}"),
        })?;

    let watch_paths: Vec<PathBuf> = vec![
        project_root.join("src"),
        project_root.join("tests"),
        project_root.join("test"),
        project_root.join("spec"),
        project_root.join("Sources"),
        project_root.join("Tests"),
        project_root.join("scripts"),
        project_root.join("contracts"),
        project_root.join("managed"),
        project_root.join("Cargo.toml"),
        project_root.join("moonproof.toml"),
        project_root.join("go.mod"),
        project_root.join("pyproject.toml"),
        project_root.join("build.gradle.kts"),
        project_root.join("Package.swift"),
        project_root.join("Gemfile"),
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect();

    if watch_paths.is_empty() {
        bail!(
            "nothing to watch — no source, test, or contract directories found in {}",
            project_root.display()
        );
    }
    for p in &watch_paths {
        watcher
            .watch(p, RecursiveMode::Recursive)
            .with_context(|| format!("watching {}", p.display()))?;
    }
    println!("watching {} path(s); ctrl-c to exit", watch_paths.len());

    let debounce = Duration::from_millis(300);
    while let Ok(ev) = rx.recv() {
        if !is_relevant(&ev) {
            continue;
        }
        let deadline = Instant::now() + debounce;
        while let Some(_extra) = wait_for_event(&rx, deadline) {}
        eprintln!("{}", output::style::dim("change detected; re-running"));
        if let Err(e) = run_once(args, cfg, project_root, verbose) {
            eprintln!("test error: {e:#}");
        }
    }
    Ok(())
}

fn is_relevant(ev: &notify::Event) -> bool {
    const EXTENSIONS: &[&str] = &[
        ".rs", ".ts", ".tsx", ".js", ".mjs", ".py", ".go", ".kt", ".java", ".swift", ".cs", ".rb",
        ".compact",
    ];
    const FILES: &[&str] = &[
        "Cargo.toml",
        "moonproof.toml",
        "contract.mpir",
        "manifest.toml",
    ];
    matches!(
        ev.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) && ev.paths.iter().any(|p| {
        let s = p.to_string_lossy();
        EXTENSIONS.iter().any(|ext| s.ends_with(ext)) || FILES.iter().any(|f| s.ends_with(f))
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
fn run_builtin(
    args: &TestArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    verbose: u8,
) -> Result<()> {
    if args.integration {
        bail!(
            "`--integration` drives an external test command; \
             TypeScript tests choose their chain with `--chain` or `[test] chain`"
        );
    }
    let section = &cfg.merged.test;
    let chain = resolved_chain(args, cfg);
    let out_dir = output_dir(cfg, project_root);
    let coverage_dir = if args.coverage {
        Some(prepare_coverage_dir(&out_dir)?)
    } else {
        None
    };
    let privacy_mode = resolved_privacy_audit(args, cfg);
    let audit_dir = if privacy_mode.is_some() {
        Some(prepare_audit_dir(&out_dir)?)
    } else {
        None
    };
    let run = crate::js::TestRun {
        // Files named after `--` replace the configured directory.
        paths: if args.passthrough.iter().any(|a| !a.starts_with('-')) {
            Vec::new()
        } else {
            section
                .dir
                .as_deref()
                .map_or_else(Vec::new, |dir| vec![project_root.join(dir)])
        },
        name_pattern: args.filter.clone(),
        workers: args.workers.or(section.workers),
        retries: args.retries.or(section.retries),
        timeout_ms: section.timeout,
        shard: args.shard.clone(),
        update_snapshots: args.update_snapshots,
        chain,
        wallet: args.wallet.clone(),
        coverage_dir: coverage_dir.clone(),
        trace: effective_trace_env(args, verbose).map(str::to_owned),
        privacy_audit: privacy_mode.map(|m| m.as_env_str().to_owned()),
        audit_dir: audit_dir.clone(),
        audit_allow: effective_audit_allow_env(cfg),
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
    let min_pct = args.coverage_min.or(section.coverage_min);
    let cov_res = if let Some(dir) = &coverage_dir {
        report_coverage(dir, &out_dir, args.coverage_format, min_pct)
    } else {
        Ok(())
    };
    let audit_res = if let Some(dir) = &audit_dir {
        report_privacy_audit(dir, &out_dir, privacy_mode)
    } else {
        Ok(())
    };
    match status.code() {
        Some(0) => {
            cov_res?;
            audit_res
        }
        Some(code) => bail!("tests failed (exit {code})"),
        None => bail!("the test runner was ended by a signal"),
    }
}

/// Print the run's circuit / deep IR coverage, summed over its workers' files
/// in `parts`, write `coverage.json` (and `lcov.info` when requested) into
/// `output_dir`, and enforce `--coverage-min` when set.
fn report_coverage(
    parts: &Path,
    output_dir: &Path,
    format: CoverageFormat,
    min_pct: Option<f64>,
) -> Result<()> {
    if !parts.is_dir() {
        println!();
        output::hint("Circuit coverage: no contract was called");
        if let Some(min) = min_pct {
            if min > 0.0 {
                bail!("coverage gate failed: 0.0% < required minimum {min:.1}%");
            }
        }
        return Ok(());
    }
    let coverage =
        moonproof_testkit::Coverage::read_from(parts).context("reading the workers' coverage")?;
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("creating {}", output_dir.display()))?;

    let json_path = output_dir.join("coverage.json");
    let json_payload = serde_json::to_vec_pretty(&coverage.to_json())?;
    std::fs::write(&json_path, &json_payload)
        .with_context(|| format!("writing {}", json_path.display()))?;

    match format {
        CoverageFormat::Table => {
            println!();
            print!("{}", output::colorize_coverage_summary(&coverage.summary()));
            output::hint(&format!("written to {}", json_path.display()));
        }
        CoverageFormat::Json => {
            println!("{}", String::from_utf8_lossy(&json_payload));
        }
        CoverageFormat::Lcov => {
            let lcov = coverage.to_lcov();
            let lcov_path = output_dir.join("lcov.info");
            std::fs::write(&lcov_path, &lcov)
                .with_context(|| format!("writing {}", lcov_path.display()))?;
            println!();
            print!("{}", output::colorize_coverage_summary(&coverage.summary()));
            output::hint(&format!(
                "written to {} and {}",
                json_path.display(),
                lcov_path.display()
            ));
        }
    }

    if let Some(min) = min_pct {
        let actual = coverage.circuit_pct();
        if actual + f64::EPSILON < min {
            bail!(
                "coverage gate failed: exported circuit coverage {actual:.1}% is below `--coverage-min {min:.1}%`"
            );
        }
    }
    Ok(())
}

/// Aggregate dynamic privacy audit reports written by worker processes into
/// `parts`, write `privacy-audit.json` in `output_dir`, and fail if mode is
/// `Fail` with non-zero findings.
fn report_privacy_audit(
    parts: &Path,
    output_dir: &Path,
    mode: Option<PrivacyAuditArg>,
) -> Result<()> {
    if !parts.is_dir() {
        return Ok(());
    }
    let audit = moonproof_testkit::PrivacyAudit::read_from(parts)
        .context("reading the workers' privacy audit reports")?;
    let report = audit.report();
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("creating {}", output_dir.display()))?;
    let path = output_dir.join("privacy-audit.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&report)?)
        .with_context(|| format!("writing {}", path.display()))?;
    println!();
    print!("{}", output::colorize_audit_human(&audit.summary()));
    output::hint(&format!("written to {}", path.display()));
    if mode == Some(PrivacyAuditArg::Fail) && !report.findings.is_empty() {
        bail!(
            "privacy audit failed: {} witness exposure(s) detected in public transcripts",
            report.findings.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::{Config, ProjectSection};

    fn config_for(lang: &str) -> ResolvedConfig {
        let merged = Config {
            project: Some(ProjectSection {
                name: Some("demo".into()),
                language: Some(lang.into()),
            }),
            ..Config::default()
        };
        ResolvedConfig {
            merged,
            project_path: None,
            user_path: PathBuf::from("/tmp/config.toml"),
            project_layer: None,
            user_layer: None,
        }
    }

    #[test]
    fn picks_native_runner_for_all_eight_languages() {
        assert_eq!(
            pick_runner(&config_for("rust")).unwrap(),
            Runner::External(External::Cargo)
        );
        assert_eq!(
            pick_runner(&config_for("typescript")).unwrap(),
            Runner::Builtin
        );
        assert_eq!(
            pick_runner(&config_for("python")).unwrap(),
            Runner::External(External::Pytest)
        );
        assert_eq!(
            pick_runner(&config_for("go")).unwrap(),
            Runner::External(External::Go)
        );
        assert_eq!(
            pick_runner(&config_for("kotlin")).unwrap(),
            Runner::External(External::Gradle)
        );
        assert_eq!(
            pick_runner(&config_for("swift")).unwrap(),
            Runner::External(External::Swift)
        );
        assert_eq!(
            pick_runner(&config_for("csharp")).unwrap(),
            Runner::External(External::Dotnet)
        );
        assert_eq!(
            pick_runner(&config_for("ruby")).unwrap(),
            Runner::External(External::Ruby)
        );
    }

    #[test]
    fn scripts_test_overrides_language_default() {
        let mut cfg = config_for("python");
        cfg.merged
            .scripts
            .insert("test".into(), "custom-runner".into());
        assert_eq!(
            pick_runner(&cfg).unwrap(),
            Runner::External(External::Shell("custom-runner".into()))
        );
    }

    #[test]
    fn split_cargo_passthrough_separates_cargo_and_harness_flags() {
        let s = |xs: &[&str]| xs.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            split_cargo_passthrough(&s(&["-p", "owl-midnight", "--nocapture"])),
            (s(&["-p", "owl-midnight"]), s(&["--nocapture"]))
        );
        assert_eq!(
            split_cargo_passthrough(&s(&["--package=owl-midnight", "--lib"])),
            (s(&["--package=owl-midnight", "--lib"]), s(&[]))
        );
        assert_eq!(
            split_cargo_passthrough(&s(&["-p", "foo", "--", "--test-threads=1"])),
            (s(&["-p", "foo"]), s(&["--test-threads=1"]))
        );
        assert_eq!(
            split_cargo_passthrough(&s(&["--nocapture"])),
            (s(&[]), s(&["--nocapture"]))
        );
    }

    #[test]
    fn verbosity_and_trace_flags_map_to_trace_levels() {
        let mut args = TestArgs {
            filter: None,
            integration: false,
            coverage: false,
            watch: false,
            fuzz_runs: None,
            passthrough: Vec::new(),
            no_build: false,
            skip_zk: false,
            workers: None,
            reporter: Vec::new(),
            retries: None,
            shard: None,
            update_snapshots: false,
            chain: None,
            wallet: None,
            runtime: None,
            trace: false,
            coverage_format: CoverageFormat::Table,
            coverage_min: None,
            privacy_audit: None,
        };
        let mut cfg = config_for("rust");
        assert_eq!(effective_trace_env(&args, 0), None);
        assert_eq!(effective_trace_env(&args, 1), None);
        assert_eq!(effective_trace_env(&args, 2), Some("calls"));
        assert_eq!(effective_trace_env(&args, 3), Some("full"));
        assert_eq!(resolved_privacy_audit(&args, &cfg), None);

        cfg.merged.test.privacy_audit = Some("report".into());
        assert_eq!(
            resolved_privacy_audit(&args, &cfg).map(PrivacyAuditArg::as_env_str),
            Some("report")
        );

        args.trace = true;
        args.privacy_audit = Some(PrivacyAuditArg::Fail);
        assert_eq!(effective_trace_env(&args, 0), Some("full"));
        assert_eq!(
            resolved_privacy_audit(&args, &cfg).map(PrivacyAuditArg::as_env_str),
            Some("fail")
        );

        args.privacy_audit = Some(PrivacyAuditArg::Report);
        assert_eq!(
            resolved_privacy_audit(&args, &cfg).map(PrivacyAuditArg::as_env_str),
            Some("report")
        );
    }

    fn default_test_args() -> TestArgs {
        TestArgs {
            filter: None,
            integration: false,
            coverage: false,
            watch: false,
            fuzz_runs: None,
            passthrough: Vec::new(),
            no_build: false,
            skip_zk: false,
            workers: None,
            reporter: Vec::new(),
            retries: None,
            shard: None,
            update_snapshots: false,
            chain: None,
            wallet: None,
            runtime: None,
            trace: false,
            coverage_format: CoverageFormat::Table,
            coverage_min: None,
            privacy_audit: None,
        }
    }

    #[test]
    fn go_and_gradle_disable_test_caching() {
        let args = default_test_args();
        let root = Path::new("/tmp");

        let (go_cmd, go_label) = build_runner_cmd(
            &External::Go,
            &args,
            &config_for("go"),
            root,
            false,
            None,
            None,
            0,
        );
        let go_args: Vec<_> = go_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(go_label, "go test");
        assert!(
            go_args.iter().any(|a| a == "-count=1"),
            "go test must pass -count=1: {go_args:?}"
        );

        let (gradle_cmd, gradle_label) = build_runner_cmd(
            &External::Gradle,
            &args,
            &config_for("kotlin"),
            root,
            false,
            None,
            None,
            0,
        );
        let gradle_args: Vec<_> = gradle_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(gradle_label, "gradle test");
        assert!(
            gradle_args.iter().any(|a| a == "--rerun-tasks"),
            "gradle test must pass --rerun-tasks: {gradle_args:?}"
        );
    }

    #[test]
    fn python_runner_label_matches_fallback_mode() {
        let args = default_test_args();
        let root = Path::new("/tmp");

        let (pytest_cmd, pytest_label) = build_python_cmd(&args, root, true);
        assert_eq!(pytest_label, "pytest");
        let _ = pytest_cmd;

        let (unittest_cmd, unittest_label) = build_python_cmd(&args, root, false);
        assert_eq!(unittest_label, "unittest");
        let unittest_args: Vec<_> = unittest_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            unittest_args.iter().any(|a| a == "unittest"),
            "unittest fallback must invoke python -m unittest: {unittest_args:?}"
        );
    }
}
