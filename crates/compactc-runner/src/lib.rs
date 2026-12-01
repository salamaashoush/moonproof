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

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::time::SystemTime;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

pub mod remediation;
pub mod tools;
pub use remediation::{remediate_compiler_diagnostic, remediate_privacy_rule, RemediationHint};
pub use tools::{
    base_upstream_version, check_source_with_options, fixup_source, format_source, format_text,
    parse_vscode_diagnostics, resolve_fixup_compact, resolve_format_compact, resolve_tool_binary,
    CheckOutput, CompilerDiagnostic, DiagnosticSeverity, FixupOptions, FormatOptions,
};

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

/// Options forwarded to `compactc` when compiling `.compact` sources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// Additional search directories passed via `--compact-path` (prepended
    /// ahead of any `COMPACT_PATH` environment variable entries).
    pub compact_paths: Vec<PathBuf>,
    /// Forward `--skip-zk` to skip proving key generation (useful for fast
    /// typechecking or stock JS-only lifts).
    pub skip_zk: bool,
}

/// Join `compact_paths` with any pre-existing `COMPACT_PATH` environment
/// variable using the platform's path-list separator (`:` on Unix, `;` on
/// Windows). Returns `None` when the effective list is empty.
///
/// # Errors
///
/// Fails if any path contains the platform path separator (rejected by
/// [`std::env::join_paths`]).
pub fn build_compact_path(extra_paths: &[PathBuf]) -> Result<Option<OsString>> {
    let mut dirs: Vec<PathBuf> = extra_paths.to_vec();
    if let Some(existing) = std::env::var_os("COMPACT_PATH") {
        for dir in std::env::split_paths(&existing) {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    if dirs.is_empty() {
        return Ok(None);
    }
    let joined = std::env::join_paths(&dirs).context("joining COMPACT_PATH entries")?;
    Ok(Some(joined))
}

/// Query the active `compactc` binary's Compact language version
/// (`compactc --language-version`), e.g. `"0.28.0"`. Returns `Ok(None)`
/// when no `compactc` binary is installed.
///
/// # Errors
///
/// Propagates execution errors when `compactc` is present but fails.
pub fn query_language_version() -> Result<Option<String>> {
    let Some(compactc) = resolve_compactc() else {
        return Ok(None);
    };
    let out = Command::new(&compactc)
        .arg("--language-version")
        .output()
        .with_context(|| format!("invoking {} --language-version", compactc.display()))?;
    if !out.status.success() {
        bail!(
            "{} --language-version exited with {}",
            compactc.display(),
            out.status
        );
    }
    let ver = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if ver.is_empty() {
        Ok(None)
    } else {
        Ok(Some(ver))
    }
}

/// Compile `<source>.compact` into `<out_dir>/`. Returns whether a
/// fresh compile happened, the output was already up-to-date, or
/// the source was missing (skip).
pub fn compile_if_stale(source: &Path, out_dir: &Path) -> Result<CompileOutcome> {
    compile_if_stale_with_options(source, out_dir, &CompileOptions::default())
}

/// Like [`compile_if_stale`], forwarding [`CompileOptions`] (`--compact-path`,
/// `--skip-zk`) and invalidating outputs when any `.compact` file under
/// `options.compact_paths` is newer than the compiled output.
pub fn compile_if_stale_with_options(
    source: &Path,
    out_dir: &Path,
    options: &CompileOptions,
) -> Result<CompileOutcome> {
    if !source.exists() {
        return Ok(CompileOutcome::NoSource);
    }
    let cbor = out_dir.join("runtime-ir.cbor");
    if up_to_date_with_deps(source, &cbor, &options.compact_paths)? {
        return Ok(CompileOutcome::UpToDate);
    }
    run_compactc(source, out_dir, options)?;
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
fn run_compactc(source: &Path, out_dir: &Path, options: &CompileOptions) -> Result<()> {
    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "no `compactc` on PATH and no `moonproof toolchain` version active — \
             install the upstream compactc (its output is lifted into runtime-ir.cbor) \
             or the runtime-ir fork via `moonproof toolchain install <version>`",
        )
    })?;
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let mut cmd = Command::new(&compactc);
    if options.skip_zk {
        cmd.arg("--skip-zk");
    }
    if let Some(compact_path) = build_compact_path(&options.compact_paths)? {
        cmd.arg("--compact-path").arg(compact_path);
    }
    let status = cmd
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
    ensure_runtime_ir_with_options(out_dir, source, mode, &CompileOptions::default())
}

