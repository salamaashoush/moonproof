//! Compactc invocation, shared by the moonproof CLI and the
//! codegen-build helper. Single source of truth for "where is
//! compactc, how do I run it, and how do I tell if its output is
//! stale".
//!
//! Toolchain lookup: `$PATH`, then the active toolchain selected by
//! `moonproof toolchain use` (`~/.compact/active-version`), then the
//! most recently installed version under `~/.compact/versions/`.
//! Releases install binaries at `<version>/<triple>/compactc`; older
//! layouts dropped them at the version root — both shapes are tried.
//!
//! moonproof runs the official compactc and lifts its stock output
//! (`contract/index.js` + `compiler/contract-info.json`) into
//! `contract.mpir`; nothing here needs a patched compiler.

use std::ffi::OsString;
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::SystemTime;

use anyhow::{anyhow, bail, Context, Result};

pub mod remediation;
pub mod tools;
pub use remediation::{remediate_compiler_diagnostic, remediate_privacy_rule, RemediationHint};
pub use tools::{
    check_source_with_options, fixup_source, format_source, format_text, parse_vscode_diagnostics,
    resolve_fixup_compact, resolve_format_compact, resolve_tool_binary, CheckOutput,
    CompilerDiagnostic, DiagnosticSeverity, FixupOptions, FormatOptions,
};

const COMPACT_DIR: &str = ".compact";

/// compactc rejected a source. A diagnostic in the source itself names it
/// by the path it was compiled from; one in an imported file keeps the
/// name compactc gave it.
#[derive(Debug)]
pub struct CompileFailed {
    pub status: ExitStatus,
    pub diagnostics: Vec<CompilerDiagnostic>,
}

impl fmt::Display for CompileFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "compactc exited with status {}", self.status)?;
        for d in &self.diagnostics {
            let file = d.file.as_deref().unwrap_or("<input>");
            write!(f, "\n  {file}:{}:{}: {}", d.line, d.column, d.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for CompileFailed {}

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

/// Options forwarded to `compactc` when compiling `.compact` sources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// Additional search directories passed via `--compact-path` (prepended
    /// ahead of any `COMPACT_PATH` environment variable entries).
    pub compact_paths: Vec<PathBuf>,
    /// Forward `--skip-zk` to skip proving key generation (useful for fast
    /// typechecking or stock JS-only lifts).
    pub skip_zk: bool,
    /// Capture compactc's output instead of passing it through; a failed
    /// compile then carries it in its error.
    pub quiet: bool,
    /// The compactc to run; [`resolve_compactc`] picks one when unset.
    pub compactc: Option<PathBuf>,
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
    let out = compactc_command(&compactc)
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

/// Compile `<source>.compact` into `<out_dir>/` with compactc when its
/// stock output (`contract/index.js`) is missing or older than the
/// source. Returns whether a fresh compile happened, the output was
/// already up-to-date, or the source was missing (skip).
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
    if out_dir.join(TYPED_IR_FILE).is_file()
        && !lacks_wanted_keys(out_dir, options)
        && up_to_date_with_deps(source, &stock_index_js(out_dir), &options.compact_paths)?
    {
        return Ok(CompileOutcome::UpToDate);
    }
    run_compactc(source, out_dir, options)?;
    Ok(CompileOutcome::Compiled)
}

/// The pass whose printed output is the typed program compactc prints
/// `contract/index.js` from.
const TYPED_IR_PASS: &str = "prepare-for-typescript";

pub use moonproof_compact_lift::TYPED_IR_FILE;

/// Run the resolved compactc on `source`, emitting into `out_dir`, and
/// keep the typed program from its `--trace-passes` transcript in
/// [`TYPED_IR_FILE`].
fn run_compactc(source: &Path, out_dir: &Path, options: &CompileOptions) -> Result<()> {
    let compactc = options
        .compactc
        .clone()
        .or_else(resolve_compactc)
        .ok_or_else(|| {
            anyhow!(
                "no `compactc` on PATH and no `moonproof toolchain` version active — \
             install one with `moonproof toolchain install`",
            )
        })?;
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    // Keys from an earlier compile belong to the circuits as they were
    // then; a compile without keys must not leave them looking current.
    let keys = out_dir.join("keys");
    if options.skip_zk && keys.exists() {
        std::fs::remove_dir_all(&keys).with_context(|| format!("remove {}", keys.display()))?;
    }
    let mut cmd = compactc_command(&compactc);
    cmd.arg("--trace-passes").arg("--vscode");
    if options.skip_zk {
        cmd.arg("--skip-zk");
    }
    if let Some(compact_path) = build_compact_path(&options.compact_paths)? {
        cmd.arg("--compact-path").arg(compact_path);
    }
    cmd.arg(source).arg(out_dir);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    // Echoed as it comes (key generation reports progress there) and kept
    // for the diagnostics of a failure.
    let stderr = child.stderr.take().map(|pipe| {
        let quiet = options.quiet;
        std::thread::spawn(move || {
            let mut kept = String::new();
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if !quiet {
                    let _ = writeln!(std::io::stderr(), "{line}");
                }
                kept.push_str(&line);
                kept.push('\n');
            }
            kept
        })
    });
    let out = child
        .wait_with_output()
        .with_context(|| format!("waiting for {}", compactc.display()))?;
    let stderr = stderr.map_or_default(|t| t.join().unwrap_or_default());
    if !out.status.success() {
        let messages = if stderr.trim().is_empty() {
            compiler_messages(&String::from_utf8_lossy(&out.stdout)).to_owned()
        } else {
            stderr
        };
        return Err(compile_failed(source, out.status, &messages).into());
    }
    keep_typed_ir(out_dir, &out.stdout)?;
    if lacks_wanted_keys(out_dir, options) {
        bail!(
            "compactc produced no proving keys: it generates them with `zkir-v3`, which is \
             not beside {} — reinstall the toolchain (`moonproof toolchain install <version> \
             --force`), or build with `--skip-zk`",
            compactc.display()
        );
    }
    Ok(())
}

