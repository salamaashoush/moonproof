//! Atomic, token-compact MCP tool definitions and handlers for Midnight Compact.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_compactc_runner::{
    check_source_with_options, fixup_source, format_source, format_text,
    remediate_compiler_diagnostic, remediate_privacy_rule, CompileOptions, DiagnosticSeverity,
    FixupOptions, FormatOptions,
};
use moonproof_contracts::audit::{audit_ir, StaticAuditOptions};
use moonproof_contracts::profile::profile_circuit;
use moonproof_lsp::analysis::{discover_project, list_package_imports};
use moonproof_lsp::cache::WorkspaceCache;
use moonproof_lsp::line_index::LineIndex;
use moonproof_lsp::syntax::{extract_imports, extract_symbols, parse_compact, CompactSymbol};
use moonproof_lsp::workspace::resolve_imported_symbols;
use moonproof_runtime_ir::RuntimeIr;
use serde_json::{json, Value};

use crate::knowledge::lookup_compact_docs;

const MAX_TOOL_OUTPUT_BYTES: usize = 24_000;

/// Metadata for all tools exposed by `moonproof mcp` via `tools/list`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "compact_check",
            "description": "Compile a Midnight Compact contract with `compactc --skip-zk` (auto-wiring COMPACT_PATH from moonproof.toml), attach deterministic error remediation hints, run static ZK privacy audit (MP001-MP005), and compute per-circuit ZK constraint profiles (k, rows, utilization %, cliff warnings) in one atomic call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to a `.compact` file on disk (resolved relative to workspace root if relative)."
                    },
                    "source": {
                        "type": "string",
                        "description": "Optional inline `.compact` source code to check without modifying disk (if `path` is also provided, sibling imports and project COMPACT_PATH are resolved from `path`)."
                    },
                    "include_audit": {
                        "type": "boolean",
                        "description": "Run static MP001-MP005 privacy audit when compilation succeeds (default: true)."
                    },
                    "fail_on": {
                        "type": "string",
                        "enum": ["high", "medium", "low", "none"],
                        "description": "Minimum privacy finding severity that marks `ok: false` (default: `medium`, catching MP001-MP005 high & medium leaks)."
                    },
                    "include_profile": {
                        "type": "boolean",
                        "description": "Compute exact circuit k/rows/headroom profile from ZKIR when compilation succeeds (default: true)."
                    }
                }
            }
        }),
        json!({
            "name": "compact_inspect",
            "description": "Parse a `.compact` file with Tree-sitter and return structured JSON of its circuits, witnesses, ledger ADTs, structs, enums, external contracts, imports, resolved prefixed package exports, and installed `moonproof pkg` modules.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to a `.compact` file on disk."
                    }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "compact_docs",
            "description": "Offline version-matched lookup for Midnight Compact language syntax, stdlib builtins, ledger ADT methods (Counter, Map, Set, MerkleTree, HistoricMerkleTree, disclose, persistentHash, persistentCommit, sendShielded), and privacy rules (MP001-MP005).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Symbol name, privacy rule (e.g. `MP001`), topic (e.g. `cheatsheet`, `privacy`, `profile`), or ADT name (e.g. `HistoricMerkleTree`)."
                    }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "compact_fmt_fixup",
            "description": "Deterministically format a Compact contract with native `format-compact` or migrate legacy Compact syntax with `fixup-compact` (auto-wiring COMPACT_PATH).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to a `.compact` file on disk."
                    },
                    "source": {
                        "type": "string",
                        "description": "Optional inline `.compact` source to format without disk writes."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["fmt", "fixup"],
                        "description": "Operation mode: `fmt` (default) or `fixup`."
                    },
                    "update_uint_ranges": {
                        "type": "boolean",
                        "description": "When mode is `fixup`, forward `--update-Uint-ranges` (default: false)."
                    },
                    "apply": {
                        "type": "boolean",
                        "description": "Write formatted/migrated output back to `path` in place (default: false)."
                    }
                }
            }
        }),
        json!({
            "name": "compact_test",
            "description": "Run fast zero-Docker in-memory Compact contract tests via `moonproof test`, optionally capturing revert execution traces (`trace: true`), IR branch/assert coverage (`coverage: true`), and runtime privacy audit (`privacy_audit: 'fail'|'report'`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": {
                        "type": "string",
                        "description": "Project directory containing `moonproof.toml` (defaults to current workspace)."
                    },
                    "filter": {
                        "type": "string",
                        "description": "Optional test name filter passed to `moonproof test --filter`."
                    },
                    "trace": {
                        "type": "boolean",
                        "description": "Enable circuit/witness/ledger execution traces (`-vv`) to pinpoint revert causes (default: false)."
                    },
                    "coverage": {
                        "type": "boolean",
                        "description": "Collect IR circuit/branch/assert coverage (default: false)."
                    },
                    "no_build": {
                        "type": "boolean",
                        "description": "Pass `--no-build` to skip preflight build (fast for TypeScript tests calling `load(\"contracts/...\")`, default: false)."
                    },
                    "privacy_audit": {
                        "type": "string",
                        "enum": ["off", "report", "fail"],
                        "description": "Runtime witness-exposure audit mode (default: `off`)."
                    }
                }
            }
        }),
        json!({
            "name": "compact_profile",
            "description": "Return exact ZK circuit constraint profiles (k, rows, 2^k domain size, headroom, utilization %, near-cliff warnings) from `.moonproof-profile` or a fresh `moonproof profile --json` run.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": {
                        "type": "string",
                        "description": "Project directory containing `moonproof.toml` (defaults to current workspace)."
                    },
                    "refresh": {
                        "type": "boolean",
                        "description": "Re-run `moonproof profile --json` instead of reading cached `.moonproof-profile` (default: false)."
                    }
                }
            }
        }),
    ]
}