/// Like [`ensure_runtime_ir`], forwarding [`CompileOptions`] (`--compact-path`,
/// `--skip-zk`) to `compactc` and checking dependency `.compact` freshness.
pub fn ensure_runtime_ir_with_options(
    out_dir: &Path,
    source: &Path,
    mode: IrSource,
    options: &CompileOptions,
) -> Result<CompileOutcome> {
    match mode {
        IrSource::Fork => compile_if_stale_with_options(source, out_dir, options),
        IrSource::Lift => lift_stock_output(out_dir, source, options),
        IrSource::Auto => {
            let cbor = out_dir.join("runtime-ir.cbor");
            // A `runtime-ir.cbor` that is current (newer than the source and
            // installed deps, or with no source at all) is used as-is.
            if cbor.is_file()
                && (!source.exists()
                    || up_to_date_with_deps(source, &cbor, &options.compact_paths)?)
            {
                return Ok(CompileOutcome::UpToDate);
            }
            // Compile from source with whatever compactc is reachable.
            // The fork emits runtime-ir.cbor directly; the upstream build
            // emits stock JS, which we then lift — no fork required.
            if source.exists() && resolve_compactc().is_some() {
                run_compactc(source, out_dir, options)?;
                // Only a fork writes runtime-ir.cbor; after an upstream
                // compile the one on disk is still the stale one.
                if cbor.is_file()
                    && up_to_date_with_deps(source, &cbor, &options.compact_paths)?
                {
                    return Ok(CompileOutcome::Compiled);
                }
                if stock_index_js(out_dir).is_file() {
                    return lift_stock_output(out_dir, source, options);
                }
            }
            // No source / no compactc — lift a pre-existing stock output.
            if stock_index_js(out_dir).is_file() {
                return lift_stock_output(out_dir, source, options);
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
fn lift_stock_output(
    out_dir: &Path,
    source: &Path,
    options: &CompileOptions,
) -> Result<CompileOutcome> {
    let index_js = stock_index_js(out_dir);
    if source.exists()
        && !up_to_date_with_deps(source, &index_js, &options.compact_paths)?
        && resolve_compactc().is_some()
    {
        run_compactc(source, out_dir, options)?;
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
    up_to_date_with_deps(source, output, &[])
}

fn up_to_date_with_deps(source: &Path, output: &Path, compact_paths: &[PathBuf]) -> Result<bool> {
    if !output.exists() {
        return Ok(false);
    }
    let mut latest = std::fs::metadata(source)
        .with_context(|| format!("stat {}", source.display()))?
        .modified()?;
    for dir in compact_paths {
        if let Some(dep_mtime) = max_compact_mtime(dir) {
            if dep_mtime > latest {
                latest = dep_mtime;
            }
        }
    }
    let o = std::fs::metadata(output)
        .with_context(|| format!("stat {}", output.display()))?
        .modified()?;
    Ok(o >= latest)
}

fn max_compact_mtime(dir: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<SystemTime> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let cand = if path.is_dir() {
            max_compact_mtime(&path)
        } else if path.extension().and_then(|e| e.to_str()) == Some("compact") {
            entry.metadata().ok().and_then(|m| m.modified().ok())
        } else {
            None
        };
        if let Some(t) = cand {
            best = Some(best.map_or(t, |cur| cur.max(t)));
        }
    }
    best
}

pub(crate) fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn compact_root() -> Option<PathBuf> {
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