fn compile_failed(source: &Path, status: ExitStatus, messages: &str) -> CompileFailed {
    let mut diagnostics = parse_vscode_diagnostics(messages);
    let name = source.file_name().map(|n| n.to_string_lossy());
    for d in &mut diagnostics {
        if d.file.is_none() || d.file.as_deref() == name.as_deref() {
            d.file = Some(source.display().to_string());
        }
    }
    if diagnostics.is_empty() {
        let text = messages.trim();
        diagnostics.push(CompilerDiagnostic {
            file: Some(source.display().to_string()),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Error,
            message: if text.is_empty() {
                format!("compactc exited with status {status}")
            } else {
                text.to_owned()
            },
        });
    }
    CompileFailed {
        status,
        diagnostics,
    }
}

/// Write the typed program from a successful `compactc --trace-passes`
/// run's stdout into `out_dir`'s [`TYPED_IR_FILE`], which every lift
/// reads.
///
/// # Errors
///
/// When the transcript holds no typed program or the file cannot be
/// written.
pub fn keep_typed_ir(out_dir: &Path, stdout: &[u8]) -> Result<()> {
    let transcript = String::from_utf8_lossy(stdout);
    let typed = pass_section(&transcript, TYPED_IR_PASS).ok_or_else(|| {
        anyhow!("compactc printed no `{TYPED_IR_PASS}` pass under --trace-passes")
    })?;
    let typed_path = out_dir.join(TYPED_IR_FILE);
    if let Some(dir) = typed_path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    std::fs::write(&typed_path, typed).with_context(|| format!("write {}", typed_path.display()))
}

/// What compactc printed to stdout before its `--trace-passes`
/// transcript: its own messages.
#[must_use]
pub fn compiler_messages(stdout: &str) -> &str {
    let end = stdout
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .chain(std::iter::once(0))
        .filter(|&i| is_pass_header(stdout[i..].lines().next().unwrap_or_default()))
        .min()
        .unwrap_or(stdout.len());
    &stdout[..end]
}