/// Dispatch an MCP `tools/call` invocation and return structured JSON output.
///
/// # Errors
///
/// Returns an error if arguments are missing/invalid or the requested tool does
/// not exist.
pub async fn call_tool(
    name: &str,
    arguments: &Value,
    workspace_root: &Path,
    cache: &WorkspaceCache,
) -> Result<Value> {
    match name {
        "compact_check" => tool_compact_check(arguments, workspace_root).await,
        "compact_inspect" => tool_compact_inspect(arguments, workspace_root, cache),
        "compact_docs" => {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("cheatsheet");
            Ok(lookup_compact_docs(query))
        }
        "compact_fmt_fixup" => tool_compact_fmt_fixup(arguments, workspace_root).await,
        "compact_test" => tool_compact_test(arguments, workspace_root).await,
        "compact_profile" => tool_compact_profile(arguments, workspace_root).await,
        other => bail!("unknown tool `{other}`"),
    }
}

fn resolve_path(workspace_root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        workspace_root.join(p)
    }
}

async fn tool_compact_check(args: &Value, workspace_root: &Path) -> Result<Value> {
    let path_arg = args.get("path").and_then(Value::as_str);
    let source_arg = args.get("source").and_then(Value::as_str);
    if path_arg.is_none() && source_arg.is_none() {
        bail!("`compact_check` requires at least `path` or `source`");
    }
    let include_audit = args
        .get("include_audit")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let fail_on = args
        .get("fail_on")
        .and_then(Value::as_str)
        .unwrap_or("medium")
        .to_owned();
    let include_profile = args
        .get("include_profile")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let resolved_path = path_arg.map(|p| resolve_path(workspace_root, p));
    let inline_source = source_arg.map(str::to_owned);
    let workspace = workspace_root.to_path_buf();

    tokio::task::spawn_blocking(move || {
        run_compact_check_blocking(
            resolved_path.as_deref(),
            inline_source.as_deref(),
            &workspace,
            include_audit,
            &fail_on,
            include_profile,
        )
    })
    .await
    .context("compact_check worker panicked")?
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CheckCacheKey {
    contract_name: String,
    source: String,
    siblings: Vec<(String, String)>,
    compact_paths: Vec<PathBuf>,
    audit_allow: Vec<String>,
    include_audit: bool,
    fail_on: String,
    include_profile: bool,
}

fn check_cache() -> &'static Mutex<HashMap<CheckCacheKey, Value>> {
    static CACHE: OnceLock<Mutex<HashMap<CheckCacheKey, Value>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn collect_sibling_sources(target: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(dir) = target.parent() else {
        return out;
    };
    let target_name = target.file_name();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension().is_some_and(|e| e == "compact")
                && p.file_name() != target_name
            {
                if let (Some(name), Ok(body)) = (
                    p.file_name().map(|n| n.to_string_lossy().into_owned()),
                    std::fs::read_to_string(&p),
                ) {
                    out.push((name, body));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn run_compact_check_blocking(
    path: Option<&Path>,
    inline_source: Option<&str>,
    workspace_root: &Path,
    include_audit: bool,
    fail_on: &str,
    include_profile: bool,
) -> Result<Value> {
    let scratch = tempfile::tempdir().context("creating temporary check directory")?;
    let project_anchor = path.unwrap_or(workspace_root);
    let project = discover_project(project_anchor);
    let (compile_target, contract_name) =
        materialize_check_target(path, inline_source, scratch.path())?;

    let cache_key = std::fs::read_to_string(&compile_target)
        .ok()
        .map(|source| CheckCacheKey {
            contract_name: contract_name.clone(),
            source,
            siblings: collect_sibling_sources(&compile_target),
            compact_paths: project.compact_paths.clone(),
            audit_allow: project.audit_allow.clone(),
            include_audit,
            fail_on: fail_on.to_owned(),
            include_profile,
        });
    if let Some(key) = &cache_key {
        if let Ok(guard) = check_cache().lock() {
            if let Some(hit) = guard.get(key) {
                return Ok(hit.clone());
            }
        }
    }

    let out_dir = scratch.path().join("out");
    std::fs::create_dir_all(&out_dir)?;

    let compile_opts = CompileOptions {
        compact_paths: project.compact_paths,
        skip_zk: true,
    };

    let check_out = check_source_with_options(&compile_target, &out_dir, &compile_opts)?;

    let diagnostics: Vec<Value> = check_out
        .diagnostics
        .iter()
        .map(|d| {
            let remediation = remediate_compiler_diagnostic(&d.message);
            json!({
                "file": d.file,
                "line": d.line,
                "column": d.column,
                "severity": match d.severity {
                    DiagnosticSeverity::Error => "error",
                    DiagnosticSeverity::Warning => "warning",
                },
                "message": d.message,
                "remediation": remediation,
            })
        })
        .collect();

    let (privacy_findings, circuits, has_failing_privacy_issue) = if check_out.success {
        collect_post_compile_reports(
            &out_dir,
            &contract_name,
            project.audit_allow,
            include_audit,
            fail_on,
            include_profile,
        )
    } else {
        (Vec::new(), Vec::new(), false)
    };

    let ok = check_out.success && !has_failing_privacy_issue;
    let summary = build_check_summary(
        ok,
        check_out.success,
        &diagnostics,
        &privacy_findings,
        &circuits,
    );

    let result = json!({
        "ok": ok,
        "summary": summary,
        "compiled": check_out.success,
        "contract": contract_name,
        "diagnostics": diagnostics,
        "privacy_findings": privacy_findings,
        "circuits": circuits,
    });
    if let Some(key) = cache_key {
        if let Ok(mut guard) = check_cache().lock() {
            if guard.len() >= 64 {
                guard.clear();
            }
            guard.insert(key, result.clone());
        }
    }
    Ok(result)
}

fn build_check_summary(
    ok: bool,
    compiled: bool,
    diagnostics: &[Value],
    privacy_findings: &[Value],
    circuits: &[Value],
) -> String {
    if !compiled {
        return format!(
            "COMPILE FAILED: {} diagnostic(s) — apply remediation hints and re-run compact_check.",
            diagnostics.len()
        );
    }
    let circuit_str = circuits
        .iter()
        .filter_map(|c| {
            let name = c.get("name")?.as_str()?;
            let k = c.get("k")?.as_u64()?;
            let rows = c.get("rows")?.as_u64()?;
            let dom = c.get("domain_size")?.as_u64()?;
            Some(format!("{name}: k={k} ({rows}/{dom} rows)"))
        })
        .collect::<Vec<_>>()
        .join(", ");
    if !ok {
        let rules = privacy_findings
            .iter()
            .filter_map(|f| {
                Some(format!(
                    "{} ({}) in {}",
                    f.get("rule_id")?.as_str()?,
                    f.get("severity")?.as_str()?,
                    f.get("circuit")?.as_str()?
                ))
            })
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "PRIVACY AUDIT FAILED: {} finding(s) [{rules}] — fix using privacy_findings[].hint and re-run compact_check. Circuits: [{circuit_str}]",
            privacy_findings.len()
        );
    }
    format!(
        "OK: compiled cleanly, {} privacy finding(s), {} circuit(s) [{circuit_str}]",
        privacy_findings.len(),
        circuits.len()
    )
}

fn materialize_check_target(
    path: Option<&Path>,
    inline_source: Option<&str>,
    scratch_root: &Path,
) -> Result<(PathBuf, String)> {
    if let Some(src) = inline_source {
        let src_dir = scratch_root.join("src");
        std::fs::create_dir_all(&src_dir)?;
        if let Some(parent) = path.and_then(Path::parent) {
            let _ = copy_compact_siblings(parent, &src_dir);
        }
        let file_name = path.and_then(Path::file_name).map_or_else(
            || "contract.compact".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        let stem = Path::new(&file_name).file_stem().map_or_else(
            || "contract".to_owned(),
            |s| s.to_string_lossy().into_owned(),
        );
        let target = src_dir.join(file_name);
        std::fs::write(&target, src)?;
        Ok((target, stem))
    } else if let Some(file_path) = path {
        if !file_path.is_file() {
            bail!("Compact file not found: {}", file_path.display());
        }
        let stem = file_path.file_stem().map_or_else(
            || "contract".to_owned(),
            |s| s.to_string_lossy().into_owned(),
        );
        Ok((file_path.to_path_buf(), stem))
    } else {
        bail!("missing `path` or `source`");
    }
}

fn collect_post_compile_reports(
    out_dir: &Path,
    contract_name: &str,
    audit_allow: Vec<String>,
    include_audit: bool,
    fail_on: &str,
    include_profile: bool,
) -> (Vec<Value>, Vec<Value>, bool) {
    let mut privacy_findings = Vec::new();
    let mut circuits = Vec::new();
    let mut has_failing_privacy_issue = false;

    let Some(ir) = load_runtime_ir(out_dir) else {
        return (privacy_findings, circuits, has_failing_privacy_issue);
    };

    if include_audit {
        let audit_opts = StaticAuditOptions {
            allow: audit_allow,
            taint_args: false,
        };
        let report = audit_ir(contract_name, &ir, &audit_opts);
        for finding in &report.findings {
            let severity = finding.severity.as_str();
            if severity_meets_threshold(severity, fail_on) {
                has_failing_privacy_issue = true;
            }
            privacy_findings.push(json!({
                "rule_id": finding.rule_id,
                "slug": finding.rule.slug(),
                "severity": severity,
                "circuit": finding.circuit,
                "source": finding.source,
                "message": finding.message,
                "remediation": finding.remediation,
                "hint": remediate_privacy_rule(&finding.rule_id),
            }));
        }
    }

    if include_profile {
        for circuit in &ir.circuits {
            let circuit_name = &circuit.name;
            if let Ok(cp) = profile_circuit(out_dir, circuit_name, false) {
                let utilization_pct = f64::from(cp.utilization_bps) / 100.0;
                circuits.push(json!({
                    "name": circuit_name,
                    "k": cp.k,
                    "rows": cp.rows,
                    "domain_size": cp.domain_size,
                    "headroom_rows": cp.headroom_rows,
                    "utilization_pct": utilization_pct,
                    "near_cliff": cp.near_cliff,
                }));
            }
        }
    }

    (privacy_findings, circuits, has_failing_privacy_issue)
}

fn severity_meets_threshold(severity: &str, fail_on: &str) -> bool {
    let rank = |s: &str| -> u8 {
        match s {
            "high" => 3,
            "medium" => 2,
            "low" => 1,
            _ => 0,
        }
    };
    let threshold = rank(fail_on);
    threshold > 0 && rank(severity) >= threshold
}

fn tool_compact_inspect(
    args: &Value,
    workspace_root: &Path,
    cache: &WorkspaceCache,
) -> Result<Value> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("`compact_inspect` requires `path`"))?;
    let path = resolve_path(workspace_root, raw_path);
    let source =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;

    let index = LineIndex::new(&source);
    let tree = parse_compact(&source).ok_or_else(|| anyhow!("failed to parse Compact file"))?;
    let symbols = extract_symbols(&source, &index, &tree);
    let imports = extract_imports(&source, &index, &tree);
    let imported = resolve_imported_symbols(cache, &path, &imports);
    let installed_packages = list_package_imports(&path);

    let sym_json: Vec<Value> = symbols.iter().map(symbol_to_json).collect();
    let import_json: Vec<Value> = imports
        .iter()
        .map(|i| {
            json!({
                "module": i.module_path,
                "is_file": i.is_file,
                "prefix": i.prefix,
                "line": i.range.start.line + 1,
            })
        })
        .collect();
    let imported_json: Vec<Value> = imported
        .iter()
        .map(|i| {
            json!({
                "qualified_name": i.qualified_name,
                "module": i.module_path,
                "kind": i.kind.label(),
                "signature": i.signature,
            })
        })
        .collect();

    Ok(json!({
        "file": path.display().to_string(),
        "imports": import_json,
        "symbols": sym_json,
        "imported_symbols": imported_json,
        "installed_packages": installed_packages,
    }))
}

fn symbol_to_json(sym: &CompactSymbol) -> Value {
    let children: Vec<Value> = sym.children.iter().map(symbol_to_json).collect();
    json!({
        "name": sym.name,
        "kind": sym.kind.label(),
        "exported": sym.exported,
        "signature": sym.signature,
        "line": sym.selection_range.start.line + 1,
        "doc": sym.doc_comment,
        "children": children,
    })
}

async fn tool_compact_fmt_fixup(args: &Value, workspace_root: &Path) -> Result<Value> {
    let mode = args.get("mode").and_then(Value::as_str).unwrap_or("fmt");
    let apply = args.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let update_uint_ranges = args
        .get("update_uint_ranges")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let path_arg = args
        .get("path")
        .and_then(Value::as_str)
        .map(|p| resolve_path(workspace_root, p));
    let source_arg = args
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let workspace = workspace_root.to_path_buf();

    if path_arg.is_none() && source_arg.is_none() {
        bail!("`compact_fmt_fixup` requires `path` or `source`");
    }

    let mode_owned = mode.to_owned();
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let (original, formatted) = match mode_owned.as_str() {
            "fmt" => {
                if let Some(src) = source_arg {
                    let out = format_text(&src, &FormatOptions::default())?;
                    (src, out)
                } else if let Some(path) = &path_arg {
                    let orig = std::fs::read_to_string(path)?;
                    let out = format_source(path, &FormatOptions::default())?;
                    (orig, out)
                } else {
                    bail!("missing `path` or `source`");
                }
            }
            "fixup" => {
                let anchor = path_arg.as_deref().unwrap_or(&workspace);
                let project = discover_project(anchor);
                let opts = FixupOptions {
                    update_uint_ranges,
                    compact_paths: project.compact_paths,
                    ..FixupOptions::default()
                };
                if let Some(src) = source_arg {
                    let tmp = tempfile::tempdir()?;
                    let file = tmp.path().join("contract.compact");
                    std::fs::write(&file, &src)?;
                    let out = fixup_source(&file, &opts)?;
                    (src, out)
                } else if let Some(path) = &path_arg {
                    let orig = std::fs::read_to_string(path)?;
                    let out = fixup_source(path, &opts)?;
                    (orig, out)
                } else {
                    bail!("missing `path` or `source`");
                }
            }
            other => bail!("unsupported mode `{other}` (expected `fmt` or `fixup`)"),
        };

        let changed = formatted != original;
        let mut applied = false;
        if apply && changed {
            if let Some(path) = &path_arg {
                std::fs::write(path, &formatted)?;
                applied = true;
            }
        }

        Ok(json!({
            "mode": mode_owned,
            "changed": changed,
            "applied": applied,
            "formatted": formatted,
        }))
    })
    .await
    .context("compact_fmt_fixup worker panicked")?
}

