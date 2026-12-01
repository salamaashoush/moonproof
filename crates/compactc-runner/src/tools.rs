//! Native Compact toolchain wrappers (`format-compact`, `fixup-compact`, and
//! `compactc --skip-zk --vscode` diagnostics) shared by the CLI and LSP.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::{build_compact_path, compact_root, resolve_compactc, which, CompileOptions};

/// Options forwarded to `format-compact`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatOptions {
    /// Target line length (`--line-length <n>`; upstream default is 100).
    pub line_length: Option<u32>,
}

/// Options forwarded to `fixup-compact`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixupOptions {
    /// Forward `--update-Uint-ranges` to adjust constant `Uint` range bounds.
    pub update_uint_ranges: bool,
    /// Target line length (`--line-length <n>`; upstream default is 100).
    pub line_length: Option<u32>,
    /// Extra search directories prepended to `COMPACT_PATH` via `--compact-path`.
    pub compact_paths: Vec<PathBuf>,
}

/// Severity of a diagnostic emitted by `compactc`, `format-compact`, or `fixup-compact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// One parsed diagnostic line from `--vscode` compiler/formatter output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerDiagnostic {
    /// Source filename reported by the compiler, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// 1-based line number (defaults to 1 when omitted).
    pub line: u32,
    /// 1-based character column (defaults to 1 when omitted).
    pub column: u32,
    pub severity: DiagnosticSeverity,
    pub message: String,
}

/// Outcome of running `compactc --skip-zk --vscode` for editor/CI typechecking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutput {
    pub success: bool,
    pub diagnostics: Vec<CompilerDiagnostic>,
    pub raw_stderr: String,
}

/// Resolve the native `format-compact` binary.
#[must_use]
pub fn resolve_format_compact() -> Option<PathBuf> {
    resolve_tool_binary("format-compact")
}

/// Resolve the native `fixup-compact` binary.
#[must_use]
pub fn resolve_fixup_compact() -> Option<PathBuf> {
    resolve_tool_binary("fixup-compact")
}

