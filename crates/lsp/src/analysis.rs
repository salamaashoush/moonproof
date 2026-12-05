//! Compiler + live static privacy audit + `.moonproof-profile` + package
//! resolution engine backing `moonproof lsp`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moonproof_compactc_runner::{
    build_compact_path, check_source_with_options, parse_vscode_diagnostics, resolve_compactc,
    CompileOptions, DiagnosticSeverity as CompilerSeverity,
};
use moonproof_config::paths::deps_dir;
use moonproof_config::schema::Config;
use moonproof_contracts::audit::{audit_ir, Severity as AuditSeverity, StaticAuditOptions};
use moonproof_ir::MoonIr;
use serde::Deserialize;
use tower_lsp_server::ls_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString, Uri,
};
use tree_sitter::Tree;

use crate::line_index::LineIndex;
use crate::syntax::{
    find_privacy_sink_range, flatten_symbols, snap_compiler_range, CompactSymbol, CompactSymbolKind,
};

/// Discovered Moonproof project context for a `.compact` document.
#[derive(Debug, Clone, Default)]
pub struct ProjectContext {
    pub root: Option<PathBuf>,
    pub compact_paths: Vec<PathBuf>,
    pub audit_allow: Vec<String>,
}

/// Cached circuit cost summary loaded from `<project>/.moonproof-profile`.
#[derive(Debug, Clone, PartialEq)]
pub struct CircuitProfileHint {
    pub k: u8,
    pub rows: u64,
    pub domain_size: u64,
    pub utilization_pct: f64,
    pub cliff_warning: bool,
}

/// Locate the nearest `moonproof.toml` ancestor for `source_path` and collect
/// `COMPACT_PATH` search dirs + `[audit] allow` entries.
#[must_use]
pub fn discover_project(source_path: &Path) -> ProjectContext {
    let mut dir = source_path.parent();
    while let Some(cur) = dir {
        let manifest = cur.join("moonproof.toml");
        if manifest.is_file() {
            let mut ctx = ProjectContext {
                root: Some(cur.to_path_buf()),
                compact_paths: Vec::new(),
                audit_allow: Vec::new(),
            };
            let deps = deps_dir(cur);
            if deps.is_dir() {
                ctx.compact_paths.push(deps);
            }
            if let Ok(raw) = std::fs::read_to_string(&manifest) {
                if let Ok(cfg) = toml::from_str::<Config>(&raw) {
                    if let Some(audit) = cfg.audit {
                        ctx.audit_allow = audit.allow;
                    }
                }
            }
            return ctx;
        }
        dir = cur.parent();
    }
    ProjectContext::default()
}

/// Run `compactc --skip-zk --vscode` on `text` (preserving sibling relative
/// `.compact` files in a scratch dir when unsaved), then run static IR privacy
/// auditing (`MP001`–`MP005`) if compilation succeeds.
#[must_use]
pub fn analyze_document(
    uri: &Uri,
    source_path: &Path,
    text: &str,
    index: &LineIndex,
    tree: Option<&Tree>,
    symbols: &[CompactSymbol],
) -> Vec<Diagnostic> {
    let project = discover_project(source_path);
    let Ok(scratch) = tempfile::tempdir() else {
        return Vec::new();
    };

    let disk_matches = std::fs::read_to_string(source_path).is_ok_and(|disk| disk == text);

    let compile_target = if disk_matches && source_path.is_file() {
        source_path.to_path_buf()
    } else {
        let src_dir = scratch.path().join("src");
        if std::fs::create_dir_all(&src_dir).is_err() {
            return Vec::new();
        }
        if let Some(parent) = source_path.parent() {
            let _ = copy_compact_siblings(parent, &src_dir);
        }
        let file_name = source_path
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("contract.compact"));
        let target = src_dir.join(file_name);
        if std::fs::write(&target, text).is_err() {
            return Vec::new();
        }
        target
    };

    let out_dir = scratch.path().join("out");
    let options = CompileOptions {
        compact_paths: project.compact_paths.clone(),
        skip_zk: true,
        ..CompileOptions::default()
    };

    let Ok(check) = check_source_with_options(&compile_target, &out_dir, &options) else {
        return Vec::new();
    };

    let mut diagnostics = Vec::new();
    for diag in &check.diagnostics {
        let range = snap_compiler_range(text, index, tree, diag.line, diag.column);
        diagnostics.push(Diagnostic {
            range,
            severity: Some(match diag.severity {
                CompilerSeverity::Error => DiagnosticSeverity::ERROR,
                CompilerSeverity::Warning => DiagnosticSeverity::WARNING,
            }),
            code: None,
            code_description: None,
            source: Some("compactc".to_owned()),
            message: diag.message.clone(),
            related_information: None,
            tags: None,
            data: None,
        });
    }

    if check.success {
        append_privacy_diagnostics(
            uri,
            source_path,
            text,
            index,
            tree,
            symbols,
            &out_dir,
            project.audit_allow,
            &mut diagnostics,
        );
    }

    diagnostics
}

