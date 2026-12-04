//! Conformance of moonproof's contract pipeline with the official
//! Compact toolchain.
//!
//! A contract compiled by the official `compactc` is lifted from its
//! `contract/index.js` into `MoonIr`, then its constructor and every
//! exported circuit run three ways: moonproof's bytecode VM, its AST
//! interpreter, and the official `@midnight-ntwrk/compact-runtime`
//! executing the same `index.js`. Any disagreement is a finding.

pub mod oracle;
pub mod runner;
pub mod values;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// The workspace root, found from this crate's manifest directory.
#[must_use]
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// The version the resolved `compactc` reports (`0.37.0`).
///
/// # Errors
///
/// When no compactc is installed or it does not report a version.
pub fn compactc_version() -> Result<String> {
    let compactc = moonproof_compactc_runner::resolve_compactc()
        .context("no compactc installed; run `moonproof toolchain install`")?;
    let out = std::process::Command::new(&compactc)
        .arg("--version")
        .output()
        .with_context(|| format!("running {} --version", compactc.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(version) = text.split_whitespace().next() else {
        bail!("{} --version printed nothing", compactc.display());
    };
    Ok(version.to_owned())
}