/// Resolve a sibling Compact toolchain binary (`format-compact`, `fixup-compact`,
/// etc.). Search order:
/// 1. `$PATH`
/// 2. Active toolchain version (`~/.compact/active-version`)
/// 3. Matching upstream base version when the active version is a fork build
///    (e.g. `0.36.1-runtime-ir.1` → `0.36.1`, since fork releases ship only
///    `compactc.bin` + `zkir-v3`)
/// 4. Newest installed version under `~/.compact/versions/` containing the tool.
#[must_use]
pub fn resolve_tool_binary(bin: &str) -> Option<PathBuf> {
    if let Some(p) = which(bin) {
        return Some(p);
    }
    let root = compact_root()?;
    if let Ok(raw) = std::fs::read_to_string(root.join("active-version")) {
        let active = raw.trim();
        if !active.is_empty() {
            if let Some(p) = tool_in_version(&root, active, bin) {
                return Some(p);
            }
            if let Some(base) = base_upstream_version(active) {
                if let Some(p) = tool_in_version(&root, base, bin) {
                    return Some(p);
                }
            }
        }
    }
    let versions_dir = root.join("versions");
    let mut entries: Vec<_> = std::fs::read_dir(&versions_dir)
        .ok()?
        .filter_map(std::result::Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
        .into_iter()
        .rev()
        .find_map(|v| tool_in_version(&root, &v, bin))
}

/// Extract the upstream semver base from a fork toolchain version string
/// (e.g. `"0.36.1-runtime-ir.1"` → `Some("0.36.1")`).
#[must_use]
pub fn base_upstream_version(version: &str) -> Option<&str> {
    let (base, suffix) = version.split_once('-')?;
    if !base.is_empty() && !suffix.is_empty() {
        Some(base)
    } else {
        None
    }
}

fn tool_in_version(compact_root: &Path, version: &str, bin: &str) -> Option<PathBuf> {
    let version_dir = compact_root.join("versions").join(version);
    let direct = version_dir.join(bin);
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(&version_dir).ok()? {
        let Ok(entry) = entry else { continue };
        let cand = entry.path().join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Format a `.compact` source file using native `format-compact`, returning
/// the reformatted source without modifying the file on disk.
///
/// # Errors
///
/// Fails if `format-compact` is not installed or reports a parse error.
pub fn format_source(source: &Path, options: &FormatOptions) -> Result<String> {
    let bin = resolve_format_compact().ok_or_else(|| {
        anyhow!(
            "no `format-compact` binary found on PATH or under ~/.compact/versions/ — \
             install an upstream Compact toolchain via `moonproof toolchain install <version>`"
        )
    })?;
    let mut cmd = Command::new(&bin);
    cmd.arg("--vscode");
    if let Some(len) = options.line_length {
        cmd.arg("--line-length").arg(len.to_string());
    }
    let out = cmd
        .arg(source)
        .output()
        .with_context(|| format!("invoking {}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        bail!(
            "format-compact failed for {}: {}",
            source.display(),
            if detail.is_empty() {
                format!("exit status {}", out.status)
            } else {
                detail
            }
        );
    }
    String::from_utf8(out.stdout).context("format-compact emitted non-UTF-8 output")
}

/// Format in-memory Compact source text using native `format-compact` via a
/// temporary `.compact` file (used by `--stdin` and LSP `textDocument/formatting`).
///
/// # Errors
///
/// Propagates temp-file I/O or `format-compact` errors.
pub fn format_text(text: &str, options: &FormatOptions) -> Result<String> {
    let dir = tempfile::tempdir().context("creating temp dir for format-compact")?;
    let path = dir.path().join("buffer.compact");
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    format_source(&path, options)
}

/// Run native `fixup-compact` on a `.compact` source file, returning the
/// migrated & formatted source without modifying the file on disk.
///
/// # Errors
///
/// Fails if `fixup-compact` is not installed or exits non-zero.
pub fn fixup_source(source: &Path, options: &FixupOptions) -> Result<String> {
    let bin = resolve_fixup_compact().ok_or_else(|| {
        anyhow!(
            "no `fixup-compact` binary found on PATH or under ~/.compact/versions/ — \
             install an upstream Compact toolchain via `moonproof toolchain install <version>`"
        )
    })?;
    let mut cmd = Command::new(&bin);
    cmd.arg("--vscode");
    if options.update_uint_ranges {
        cmd.arg("--update-Uint-ranges");
    }
    if let Some(len) = options.line_length {
        cmd.arg("--line-length").arg(len.to_string());
    }
    if let Some(compact_path) = build_compact_path(&options.compact_paths)? {
        cmd.arg("--compact-path").arg(compact_path);
    }
    let out = cmd
        .arg(source)
        .output()
        .with_context(|| format!("invoking {}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        bail!(
            "fixup-compact failed for {}: {}",
            source.display(),
            if detail.is_empty() {
                format!("exit status {}", out.status)
            } else {
                detail
            }
        );
    }
    String::from_utf8(out.stdout).context("fixup-compact emitted non-UTF-8 output")
}

/// Run `compactc --skip-zk --vscode` on `source`, capturing diagnostics without
/// treating compiler errors as a Rust `Err`.
///
/// # Errors
///
/// Fails only if `compactc` is missing or spawning/IO fails.
pub fn check_source_with_options(
    source: &Path,
    out_dir: &Path,
    options: &CompileOptions,
) -> Result<CheckOutput> {
    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "no `compactc` found on PATH or under ~/.compact/versions/ — \
             install one via `moonproof toolchain install <version>`"
        )
    })?;
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let mut cmd = Command::new(&compactc);
    cmd.arg("--skip-zk").arg("--vscode");
    if let Some(compact_path) = build_compact_path(&options.compact_paths)? {
        cmd.arg("--compact-path").arg(compact_path);
    }
    let out = cmd
        .arg(source)
        .arg(out_dir)
        .output()
        .with_context(|| format!("invoking {}", compactc.display()))?;

    let raw_stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let raw_stdout = String::from_utf8_lossy(&out.stdout);
    let combined = if raw_stderr.trim().is_empty() {
        raw_stdout.as_ref()
    } else {
        raw_stderr.as_str()
    };
    let mut diagnostics = parse_vscode_diagnostics(combined);
    if !out.status.success() && diagnostics.is_empty() {
        let trimmed = combined.trim();
        let msg = if trimmed.is_empty() {
            format!("compactc exited with status {}", out.status)
        } else {
            trimmed.to_owned()
        };
        diagnostics.push(CompilerDiagnostic {
            file: source.file_name().map(|n| n.to_string_lossy().into_owned()),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Error,
            message: msg,
        });
    }
    Ok(CheckOutput {
        success: out.status.success(),
        diagnostics,
        raw_stderr,
    })
}

/// Parse single-line `--vscode` output from `compactc`, `format-compact`, or
/// `fixup-compact` into structured [`CompilerDiagnostic`] values.
///
/// Recognizes lines of the form:
/// - `Exception: <file> line <L> char <C>: <message>`
/// - `Warning: <file> line <L> char <C>: <message>`
/// - `Exception: <message>` / `Warning: <message>` (without location)
#[must_use]
pub fn parse_vscode_diagnostics(output: &str) -> Vec<CompilerDiagnostic> {
    let mut out = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (severity, rest) = if let Some(r) = line.strip_prefix("Exception:") {
            (DiagnosticSeverity::Error, r.trim())
        } else if let Some(r) = line.strip_prefix("Warning:") {
            (DiagnosticSeverity::Warning, r.trim())
        } else {
            continue;
        };

        if let Some((loc, msg)) = split_location_prefix(rest) {
            out.push(CompilerDiagnostic {
                file: loc.file,
                line: loc.line,
                column: loc.column,
                severity,
                message: msg.to_owned(),
            });
        } else if !rest.is_empty() {
            out.push(CompilerDiagnostic {
                file: None,
                line: 1,
                column: 1,
                severity,
                message: rest.to_owned(),
            });
        }
    }
    out
}

