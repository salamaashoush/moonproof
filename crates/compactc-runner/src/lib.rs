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
use std::str::FromStr;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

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

/// Where a contract's `runtime-ir.cbor` comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IrSource {
    /// Use a fresh `runtime-ir.cbor` if present; otherwise fork-compile
    /// when the patched compactc is reachable and a `.compact` source
    /// exists; otherwise lift the stock compactc output (`contract/
    /// index.js` + `compiler/contract-info.json`).
    #[default]
    Auto,
    /// Always compile the `.compact` source with the patched runtime-ir
    /// fork, which emits `runtime-ir.cbor` directly. Errors if the active
    /// compactc is the upstream build (use `lift`/`auto` for that).
    Fork,
    /// Always go through the upstream compactc + lifter: compile the
    /// `.compact` source with whatever compactc is reachable, then lift
    /// its stock `contract/index.js` into `runtime-ir.cbor`. No fork
    /// required.
    Lift,
}

impl FromStr for IrSource {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "fork" => Ok(Self::Fork),
            "lift" => Ok(Self::Lift),
            other => Err(format!(
                "invalid ir-source `{other}` (expected auto|fork|lift)"
            )),
        }
    }
}

impl std::fmt::Display for IrSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::Fork => "fork",
            Self::Lift => "lift",
        })
    }
}

/// Compile `<source>.compact` into `<out_dir>/`. Returns whether a
/// fresh compile happened, the output was already up-to-date, or
/// the source was missing (skip).
pub fn compile_if_stale(source: &Path, out_dir: &Path) -> Result<CompileOutcome> {
    if !source.exists() {
        return Ok(CompileOutcome::NoSource);
    }
    let cbor = out_dir.join("runtime-ir.cbor");
    if up_to_date(source, &cbor)? {
        return Ok(CompileOutcome::UpToDate);
    }
    run_compactc(source, out_dir)?;
    if !cbor.is_file() {
        bail!(
            "compactc ran but emitted no runtime-ir.cbor at {} — the active compactc \
             is the upstream build, not the runtime-ir fork. Re-run with \
             `--ir-source lift` (or `auto`) to lift its output, or install the fork \
             via `moonproof toolchain install <version>`",
            cbor.display()
        );
    }
    Ok(CompileOutcome::Compiled)
}

/// Run the resolved compactc on `source`, emitting into `out_dir`.
/// Works with either toolchain: the runtime-ir fork writes
/// `runtime-ir.cbor` directly; the upstream build writes the stock
/// `contract/index.js` that [`lift_stock_output`] turns into cbor.
fn run_compactc(source: &Path, out_dir: &Path) -> Result<()> {
    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "no `compactc` on PATH and no `moonproof toolchain` version active — \
             install the upstream compactc (its output is lifted into runtime-ir.cbor) \
             or the runtime-ir fork via `moonproof toolchain install <version>`",
        )
    })?;
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let status = Command::new(&compactc)
        .arg(source)
        .arg(out_dir)
        .status()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    if !status.success() {
        bail!("compactc exited with status {status}");
    }
    Ok(())
}

/// Ensure `<out_dir>/runtime-ir.cbor` exists and is current, producing it
/// via the strategy `mode` selects:
///
/// - [`IrSource::Fork`]: fork-compile `source` (the only path that needs
///   the patched compactc).
/// - [`IrSource::Lift`]: lift the stock compactc output under `out_dir`.
/// - [`IrSource::Auto`]: reuse a fresh `runtime-ir.cbor` if present; else
///   fork-compile when the patched compactc and `source` are both
///   available; else lift the stock output.
///
/// `out_dir` is both the compactc output directory and — for the lift
/// path — the directory holding `contract/index.js` +
/// `compiler/contract-info.json`.
pub fn ensure_runtime_ir(out_dir: &Path, source: &Path, mode: IrSource) -> Result<CompileOutcome> {
    match mode {
        IrSource::Fork => compile_if_stale(source, out_dir),
        IrSource::Lift => lift_stock_output(out_dir, source),
        IrSource::Auto => {
            let cbor = out_dir.join("runtime-ir.cbor");
            // A `runtime-ir.cbor` that is current (newer than the source,
            // or with no source at all) is used as-is.
            if cbor.is_file() && (!source.exists() || up_to_date(source, &cbor)?) {
                return Ok(CompileOutcome::UpToDate);
            }
            // Compile from source with whatever compactc is reachable.
            // The fork emits runtime-ir.cbor directly; the upstream build
            // emits stock JS, which we then lift — no fork required.
            if source.exists() && resolve_compactc().is_some() {
                run_compactc(source, out_dir)?;
                // Only a fork writes runtime-ir.cbor; after an upstream
                // compile the one on disk is still the stale one.
                if cbor.is_file() && up_to_date(source, &cbor)? {
                    return Ok(CompileOutcome::Compiled);
                }
                if stock_index_js(out_dir).is_file() {
                    return lift_stock_output(out_dir, source);
                }
            }
            // No source / no compactc — lift a pre-existing stock output.
            if stock_index_js(out_dir).is_file() {
                return lift_stock_output(out_dir, source);
            }
            Ok(CompileOutcome::NoSource)
        }
    }
}

