//! Compactc invocation, shared by the moonproof CLI and the
//! codegen-build helper. Single source of truth for "where is
//! compactc, how do I run it, and how do I tell if its output is
//! stale".
//!
//! Toolchain lookup: `$PATH`, then the active toolchain selected by
//! `moonproof toolchain use` (`~/.compact/active-version`), then the
//! most recently installed version under `~/.compact/versions/`. The
//! patched fork installs binaries at
//! `<version>/<triple>/compactc`; older layouts dropped them at the
//! version root — both shapes are tried.
//!
//! The compactc binary needs `zkir` / `zkir-v3` siblings on PATH at
//! runtime. The patched fork's launcher script handles that by
//! prepending its directory; this crate just exec's the binary the
//! launcher resolves to.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};

const COMPACT_DIR: &str = ".compact";

/// Outcome of a compile attempt.
#[derive(Debug, PartialEq, Eq)]
pub enum CompileOutcome {
    /// Fresh compile happened.
    Compiled,
    /// Output was already newer than the source — nothing to do.
    UpToDate,
    /// Source file is missing — caller may treat as skip.
    NoSource,
}

/// Compile `<source>.compact` into `<out_dir>/`. Returns whether a
/// fresh compile happened, the output was already up-to-date, or
/// the source was missing (skip).
pub fn compile_if_stale(source: &Path, out_dir: &Path) -> Result<CompileOutcome> {
    if !source.exists() {
        return Ok(CompileOutcome::NoSource);
    }
    if up_to_date(source, &out_dir.join("runtime-ir.cbor"))? {
        return Ok(CompileOutcome::UpToDate);
    }
    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "compactc not on PATH and no `moonproof toolchain` version active — \
             run `moonproof toolchain install <version>` (the upstream binary does \
             not yet emit runtime-ir.cbor), then `moonproof toolchain use <version>`",
        )
    })?;
    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("create {}", out_dir.display()))?;
    let status = Command::new(&compactc)
        .arg(source)
        .arg(out_dir)
        .status()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    if !status.success() {
        bail!("compactc exited with status {status}");
    }
    Ok(CompileOutcome::Compiled)
}

/// Returns the resolved compactc binary path, or `None` if no fork
/// install is reachable.
#[must_use]
pub fn resolve_compactc() -> Option<PathBuf> {
    if let Some(p) = which("compactc") {
        return Some(p);
    }
    if let Some(p) = active_toolchain_compactc() {
        return Some(p);
    }
    latest_installed_compactc()
}

fn up_to_date(source: &Path, output: &Path) -> Result<bool> {
    if !output.exists() {
        return Ok(false);
    }
    let s = std::fs::metadata(source)
        .with_context(|| format!("stat {}", source.display()))?
        .modified()?;
    let o = std::fs::metadata(output)
        .with_context(|| format!("stat {}", output.display()))?
        .modified()?;
    Ok(o >= s)
}

fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn compact_root() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(COMPACT_DIR))
}

fn active_toolchain_compactc() -> Option<PathBuf> {
    let active_file = compact_root()?.join("active-version");
    let raw = std::fs::read_to_string(&active_file).ok()?;
    let version = raw.trim();
    if version.is_empty() {
        return None;
    }
    compactc_in_version(version)
}

fn latest_installed_compactc() -> Option<PathBuf> {
    let dir = compact_root()?.join("versions");
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries.into_iter().rev().find_map(|v| compactc_in_version(&v))
}

fn compactc_in_version(version: &str) -> Option<PathBuf> {
    let version_dir = compact_root()?.join("versions").join(version);
    let direct = version_dir.join("compactc");
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(&version_dir).ok()? {
        let Ok(entry) = entry else { continue };
        let cand = entry.path().join("compactc");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}