/// A transcript's pass header: a pass name alone on its line, `name:`.
fn is_pass_header(line: &str) -> bool {
    line.strip_suffix(':').is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// The text compactc printed under `<pass>:` in a `--trace-passes`
/// transcript, up to the next pass header.
fn pass_section<'a>(transcript: &'a str, pass: &str) -> Option<&'a str> {
    let header = format!("{pass}:");
    let mut offset = 0;
    let mut start = None;
    for line in transcript.split_inclusive('\n') {
        let text = line.trim_end_matches('\n');
        match start {
            None if text == header => start = Some(offset + line.len()),
            Some(s) if is_pass_header(text) => return Some(&transcript[s..offset]),
            _ => {}
        }
        offset += line.len();
    }
    start.map(|s| &transcript[s..])
}

/// Ensure `<out_dir>/contract.mpir` exists and is current: compile
/// `source` with compactc when its stock output is stale, then lift
/// `contract/index.js` + `compiler/contract-info.json` into
/// `contract.mpir` when that is older than the stock output. Without a
/// source, a pre-existing stock output is lifted; without either,
/// returns [`CompileOutcome::NoSource`].
pub fn ensure_mpir(out_dir: &Path, source: &Path) -> Result<CompileOutcome> {
    ensure_mpir_with_options(out_dir, source, &CompileOptions::default())
}

/// Like [`ensure_mpir`], forwarding [`CompileOptions`] (`--compact-path`,
/// `--skip-zk`) to `compactc` and checking dependency `.compact` freshness.
pub fn ensure_mpir_with_options(
    out_dir: &Path,
    source: &Path,
    options: &CompileOptions,
) -> Result<CompileOutcome> {
    let index_js = stock_index_js(out_dir);
    let mut compiled = false;
    let typed_missing = !out_dir.join(TYPED_IR_FILE).is_file();
    if source.exists()
        && (typed_missing
            || lacks_wanted_keys(out_dir, options)
            || !up_to_date_with_deps(source, &index_js, &options.compact_paths)?)
    {
        run_compactc(source, out_dir, options)?;
        compiled = true;
    }
    if !index_js.is_file() {
        return Ok(CompileOutcome::NoSource);
    }
    let cbor = out_dir.join("contract.mpir");
    if !compiled && up_to_date(&index_js, &cbor)? {
        return Ok(CompileOutcome::UpToDate);
    }
    moonproof_compact_lift::lift_to_cbor(out_dir, &cbor)
        .map_err(|e| anyhow!("lifting compactc output in {}: {e}", out_dir.display()))?;
    Ok(CompileOutcome::Compiled)
}

/// An output compiled with `--skip-zk` (circuits in `zkir/`, no `keys/`)
/// when this compile wants proving keys: it has to be compiled again.
fn lacks_wanted_keys(out_dir: &Path, options: &CompileOptions) -> bool {
    !options.skip_zk
        && !has_files_with(&out_dir.join("keys"), &["verifier"])
        && has_files_with(&out_dir.join("zkir"), &["zkir", "bzkir"])
}

fn has_files_with(dir: &Path, extensions: &[&str]) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut entries| {
        entries.any(|e| {
            e.is_ok_and(|e| {
                e.path()
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| extensions.contains(&x))
            })
        })
    })
}

/// The stock compactc emit's entry module (`<out_dir>/contract/index.js`).
fn stock_index_js(out_dir: &Path) -> PathBuf {
    out_dir.join("contract").join("index.js")
}

/// The compactc release moonproof's lifter is checked against (the
/// official Compact corpus runs on it), installed when a project pins
/// none and none is installed.
pub const SUPPORTED_COMPACTC: &str = "0.37.0";

/// The installed compactc of exactly `version`, if any.
#[must_use]
pub fn compactc_for_version(version: &str) -> Option<PathBuf> {
    compactc_in_version(version)
}