/// Lift the stock compactc output under `out_dir` into
/// `<out_dir>/runtime-ir.cbor`. When `source` is present and the stock
/// `contract/index.js` is missing or stale, runs the (upstream) compactc
/// to produce it first — so `lift` works straight from `.compact` source
/// without the runtime-ir fork. Skips when already current, or when no
/// stock output exists and none can be produced.
fn lift_stock_output(out_dir: &Path, source: &Path) -> Result<CompileOutcome> {
    let index_js = stock_index_js(out_dir);
    if source.exists() && !up_to_date(source, &index_js)? && resolve_compactc().is_some() {
        run_compactc(source, out_dir)?;
    }
    if !index_js.is_file() {
        return Ok(CompileOutcome::NoSource);
    }
    let cbor = out_dir.join("runtime-ir.cbor");
    if up_to_date(&index_js, &cbor)? {
        return Ok(CompileOutcome::UpToDate);
    }
    moonproof_compact_lift::lift_to_cbor(out_dir, &cbor).map_err(|e| {
        anyhow!(
            "lifting stock compactc output in {}: {e}",
            out_dir.display()
        )
    })?;
    Ok(CompileOutcome::Compiled)
}

/// The stock compactc emit's entry module (`<out_dir>/contract/index.js`).
fn stock_index_js(out_dir: &Path) -> PathBuf {
    out_dir.join("contract").join("index.js")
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
        .filter_map(std::result::Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
        .into_iter()
        .rev()
        .find_map(|v| compactc_in_version(&v))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ir_source_parses_and_defaults() {
        assert_eq!("auto".parse::<IrSource>().unwrap(), IrSource::Auto);
        assert_eq!("FORK".parse::<IrSource>().unwrap(), IrSource::Fork);
        assert_eq!(" lift ".parse::<IrSource>().unwrap(), IrSource::Lift);
        assert_eq!(IrSource::default(), IrSource::Auto);
        assert!("nope".parse::<IrSource>().is_err());
        for s in [IrSource::Auto, IrSource::Fork, IrSource::Lift] {
            assert_eq!(s.to_string().parse::<IrSource>().unwrap(), s);
        }
    }

    #[test]
    fn lift_produces_runtime_ir_from_stock_output() {
        // The predicate_registry fixture ships both stock `contract/
        // index.js` + `compiler/contract-info.json` and the fork's
        // `runtime-ir.cbor`; `Lift` must regenerate a byte-decodable cbor.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts/predicate_registry");
        if !dir.join("contract/index.js").is_file() {
            return; // fixture not present in this checkout
        }
        let tmp = std::env::temp_dir().join("moonproof-irsource-lift-test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("contract")).unwrap();
        std::fs::create_dir_all(tmp.join("compiler")).unwrap();
        std::fs::copy(dir.join("contract/index.js"), tmp.join("contract/index.js")).unwrap();
        std::fs::copy(
            dir.join("compiler/contract-info.json"),
            tmp.join("compiler/contract-info.json"),
        )
        .unwrap();

        let outcome =
            ensure_runtime_ir(&tmp, &tmp.join("missing.compact"), IrSource::Lift).unwrap();
        assert_eq!(outcome, CompileOutcome::Compiled);
        let cbor = std::fs::read(tmp.join("runtime-ir.cbor")).unwrap();
        assert!(!cbor.is_empty(), "lifted runtime-ir.cbor is empty");
        // Second call is a no-op (already current).
        assert_eq!(
            ensure_runtime_ir(&tmp, &tmp.join("missing.compact"), IrSource::Lift).unwrap(),
            CompileOutcome::UpToDate
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
