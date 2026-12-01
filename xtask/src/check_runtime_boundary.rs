//! Enforces the runtime vs. toolchain dependency boundary and WASM gzip budget.
//!
//! Runtime crates (`moonproof-runtime`, `moonproof-runtime-ir`,
//! `moonproof-runtime-bindings`) ship inside user dApps, Node addons, and
//! browser WASM bundles. They must never transitively pull in toolchain-only
//! crates (`moonproof-codegen*`, `moonproof-cli`, `moonproof-prover`,
//! `moonproof-server`, `moonproof-harness`, `moonproof-simulator`, `bollard`,
//! `clap`, `axum`, ...).
//!
//! In addition, when the built WASM artifact exists under
//! `packages/runtime/wasm/moonproof_runtime_bindings_bg.wasm`, verifies its
//! gzipped size stays under the CI size budget (`DEFAULT_WASM_BUDGET_BYTES`,
//! overridable via `MOONPROOF_WASM_BUDGET_BYTES`).

use std::io::Write as _;
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};
use flate2::write::GzEncoder;
use flate2::Compression;

/// Runtime crates whose normal dependency graph must stay strictly free of
/// toolchain crates.
const RUNTIME_CRATES: [&str; 3] = [
    "moonproof-runtime-ir",
    "moonproof-runtime",
    "moonproof-runtime-bindings",
];

/// Toolchain-only crates that must never appear in a runtime crate's normal
/// dependency tree.
const FORBIDDEN_TOOLCHAIN_CRATES: [&str; 19] = [
    "moonproof-cli",
    "moonproof-codegen",
    "moonproof-codegen-core",
    "moonproof-codegen-build",
    "moonproof-compactc-runner",
    "moonproof-compact-lift",
    "moonproof-lsp",
    "moonproof-mcp",
    "moonproof-prover",
    "moonproof-server",
    "moonproof-wallet-server",
    "moonproof-harness",
    "moonproof-simulator",
    "moonproof-test",
    "moonproof-testkit",
    "moonproof-session",
    "bollard",
    "clap",
    "axum",
];

/// Default gzipped WASM budget for `@moonproof/runtime`: 800 KiB.
/// Current baseline is ~703 KiB (720,481 bytes), giving ~12% headroom while
/// catching accidental multi-hundred-KB dependency leaks immediately.
pub const DEFAULT_WASM_BUDGET_BYTES: usize = 819_200;

pub fn run(root: &Path) -> Result<()> {
    check_dependency_trees(root)?;
    check_wasm_budget(root)?;
    Ok(())
}

fn check_dependency_trees(root: &Path) -> Result<()> {
    let mut violations = Vec::new();
    for krate in RUNTIME_CRATES {
        let output = Command::new("cargo")
            .args([
                "tree",
                "-p",
                krate,
                "-e",
                "normal",
                "--prefix",
                "none",
                "--no-dedupe",
            ])
            .current_dir(root)
            .output()
            .with_context(|| format!("running `cargo tree -p {krate}`"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("`cargo tree -p {krate}` failed:\n{stderr}");
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        for hit in find_forbidden_deps(&stdout) {
            violations.push((krate, hit));
        }
    }

    if !violations.is_empty() {
        eprintln!("runtime/toolchain boundary violated:");
        for (krate, dep) in &violations {
            eprintln!("  {krate} transitively depends on toolchain crate `{dep}`");
        }
        bail!(
            "{} runtime dependency boundary violation(s) found",
            violations.len()
        );
    }

    println!(
        "runtime boundary clean — checked {} runtime crates against {} forbidden toolchain crates",
        RUNTIME_CRATES.len(),
        FORBIDDEN_TOOLCHAIN_CRATES.len()
    );
    Ok(())
}

fn find_forbidden_deps(tree_stdout: &str) -> Vec<String> {
    let mut found = std::collections::BTreeSet::new();
    for line in tree_stdout.lines() {
        let pkg = line.split_whitespace().next().unwrap_or("");
        if FORBIDDEN_TOOLCHAIN_CRATES.contains(&pkg) {
            found.insert(pkg.to_owned());
        }
    }
    found.into_iter().collect()
}

fn check_wasm_budget(root: &Path) -> Result<()> {
    let wasm_path = root.join("packages/runtime/wasm/moonproof_runtime_bindings_bg.wasm");
    if !wasm_path.exists() {
        println!(
            "wasm size budget skipped — {} not built yet",
            wasm_path.display()
        );
        return Ok(());
    }

    let budget = std::env::var("MOONPROOF_WASM_BUDGET_BYTES")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(DEFAULT_WASM_BUDGET_BYTES);

    let raw =
        std::fs::read(&wasm_path).with_context(|| format!("reading {}", wasm_path.display()))?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw).context("gzipping wasm bundle")?;
    let gz = enc.finish().context("finishing gzip stream")?;

    println!(
        "runtime wasm size: {} bytes raw, {} bytes gzipped (budget: {} bytes)",
        raw.len(),
        gz.len(),
        budget
    );
    if gz.len() > budget {
        bail!(
            "runtime wasm gzip size {} bytes exceeds budget {} bytes (over by {} bytes)",
            gz.len(),
            budget,
            gz.len() - budget
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_forbidden_toolchain_crate_in_tree_output() {
        let sample = "\
moonproof-runtime v0.1.0 (/ws/crates/runtime)
serde v1.0.229
moonproof-codegen v0.1.0 (/ws/crates/codegen)
clap v4.6.10
";
        let hits = find_forbidden_deps(sample);
        assert_eq!(
            hits,
            vec!["clap".to_owned(), "moonproof-codegen".to_owned()]
        );
    }

    #[test]
    fn clean_tree_output_passes() {
        let sample = "\
moonproof-runtime v0.1.0 (/ws/crates/runtime)
moonproof-runtime-ir v0.1.0 (/ws/crates/runtime-ir)
moonproof-ledger v0.1.0 (/ws/crates/ledger)
serde v1.0.229
";
        assert_eq!(find_forbidden_deps(sample), Vec::<String>::new());
    }
}