/// Async, cancellation-safe compiler + static privacy audit runner using
/// `tokio::process::Command::kill_on_drop(true)`.
///
/// When a user types rapidly and the LSP aborts the previous debounced task,
/// dropping the child handle kills the in-flight `compactc` OS process
/// immediately — preventing CPU pile-up.
pub async fn analyze_document_async(
    uri: Uri,
    source_path: PathBuf,
    text: String,
    index: LineIndex,
    symbols: Vec<CompactSymbol>,
    project: ProjectContext,
) -> Vec<Diagnostic> {
    let Some(compactc) = resolve_compactc() else {
        return Vec::new();
    };
    let Ok(scratch) = tempfile::tempdir() else {
        return Vec::new();
    };

    let Some(compile_target) = prepare_compile_target(&source_path, &text, scratch.path()) else {
        return Vec::new();
    };

    let out_dir = scratch.path().join("out");
    if std::fs::create_dir_all(&out_dir).is_err() {
        return Vec::new();
    }

    let (program, path) = moonproof_compactc_runner::compactc_program(&compactc);
    let mut cmd = tokio::process::Command::new(program);
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    cmd.arg("--skip-zk")
        .arg("--vscode")
        .arg("--trace-passes")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Ok(Some(compact_path)) = build_compact_path(&project.compact_paths) {
        cmd.arg("--compact-path").arg(compact_path);
    }
    cmd.arg(&compile_target).arg(&out_dir);

    let Ok(output) = cmd.output().await else {
        return Vec::new();
    };

    let tree = crate::syntax::parse_compact(&text);
    let mut diagnostics =
        compiler_output_to_diagnostics(&output, &source_path, &text, &index, tree.as_ref());

    let typed = output.status.success()
        && moonproof_compactc_runner::keep_typed_ir(&out_dir, &output.stdout)
            .inspect_err(|e| tracing::warn!("privacy audit skipped: {e:#}"))
            .is_ok();
    if typed {
        append_privacy_diagnostics(
            &uri,
            &source_path,
            &text,
            &index,
            tree.as_ref(),
            &symbols,
            &out_dir,
            project.audit_allow,
            &mut diagnostics,
        );
    }

    diagnostics
}

fn prepare_compile_target(source_path: &Path, text: &str, scratch_root: &Path) -> Option<PathBuf> {
    let disk_matches = std::fs::read_to_string(source_path).is_ok_and(|disk| disk == text);
    if disk_matches && source_path.is_file() {
        return Some(source_path.to_path_buf());
    }
    let src_dir = scratch_root.join("src");
    std::fs::create_dir_all(&src_dir).ok()?;
    if let Some(parent) = source_path.parent() {
        let _ = copy_compact_siblings(parent, &src_dir);
    }
    let file_name = source_path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("contract.compact"));
    let target = src_dir.join(file_name);
    std::fs::write(&target, text).ok()?;
    Some(target)
}

