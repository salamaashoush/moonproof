//! Build / test / lint orchestration for the moonproof workspace.
//!
//! Run via `cargo xtask <subcommand>` — the alias is wired up in
//! `.cargo/config.toml`. Subcommands:
//!
//! - `gen-bindings` — generate the moonproof-ffi packages under `bindings/ffi/`
//! - `test-bindings` — run per-binding smoke + concurrent-signing +
//!   cross-binding contract suite
//! - `test` — `cargo test --workspace --lib`
//! - `test-all` — Rust tests + bindings tests, in dep order
//! - `check-debug-secrets` — "Send + Sync is load-bearing" gate: refuse
//!   `#[derive(Debug)]` on any type that holds a `Secret<T>` field, since
//!   `Secret<T>`'s redaction semantics depend on a hand-written `Debug`
//!   impl.
//! - `audit-surface` — print the FFI audit-surface enumeration from
//!   `crates/sdk-ffi/README.md`

mod audit_surface;
mod check_debug_secrets;
mod check_ledger_boundary;
mod check_runtime_boundary;

use std::path::PathBuf;
use std::process::{Command, ExitStatus};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "moonproof workspace build / test / lint orchestrator",
    long_about = None,
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate the moonproof-ffi packages (Python / Kotlin / Swift /
    /// Go / Ruby / C#) under `bindings/ffi/` for the host platform.
    /// Wraps `scripts/generate-ffi-packages.sh`; arguments such as
    /// `--target <triple>` or `--strict` pass through.
    GenBindings {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Run per-binding smoke + concurrent-signing + cross-binding
    /// contract suite. Wraps `scripts/test-bindings.sh`. .NET exits 0
    /// with "BLOCKED upstream" until uniffi-bindgen-cs catches up.
    TestBindings,

    /// `cargo test --workspace --lib`.
    Test,

    /// Rust tests then bindings tests, in dep order. Convenience for
    /// "make sure nothing's broken" before opening a PR.
    TestAll,

    /// "Send + Sync is load-bearing" gate. Walks every
    /// public `pub struct` / `pub enum` in the binding-facing crates
    /// (`sdk-ffi`, `keystore`) and refuses `#[derive(Debug)]` if
    /// the type holds a `Secret<T>` field. The check runs over Rust
    /// source, not `cargo expand`'s output, since the source-level
    /// rule is what matters: `Secret<T>` redacts via a hand-written
    /// `Debug` impl, so a derive on the parent type would re-export
    /// the inner buffer.
    CheckDebugSecrets,

    /// Keep every Midnight ledger crate behind `crates/ledger`, so a
    /// ledger upgrade is a change to the facade and its pins rather than
    /// to every crate.
    CheckLedgerBoundary,

    /// Regenerate every committed contract fixture with the installed
    /// compactc and the lifter (`moonproof-conformance`'s `fixtures`).
    Fixtures {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Compile the official Compact repository's examples and
    /// test-contracts with the installed compactc and run each through
    /// moonproof and the official compact-runtime, against the committed
    /// baseline. `--src <checkout>`, `--filter <path>` and
    /// `--update-baseline` pass through.
    CompactCorpus {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Enforce strict runtime vs. toolchain dependency isolation and the
    /// `@moonproof/runtime` gzipped WASM size budget.
    CheckRuntimeBoundary,

    /// Build PGO-optimized production binaries (`moonproof`, `moonproof-server`)
    /// using `[profile.production]` and `scripts/pgo-build.sh`. Pass `--check`
    /// to verify `llvm-profdata` without running the full build.
    Pgo {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Print the FFI audit-surface README. Useful in CI / docs
    /// pipelines that want to check the README is in sync with
    /// reality. Pair with `audit-surface-list` to list the actual
    /// exports the README is supposed to enumerate.
    AuditSurface,

    /// List every UniFFI-exported entity discovered by a textual scan
    /// over `crates/sdk-ffi/src/`. Pair with `audit-surface` to
    /// verify the README enumeration is complete — anything in this
    /// list but not in the README is undocumented; anything in the
    /// README but not in this list is stale.
    ///
    /// The scan is pragmatic: it counts `#[uniffi::export]` / `#[derive(uniffi::*)]`
    /// attributes adjacent to `pub` items. Hand-rolled callback
    /// interfaces declared via `#[uniffi::export(callback_interface)]`
    /// are picked up by the same path.
    AuditSurfaceList,

    /// Build the Python wheel for the host platform under
    /// `bindings/ffi/python/dist/`. Generates the packages first, then
    /// invokes `python3 -m build --wheel` against bindings/ffi/python.
    /// Requires `python3 -m build` and `setuptools>=68` — install with
    /// `python3 -m pip install --user build` (or `mise install python:3.12 + pip install build` if running in a sandbox).
    BuildPythonWheel,

    /// Synchronized version bump + tag across every Moonproof binding.
    /// Wraps `scripts/release-bindings.sh`. Pass `--dry-run` to
    /// preview the rewrites without committing.
    ///
    /// Usage:
    ///   cargo xtask release-bindings 0.2.0
    ///   cargo xtask release-bindings --dry-run 0.3.0
    ///
    /// The resulting tag triggers every publish workflow that keys
    /// off `tags: ['v*']` (npm, plus `PyPI` / Maven Central / `NuGet` /
    /// `RubyGems` / the Go and Swift package repositories through
    /// `publish-ffi.yml`).
    ReleaseBindings {
        /// Pass-through args forwarded verbatim to
        /// `scripts/release-bindings.sh` (typically the version,
        /// optionally with `--dry-run`).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Cmd::GenBindings { args } => run_script("scripts/generate-ffi-packages.sh", &args),
        Cmd::TestBindings => run_script("scripts/test-bindings.sh", &[]),
        Cmd::Test => cargo_test_workspace(),
        Cmd::TestAll => {
            // Order: cheapest gate first (lint) → Rust tests → bindings.
            // Lint failure aborts before we burn time on the slower tests.
            check_debug_secrets::run(&workspace_root()?)?;
            cargo_test_workspace()?;
            run_script("scripts/test-bindings.sh", &[])
        }
        Cmd::CheckDebugSecrets => check_debug_secrets::run(&workspace_root()?),
        Cmd::CheckLedgerBoundary => check_ledger_boundary::run(&workspace_root()?),
        Cmd::Fixtures { args } => conformance_bin("fixtures", &args),
        Cmd::CompactCorpus { args } => conformance_bin("corpus", &args),
        Cmd::CheckRuntimeBoundary => check_runtime_boundary::run(&workspace_root()?),
        Cmd::Pgo { args } => run_script("scripts/pgo-build.sh", &args),
        Cmd::AuditSurface => print_audit_surface(),
        Cmd::AuditSurfaceList => audit_surface::run(&workspace_root()?),
        Cmd::BuildPythonWheel => build_python_wheel(),
        Cmd::ReleaseBindings { args } => release_bindings(&args),
    }
}

/// Run one of `moonproof-conformance`'s binaries, release-built: they
/// lift and execute hundreds of contracts.
fn conformance_bin(bin: &str, args: &[String]) -> Result<()> {
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args([
            "run",
            "--release",
            "-p",
            "moonproof-conformance",
            "--bin",
            bin,
            "--",
        ])
        .args(args)
        .current_dir(workspace_root()?)
        .status()
        .with_context(|| format!("failed to spawn cargo run --bin {bin}"))?;
    require_success(status, bin)
}

fn release_bindings(args: &[String]) -> Result<()> {
    let root = workspace_root()?;
    let script = root.join("scripts/release-bindings.sh");
    if !script.exists() {
        bail!("script not found: {}", script.display());
    }
    let status = Command::new("bash")
        .arg(&script)
        .args(args)
        .current_dir(&root)
        .status()
        .with_context(|| format!("failed to spawn bash {}", script.display()))?;
    require_success(status, "scripts/release-bindings.sh")
}

fn build_python_wheel() -> Result<()> {
    let root = workspace_root()?;
    // 1. Regenerate bindings + cdylib so the wheel pulls in fresh artifacts.
    run_script("scripts/generate-ffi-packages.sh", &[])?;
    // 2. Invoke `python3 -m build --wheel` from bindings/ffi/python.
    let bindings_dir = root.join("bindings/ffi/python");
    let status = Command::new("python3")
        .args(["-m", "build", "--wheel", "--no-isolation"])
        .current_dir(&bindings_dir)
        .status()
        .context(
            "failed to spawn `python3 -m build` — install with \
             `python3 -m pip install --user build setuptools wheel`",
        )?;
    require_success(status, "python3 -m build --wheel")?;
    println!("ok: wheel under {}", bindings_dir.join("dist").display());
    Ok(())
}

/// Locate the workspace root by walking up from the xtask crate's
/// `CARGO_MANIFEST_DIR`. The xtask crate lives at `<root>/xtask`, so
/// the workspace root is one level up.
fn workspace_root() -> Result<PathBuf> {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .context("xtask requires CARGO_MANIFEST_DIR — invoke via `cargo xtask`")?;
    let path = PathBuf::from(&manifest_dir)
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("xtask manifest dir has no parent: {manifest_dir}"))?;
    Ok(path)
}

fn run_script(rel_path: &str, args: &[String]) -> Result<()> {
    let root = workspace_root()?;
    let script = root.join(rel_path);
    if !script.exists() {
        bail!("script not found: {}", script.display());
    }
    let status = Command::new("bash")
        .arg(&script)
        .args(args)
        .current_dir(&root)
        .status()
        .with_context(|| format!("failed to spawn bash {}", script.display()))?;
    require_success(status, rel_path)
}

fn cargo_test_workspace() -> Result<()> {
    let root = workspace_root()?;
    let status = Command::new("cargo")
        .args(["test", "--workspace", "--lib"])
        .current_dir(&root)
        .status()
        .context("failed to spawn cargo test")?;
    require_success(status, "cargo test --workspace --lib")
}

fn require_success(status: ExitStatus, what: &str) -> Result<()> {
    if status.success() {
        Ok(())
    } else {
        bail!(
            "{what} exited with {}",
            status.code().map_or_else(
                || "no exit code (signal?)".to_owned(),
                |c| format!("status {c}")
            )
        )
    }
}

fn print_audit_surface() -> Result<()> {
    let root = workspace_root()?;
    let readme = root.join("crates/ffi/README.md");
    let contents =
        std::fs::read_to_string(&readme).with_context(|| format!("read {}", readme.display()))?;
    print!("{contents}");
    Ok(())
}