fn should_default_no_build(project_dir: &Path) -> bool {
    let manifest_path = project_dir.join("moonproof.toml");
    let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    let is_ts_js = lower.contains("language = \"typescript\"")
        || lower.contains("language = \"javascript\"")
        || lower.contains("language = \"ts\"")
        || lower.contains("language = \"js\"");
    is_ts_js && !project_dir.join("src").join("contracts").is_dir()
}

async fn tool_compact_test(args: &Value, workspace_root: &Path) -> Result<Value> {
    let project_dir = args.get("project_dir").and_then(Value::as_str).map_or_else(
        || workspace_root.to_path_buf(),
        |p| resolve_path(workspace_root, p),
    );
    let filter = args.get("filter").and_then(Value::as_str);
    let trace = args.get("trace").and_then(Value::as_bool).unwrap_or(false);
    let coverage = args
        .get("coverage")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let no_build = args
        .get("no_build")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| should_default_no_build(&project_dir));
    let privacy_audit = args
        .get("privacy_audit")
        .and_then(Value::as_str)
        .unwrap_or("off");

    let exe = resolve_moonproof_exe();
    let mut cmd = tokio::process::Command::new(&exe);
    cmd.current_dir(&project_dir)
        .arg("--json")
        .arg("--color")
        .arg("never")
        .kill_on_drop(true);
    if trace {
        cmd.arg("-vv");
    }
    cmd.arg("test");
    if no_build {
        cmd.arg("--no-build");
    }
    if let Some(f) = filter {
        cmd.arg("--filter").arg(f);
    }
    if coverage {
        cmd.arg("--coverage");
    }
    match privacy_audit {
        "fail" => {
            cmd.arg("--privacy-audit=fail");
        }
        "report" => {
            cmd.arg("--privacy-audit=report");
        }
        _ => {}
    }

    let output = cmd
        .output()
        .await
        .with_context(|| format!("invoking `{}` test", exe.display()))?;
    let stdout = truncate_bytes(
        &String::from_utf8_lossy(&output.stdout),
        MAX_TOOL_OUTPUT_BYTES,
    );
    let stderr = truncate_bytes(
        &String::from_utf8_lossy(&output.stderr),
        MAX_TOOL_OUTPUT_BYTES,
    );
    let parsed = serde_json::from_str::<Value>(stdout.trim()).ok();

    Ok(json!({
        "ok": output.status.success(),
        "exit_code": output.status.code(),
        "project_dir": project_dir.display().to_string(),
        "result": parsed,
        "stdout": if parsed.is_some() { Value::Null } else { Value::String(stdout) },
        "stderr": if stderr.trim().is_empty() { Value::Null } else { Value::String(stderr) },
    }))
}

