//! `moonproof fmt` and `moonproof fixup` — canonical Compact formatting and
//! syntax migration backed directly by native `format-compact` and
//! `fixup-compact` binaries from the active/upstream Compact toolchain.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use moonproof_compactc_runner::{
    fixup_source, format_source, format_text, FixupOptions, FormatOptions,
};
use moonproof_config::paths::deps_dir;
use serde::Serialize;

use crate::cli::{FixupArgs, FmtArgs};
use crate::config::resolver::resolve;
use crate::output;

#[derive(Debug, Serialize)]
struct FileStatus {
    path: String,
    changed: bool,
}

#[derive(Debug, Serialize)]
struct FmtReport {
    ok: bool,
    mode: &'static str,
    checked: usize,
    changed: usize,
    files: Vec<FileStatus>,
}

pub fn run_fmt(args: &FmtArgs) -> Result<()> {
    let options = FormatOptions {
        line_length: args.line_length,
    };

    if args.stdin {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("reading Compact source from stdin")?;
        let formatted = format_text(&buf, &options)?;
        if args.check {
            if formatted != buf {
                if args.diff {
                    print_simple_diff("<stdin>", &buf, &formatted);
                }
                std::process::exit(1);
            }
            return Ok(());
        }
        print!("{formatted}");
        return Ok(());
    }

    let files = collect_compact_files(&args.paths)?;
    if files.is_empty() {
        if output::is_json(false) {
            output::print_json(&FmtReport {
                ok: true,
                mode: if args.check { "check" } else { "write" },
                checked: 0,
                changed: 0,
                files: Vec::new(),
            })?;
        } else {
            output::hint("no .compact files found");
        }
        return Ok(());
    }

    let mut statuses = Vec::with_capacity(files.len());
    let mut changed_count = 0usize;

    for path in &files {
        let original =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let formatted = format_source(path, &options)?;
        let changed = formatted != original;
        if changed {
            changed_count += 1;
            if args.diff && !output::is_json(false) {
                print_simple_diff(&path.display().to_string(), &original, &formatted);
            }
            if !args.check {
                std::fs::write(path, &formatted)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
        }
        statuses.push(FileStatus {
            path: path.display().to_string(),
            changed,
        });
    }

    emit_report("fmt", args.check, &statuses, changed_count)
}

pub fn run_fixup(args: &FixupArgs) -> Result<()> {
    let files = collect_compact_files(&args.paths)?;
    if files.is_empty() {
        if output::is_json(false) {
            output::print_json(&FmtReport {
                ok: true,
                mode: if args.check { "check" } else { "write" },
                checked: 0,
                changed: 0,
                files: Vec::new(),
            })?;
        } else {
            output::hint("no .compact files found");
        }
        return Ok(());
    }

    let mut compact_paths = Vec::new();
    if let Ok(cfg) = resolve() {
        if let Ok(root) = cfg.project_root() {
            let deps = deps_dir(&root);
            if deps.is_dir() {
                compact_paths.push(deps);
            }
        }
    }

    let options = FixupOptions {
        update_uint_ranges: args.update_uint_ranges,
        line_length: args.line_length,
        compact_paths,
    };

    let mut statuses = Vec::with_capacity(files.len());
    let mut changed_count = 0usize;

    for path in &files {
        let original =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let fixed = fixup_source(path, &options)?;
        let changed = fixed != original;
        if changed {
            changed_count += 1;
            if args.diff && !output::is_json(false) {
                print_simple_diff(&path.display().to_string(), &original, &fixed);
            }
            if !args.check {
                std::fs::write(path, &fixed)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
        }
        statuses.push(FileStatus {
            path: path.display().to_string(),
            changed,
        });
    }

    emit_report("fixup", args.check, &statuses, changed_count)
}

fn emit_report(
    verb: &str,
    check_only: bool,
    statuses: &[FileStatus],
    changed_count: usize,
) -> Result<()> {
    let ok = !check_only || changed_count == 0;
    if output::is_json(false) {
        output::print_json(&FmtReport {
            ok,
            mode: if check_only { "check" } else { "write" },
            checked: statuses.len(),
            changed: changed_count,
            files: statuses
                .iter()
                .map(|s| FileStatus {
                    path: s.path.clone(),
                    changed: s.changed,
                })
                .collect(),
        })?;
    } else if check_only {
        if changed_count == 0 {
            output::success(&format!(
                "{verb}: {} file(s) already up to date",
                output::style::bold(&statuses.len().to_string())
            ));
        } else {
            for s in statuses.iter().filter(|s| s.changed) {
                output::warn(&format!(
                    "needs {verb}: {}",
                    output::err_style::path(&s.path)
                ));
            }
            output::fail(&format!(
                "{changed_count} of {} file(s) need {}",
                statuses.len(),
                output::err_style::cmd(&format!("moonproof {verb}"))
            ));
        }
    } else if changed_count == 0 {
        output::success(&format!(
            "{verb}: {} file(s) unchanged",
            output::style::bold(&statuses.len().to_string())
        ));
    } else {
        for s in statuses.iter().filter(|s| s.changed) {
            println!(
                "  {} updated {}",
                output::badge::ok(),
                output::style::path(&s.path)
            );
        }
        output::success(&format!(
            "{verb}: updated {changed_count} of {} file(s)",
            statuses.len()
        ));
    }

    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

/// Discover `.compact` files either from explicit CLI paths or from the active
/// Moonproof project (`[contracts.*]` sources + `contracts/**/*.compact`).
fn collect_compact_files(explicit: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut found = BTreeSet::new();
    if !explicit.is_empty() {
        for p in explicit {
            if p.is_file() {
                found.insert(p.clone());
            } else if p.is_dir() {
                walk_compact_dir(p, &mut found)?;
            } else {
                bail!("path does not exist: {}", p.display());
            }
        }
        return Ok(found.into_iter().collect());
    }

    if let Ok(cfg) = resolve() {
        if let Ok(root) = cfg.project_root() {
            for contract in cfg.merged.contracts.values() {
                if let Some(src) = &contract.source {
                    let full = root.join(src);
                    if full.is_file() {
                        found.insert(full);
                    }
                }
            }
            let contracts_dir = root.join("contracts");
            if contracts_dir.is_dir() {
                walk_compact_dir(&contracts_dir, &mut found)?;
            }
            return Ok(found.into_iter().collect());
        }
    }

    let cwd = std::env::current_dir().context("reading current directory")?;
    walk_compact_dir(&cwd, &mut found)?;
    Ok(found.into_iter().collect())
}

fn walk_compact_dir(dir: &Path, out: &mut BTreeSet<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | ".moonproof" | "managed" | "target" | "node_modules" | "test-results"
        ) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk_compact_dir(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("compact") {
            out.insert(path);
        }
    }
    Ok(())
}

/// Emit a concise colored line-level diff without requiring an external `diff` binary.
fn print_simple_diff(label: &str, before: &str, after: &str) {
    println!("{}", output::style::diff_line(&format!("--- {label}")));
    println!(
        "{}",
        output::style::diff_line(&format!("+++ {label} (formatted)"))
    );
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();
    let max_len = old_lines.len().max(new_lines.len());
    for idx in 0..max_len {
        let old = old_lines.get(idx).copied();
        let new = new_lines.get(idx).copied();
        if old != new {
            if let Some(o) = old {
                println!(
                    "{}",
                    output::style::diff_line(&format!("-{:>4} | {o}", idx + 1))
                );
            }
            if let Some(n) = new {
                println!(
                    "{}",
                    output::style::diff_line(&format!("+{:>4} | {n}", idx + 1))
                );
            }
        }
    }
}