fn compiler_output_to_diagnostics(
    output: &std::process::Output,
    source_path: &Path,
    text: &str,
    index: &LineIndex,
    tree: Option<&tree_sitter::Tree>,
) -> Vec<Diagnostic> {
    let raw_stderr = String::from_utf8_lossy(&output.stderr);
    let raw_stdout = String::from_utf8_lossy(&output.stdout);
    let combined = if raw_stderr.trim().is_empty() {
        moonproof_compactc_runner::compiler_messages(&raw_stdout)
    } else {
        raw_stderr.as_ref()
    };
    let mut parsed_diags = parse_vscode_diagnostics(combined);
    if !output.status.success() && parsed_diags.is_empty() {
        let trimmed = combined.trim();
        let msg = if trimmed.is_empty() {
            format!("compactc exited with status {}", output.status)
        } else {
            trimmed.to_owned()
        };
        parsed_diags.push(moonproof_compactc_runner::CompilerDiagnostic {
            file: source_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned()),
            line: 1,
            column: 1,
            severity: CompilerSeverity::Error,
            message: msg,
        });
    }

    parsed_diags
        .iter()
        .map(|diag| Diagnostic {
            range: snap_compiler_range(text, index, tree, diag.line, diag.column),
            severity: Some(match diag.severity {
                CompilerSeverity::Error => DiagnosticSeverity::ERROR,
                CompilerSeverity::Warning => DiagnosticSeverity::WARNING,
            }),
            code: None,
            code_description: None,
            source: Some("compactc".to_owned()),
            message: diag.message.clone(),
            related_information: None,
            tags: None,
            data: None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn append_privacy_diagnostics(
    uri: &Uri,
    source_path: &Path,
    text: &str,
    index: &LineIndex,
    tree: Option<&Tree>,
    symbols: &[CompactSymbol],
    out_dir: &Path,
    allow: Vec<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(ir) = load_mpir(out_dir) else {
        return;
    };
    let contract_name = source_path.file_stem().map_or_else(
        || "contract".to_owned(),
        |s| s.to_string_lossy().into_owned(),
    );
    let audit_opts = StaticAuditOptions {
        allow,
        taint_args: false,
    };
    let report = audit_ir(&contract_name, &ir, &audit_opts);
    let flat = flatten_symbols(symbols);

    for finding in &report.findings {
        let witness_name = finding
            .source
            .strip_prefix("witness:")
            .or_else(|| finding.source.strip_prefix("arg:"))
            .unwrap_or(&finding.source);
        // The lift's own place for the sink when it has one in this file;
        // otherwise (no place, or only the circuit's declaration) the
        // syntax tree's best guess inside the circuit.
        let declaration = ir
            .debug_info
            .as_ref()
            .and_then(|d| d.circuit_spans.get(&finding.circuit));
        let here = finding.span.as_ref().filter(|span| {
            Some(*span) != declaration
                && span.file.as_deref().and_then(|f| Path::new(f).file_name())
                    == source_path.file_name()
        });
        let range = match here {
            Some(span) => snap_compiler_range(text, index, tree, span.start_line, span.start_col),
            None => find_privacy_sink_range(
                text,
                index,
                tree,
                symbols,
                &finding.circuit,
                &finding.rule_id,
                witness_name,
            ),
        };
        let related = flat
            .iter()
            .find(|s| s.kind == CompactSymbolKind::Witness && s.name == witness_name)
            .map(|w| {
                vec![DiagnosticRelatedInformation {
                    location: Location::new(uri.clone(), w.selection_range),
                    message: format!("private witness `{}` declared here", w.name),
                }]
            });
        let allow_key = format!(
            "{}:{}.{}:{witness_name}",
            finding.rule_id, finding.contract, finding.circuit
        );
        let message = format!(
            "{} ({}) — {}\nFix: {}",
            finding.rule_id,
            finding.rule.slug(),
            finding.message,
            finding.remediation
        );
        diagnostics.push(Diagnostic {
            range,
            severity: Some(match finding.severity {
                AuditSeverity::High => DiagnosticSeverity::ERROR,
                AuditSeverity::Medium => DiagnosticSeverity::WARNING,
                AuditSeverity::Low => DiagnosticSeverity::INFORMATION,
            }),
            code: Some(NumberOrString::String(finding.rule_id.clone())),
            code_description: None,
            source: Some("moonproof-audit".to_owned()),
            message,
            related_information: related,
            tags: None,
            data: Some(serde_json::json!({ "allow_key": allow_key })),
        });
    }
}

fn load_mpir(out_dir: &Path) -> Option<MoonIr> {
    let root_cbor = out_dir.join("contract.mpir");
    if root_cbor.is_file() {
        return moonproof_ir::from_path(&root_cbor).ok();
    }
    if out_dir.join("contract").join("index.js").is_file()
        || out_dir.join("contract").join("index.cjs").is_file()
    {
        return moonproof_compact_lift::lift_index_js(out_dir).ok();
    }
    None
}

fn copy_compact_siblings(src_dir: &Path, dst_dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | ".moonproof" | "managed" | "target" | "node_modules"
        ) {
            continue;
        }
        let src = entry.path();
        let dst = dst_dir.join(&name);
        if src.is_dir() {
            std::fs::create_dir_all(&dst)?;
            copy_compact_siblings(&src, &dst)?;
        } else if src.extension().and_then(|e| e.to_str()) == Some("compact") {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    Ok(())
}

/// Resolve an `import "..."` module specifier to an on-disk `.compact` file
/// (trying relative to `source_path` first, then each `COMPACT_PATH` dir).
#[must_use]
pub fn resolve_import_path(source_path: &Path, module_spec: &str) -> Option<PathBuf> {
    let rel = if module_spec.ends_with(".compact") {
        module_spec.to_owned()
    } else {
        format!("{module_spec}.compact")
    };

    if let Some(parent) = source_path.parent() {
        let cand = parent.join(&rel);
        if cand.is_file() {
            return Some(cand.canonicalize().unwrap_or(cand));
        }
    }

    let project = discover_project(source_path);
    for dir in &project.compact_paths {
        let cand = dir.join(&rel);
        if cand.is_file() {
            return Some(cand.canonicalize().unwrap_or(cand));
        }
    }
    None
}

/// Enumerate importable module paths (without `.compact` suffix) available
/// under `.moonproof/deps/` for autocomplete inside `import "..."`.
#[must_use]
pub fn list_package_imports(source_path: &Path) -> Vec<String> {
    let project = discover_project(source_path);
    let mut out = Vec::new();
    for dir in &project.compact_paths {
        collect_rel_compact_modules(dir, dir, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn collect_rel_compact_modules(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rel_compact_modules(root, &path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("compact") {
            if let Ok(rel) = path.strip_prefix(root) {
                let s = rel.to_string_lossy().replace('\\', "/");
                let without_ext = s.strip_suffix(".compact").unwrap_or(&s);
                out.push(without_ext.to_owned());
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct ProfileFile {
    #[serde(default)]
    contracts: BTreeMap<String, ProfileContract>,
}

#[derive(Debug, Deserialize)]
struct ProfileContract {
    #[serde(default)]
    circuits: BTreeMap<String, ProfileCircuit>,
}

#[derive(Debug, Deserialize)]
struct ProfileCircuit {
    k: u8,
    rows: u64,
}

/// Load cached circuit `k` and `rows` hints for `source_path` from
/// `<project>/.moonproof-profile`, when present.
#[must_use]
pub fn load_circuit_profile_hints(source_path: &Path) -> BTreeMap<String, CircuitProfileHint> {
    let project = discover_project(source_path);
    let Some(root) = project.root else {
        return BTreeMap::new();
    };
    let profile_path = root.join(".moonproof-profile");
    let Ok(raw) = std::fs::read_to_string(&profile_path) else {
        return BTreeMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<ProfileFile>(&raw) else {
        return BTreeMap::new();
    };

    let stem = source_path
        .file_stem()
        .map_or_default(|s| s.to_string_lossy().into_owned());
    let Some(contract) = parsed.contracts.get(&stem) else {
        return BTreeMap::new();
    };

    contract
        .circuits
        .iter()
        .map(|(name, c)| {
            let domain_size = 1u64.checked_shl(u32::from(c.k)).unwrap_or(u64::MAX);
            #[allow(clippy::cast_precision_loss)]
            let utilization_pct = if domain_size > 0 {
                (c.rows as f64 / domain_size as f64) * 100.0
            } else {
                0.0
            };
            (
                name.clone(),
                CircuitProfileHint {
                    k: c.k,
                    rows: c.rows,
                    domain_size,
                    utilization_pct,
                    cliff_warning: utilization_pct >= 85.0,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{extract_symbols, parse_compact};

    #[test]
    fn resolves_package_imports_and_lists_completions() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path();
        std::fs::write(
            project.join("moonproof.toml"),
            "[project]\nname = \"demo\"\n",
        )
        .unwrap();
        let oz_access = project.join(".moonproof/deps/openzeppelin/access");
        std::fs::create_dir_all(&oz_access).unwrap();
        let ownable = oz_access.join("Ownable.compact");
        std::fs::write(&ownable, "pragma language_version >= 0.28;\n").unwrap();

        let contract = project.join("contracts/vault.compact");
        std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
        std::fs::write(&contract, "").unwrap();

        let resolved = resolve_import_path(&contract, "openzeppelin/access/Ownable").unwrap();
        assert_eq!(resolved, ownable.canonicalize().unwrap());

        let imports = list_package_imports(&contract);
        assert_eq!(imports, vec!["openzeppelin/access/Ownable".to_owned()]);
    }

    #[test]
    fn loads_profile_hints_from_dot_moonproof_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path();
        std::fs::write(
            project.join("moonproof.toml"),
            "[project]\nname = \"demo\"\n",
        )
        .unwrap();
        std::fs::write(
            project.join(".moonproof-profile"),
            r#"{
              "contracts": {
                "predicate_registry": {
                  "circuits": {
                    "attestAgeGte": { "k": 14, "rows": 16356 }
                  }
                }
              }
            }"#,
        )
        .unwrap();
        let contract = project.join("contracts/predicate_registry.compact");
        std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
        std::fs::write(&contract, "").unwrap();

        let hints = load_circuit_profile_hints(&contract);
        let hint = hints.get("attestAgeGte").expect("hint loaded");
        assert_eq!(hint.k, 14);
        assert_eq!(hint.rows, 16_356);
        assert_eq!(hint.domain_size, 16_384);
        assert!(hint.cliff_warning);
    }

    #[test]
    fn live_analysis_pins_mp001_to_exact_disclose_span_with_related_witness() {
        if moonproof_compactc_runner::resolve_compactc().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("leaky.compact");
        let text = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
witness secret(): Uint<32>;
export circuit leakDirect(): Uint<32> {
  return disclose(secret());
}
";
        std::fs::write(&src, text).unwrap();
        let uri = Uri::from_file_path(&src).unwrap();
        let idx = LineIndex::new(text);
        let tree = parse_compact(text).unwrap();
        let symbols = extract_symbols(text, &idx, &tree);

        let diags = analyze_document(&uri, &src, text, &idx, Some(&tree), &symbols);
        let mp001 = diags
            .iter()
            .find(|d| {
                d.source.as_deref() == Some("moonproof-audit")
                    && matches!(&d.code, Some(NumberOrString::String(c)) if c == "MP001")
            })
            .expect("MP001 diagnostic emitted");
        // Pinned directly to `disclose(secret())` on line 4 (0-based), not line 0!
        assert_eq!(mp001.range.start.line, 4);
        // Related information points back to `witness secret()` on line 2!
        let related = mp001.related_information.as_ref().expect("related info");
        assert_eq!(related[0].location.range.start.line, 2);
        // Carries allow_key for quick-fix code action!
        assert_eq!(
            mp001
                .data
                .as_ref()
                .and_then(|d| d.get("allow_key"))
                .and_then(|v| v.as_str()),
            Some("MP001:leaky.leakDirect:secret")
        );
    }
}