async fn tool_compact_profile(args: &Value, workspace_root: &Path) -> Result<Value> {
    let project_dir = args.get("project_dir").and_then(Value::as_str).map_or_else(
        || workspace_root.to_path_buf(),
        |p| resolve_path(workspace_root, p),
    );
    let refresh = args
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let cached_path = project_dir.join(".moonproof-profile");
    if !refresh && cached_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&cached_path) {
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
                return Ok(json!({
                    "source": "cached",
                    "path": cached_path.display().to_string(),
                    "profile": parsed,
                }));
            }
        }
    }

    let exe = resolve_moonproof_exe();
    let output = tokio::process::Command::new(&exe)
        .current_dir(&project_dir)
        .args(["--json", "--color", "never", "profile"])
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("invoking `{}` profile", exe.display()))?;

    let stdout = truncate_bytes(
        &String::from_utf8_lossy(&output.stdout),
        MAX_TOOL_OUTPUT_BYTES,
    );
    let stderr = truncate_bytes(
        &String::from_utf8_lossy(&output.stderr),
        MAX_TOOL_OUTPUT_BYTES,
    );
    let parsed = serde_json::from_str::<Value>(stdout.trim()).ok();

    Ok(json!({
        "ok": output.status.success(),
        "source": "live",
        "profile": parsed,
        "stdout": if parsed.is_some() { Value::Null } else { Value::String(stdout) },
        "stderr": if stderr.trim().is_empty() { Value::Null } else { Value::String(stderr) },
    }))
}

fn resolve_moonproof_exe() -> PathBuf {
    if let Ok(cur) = std::env::current_exe() {
        if cur
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("moonproof"))
            && !cur.to_string_lossy().contains("/deps/")
        {
            return cur;
        }
    }
    PathBuf::from("moonproof")
}

fn load_runtime_ir(out_dir: &Path) -> Option<RuntimeIr> {
    let root_cbor = out_dir.join("runtime-ir.cbor");
    if root_cbor.is_file() {
        return moonproof_runtime_ir::from_path(&root_cbor).ok();
    }
    let compiler_cbor = out_dir.join("compiler").join("runtime-ir.cbor");
    if compiler_cbor.is_file() {
        return moonproof_runtime_ir::from_path(&compiler_cbor).ok();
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
        let p = entry.path();
        if p.is_file() && p.extension().is_some_and(|e| e == "compact") {
            if let Some(name) = p.file_name() {
                let _ = std::fs::copy(&p, dst_dir.join(name));
            }
        }
    }
    Ok(())
}

fn truncate_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n... [truncated {} bytes]",
        &input[..end],
        input.len().saturating_sub(end)
    )
}