/// How to run the compactc at `compactc`. A release ships `compactc` as
/// a bash wrapper that puts its own directory on `PATH` (where compactc
/// finds `zkir-v3`) and execs `compactc.bin`; this does the same without
/// bash, which a minimal Linux such as Alpine does not have.
#[must_use]
pub fn compactc_command(compactc: &Path) -> Command {
    let (program, path) = compactc_program(compactc);
    let mut cmd = Command::new(program);
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    cmd
}

/// The executable [`compactc_command`] runs for `compactc`, and the
/// `PATH` it runs with, for callers building their own command (tokio).
#[must_use]
pub fn compactc_program(compactc: &Path) -> (PathBuf, Option<OsString>) {
    let Some(dir) = compactc.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return (compactc.to_path_buf(), None);
    };
    let real = dir.join("compactc.bin");
    let program = if real.is_file() {
        real
    } else {
        compactc.to_path_buf()
    };
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .ok();
    (program, path)
}

/// Returns the resolved compactc binary path, or `None` if none is
/// installed.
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

/// Where compactc toolchains are installed: `$COMPACT_DIR`, as the
/// official `compact` tool reads it, else `~/.compact`.
#[must_use]
pub fn compact_root() -> Option<PathBuf> {
    match std::env::var_os("COMPACT_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(dirs::home_dir()?.join(COMPACT_DIR)),
    }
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
mod transcript_tests {
    use super::*;

    const TRACE: &str = "warning: something\ninfer-types:\n(program (a))\nprepare-for-typescript:\n(program\n  (b 1))\nprint-typescript:\n(program (c))\n";

    #[test]
    fn finds_one_pass_and_the_messages_before_the_trace() {
        assert_eq!(
            pass_section(TRACE, TYPED_IR_PASS),
            Some("(program\n  (b 1))\n")
        );
        assert_eq!(pass_section(TRACE, "missing-pass"), None);
        assert_eq!(compiler_messages(TRACE), "warning: something\n");
        assert_eq!(compiler_messages("only messages\n"), "only messages\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_failed_compile_names_its_own_source_by_path() {
        use std::os::unix::process::ExitStatusExt;
        let source = Path::new("/p/contracts/counter.compact");
        let failed = compile_failed(
            source,
            ExitStatus::from_raw(255 << 8),
            "Exception: counter.compact line 14 char 41: unbound identifier x\n\
             Exception: lib.compact line 2 char 1: bad import\n",
        );
        let at: Vec<_> = failed
            .diagnostics
            .iter()
            .map(|d| {
                (
                    d.file.as_deref().unwrap_or(""),
                    d.line,
                    d.column,
                    d.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            at,
            [
                (
                    "/p/contracts/counter.compact",
                    14,
                    41,
                    "unbound identifier x"
                ),
                ("lib.compact", 2, 1, "bad import"),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_compile_without_diagnostics_keeps_what_compactc_said() {
        use std::os::unix::process::ExitStatusExt;
        let failed = compile_failed(
            Path::new("/p/c.compact"),
            ExitStatus::from_raw(1 << 8),
            "out of memory\n",
        );
        assert_eq!(failed.diagnostics.len(), 1);
        assert_eq!(failed.diagnostics[0].message, "out of memory");
        assert_eq!(failed.diagnostics[0].file.as_deref(), Some("/p/c.compact"));
    }

    #[test]
    fn lift_produces_mpir_from_stock_output() {
        // The predicate_registry fixture ships the stock `contract/
        // index.js` + `compiler/contract-info.json`; lifting them must
        // produce a byte-decodable contract.mpir.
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
        for rel in ["compiler/contract-info.json", TYPED_IR_FILE] {
            std::fs::copy(dir.join(rel), tmp.join(rel)).unwrap();
        }

        let outcome = ensure_mpir(&tmp, &tmp.join("missing.compact")).unwrap();
        assert_eq!(outcome, CompileOutcome::Compiled);
        let cbor = std::fs::read(tmp.join("contract.mpir")).unwrap();
        assert!(!cbor.is_empty(), "lifted contract.mpir is empty");
        // Second call is a no-op (already current).
        assert_eq!(
            ensure_mpir(&tmp, &tmp.join("missing.compact")).unwrap(),
            CompileOutcome::UpToDate
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