struct ParsedLocation {
    file: Option<String>,
    line: u32,
    column: u32,
}

fn split_location_prefix(rest: &str) -> Option<(ParsedLocation, &str)> {
    // Expected: "<file> line <L> char <C>: <message>" (or "line <L> char <C>: <message>")
    let line_marker = " line ";
    let (file_part, after_line) = if let Some(idx) = rest.find(line_marker) {
        let file = rest[..idx].trim();
        let file_opt = if file.is_empty() {
            None
        } else {
            Some(file.to_owned())
        };
        (file_opt, &rest[idx + line_marker.len()..])
    } else {
        let after = rest.strip_prefix("line ")?;
        (None, after)
    };

    let char_marker = " char ";
    let char_idx = after_line.find(char_marker)?;
    let line_num: u32 = after_line[..char_idx].trim().parse().ok()?;
    let after_char = &after_line[char_idx + char_marker.len()..];
    let colon_idx = after_char.find(':')?;
    let col_num: u32 = after_char[..colon_idx].trim().parse().ok()?;
    let message = after_char[colon_idx + 1..].trim();

    Some((
        ParsedLocation {
            file: file_part,
            line: line_num.max(1),
            column: col_num.max(1),
        },
        message,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_upstream_version_strips_fork_suffix() {
        assert_eq!(base_upstream_version("0.36.1-runtime-ir.1"), Some("0.36.1"));
        assert_eq!(base_upstream_version("0.36.1"), None);
        assert_eq!(base_upstream_version("-bad"), None);
    }

    #[test]
    fn parses_real_compactc_vscode_diagnostics() {
        let stderr = "\
Exception: bad1.compact line 6 char 3: potential witness-value disclosure must be declared
Exception: bad2.compact line 4 char 10: Bytes<4> is an invalid right operand type
Warning: old.compact line 12 char 5: Uint range upper bound adjusted
Exception: generic compiler failure without location
";
        let diags = parse_vscode_diagnostics(stderr);
        assert_eq!(diags.len(), 4);

        assert_eq!(diags[0].file.as_deref(), Some("bad1.compact"));
        assert_eq!(diags[0].line, 6);
        assert_eq!(diags[0].column, 3);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert!(diags[0].message.contains("disclosure"));

        assert_eq!(diags[1].file.as_deref(), Some("bad2.compact"));
        assert_eq!(diags[1].line, 4);
        assert_eq!(diags[1].column, 10);

        assert_eq!(diags[2].file.as_deref(), Some("old.compact"));
        assert_eq!(diags[2].line, 12);
        assert_eq!(diags[2].column, 5);
        assert_eq!(diags[2].severity, DiagnosticSeverity::Warning);

        assert_eq!(diags[3].file, None);
        assert_eq!(diags[3].line, 1);
        assert_eq!(diags[3].column, 1);
        assert_eq!(
            diags[3].message,
            "generic compiler failure without location"
        );
    }

    #[test]
    fn real_format_text_formats_compact_source_when_installed() {
        if resolve_format_compact().is_none() {
            return;
        }
        let messy = "pragma language_version >= 0.28;\nimport CompactStandardLibrary;\nexport circuit inc(x:Uint<16>):Uint<16>{return (x+1) as Uint<16>;}\n";
        let formatted = format_text(messy, &FormatOptions::default()).expect("format_text");
        assert!(formatted.contains("export circuit inc("), "{formatted}");
        assert!(formatted.contains("return"), "{formatted}");
        // Idempotent second pass.
        let again = format_text(&formatted, &FormatOptions::default()).expect("second pass");
        assert_eq!(formatted, again);
    }

    #[test]
    fn real_check_source_reports_type_error_diagnostic_when_installed() {
        if resolve_compactc().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bad.compact");
        std::fs::write(
            &src,
            "pragma language_version >= 0.28;\nimport CompactStandardLibrary;\nexport circuit broken(x: Uint<16>): Uint<16> {\n  return x + \"nope\";\n}\n",
        )
        .unwrap();
        let out =
            check_source_with_options(&src, &dir.path().join("out"), &CompileOptions::default())
                .expect("check_source");
        assert!(!out.success);
        assert_eq!(out.diagnostics.first().map(|d| d.line), Some(4));
        assert_eq!(
            out.diagnostics.first().map(|d| d.severity),
            Some(DiagnosticSeverity::Error)
        );
    }
}
