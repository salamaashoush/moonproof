//! `xtask check-debug-secrets` — RFC 0001 §"Send + Sync is
//! load-bearing" lint.
//!
//! `moonproof_keystore::Secret<T>` redacts its contents via a
//! hand-written `Debug` impl that prints `Secret(...)` instead of the
//! wrapped buffer. A parent type that auto-derives `Debug` would
//! re-export the inner buffer through its derived field-by-field
//! formatter, defeating the redaction.
//!
//! This check walks every `*.rs` file under the binding-facing
//! crates (currently `crates/ffi-uniffi`, `crates/keystore`) and
//! flags any type whose source carries `#[derive(... Debug ...)]`
//! while also containing a field of type `Secret<…>`. The match is
//! a pragmatic textual scan — `syn`-driven AST analysis is more
//! precise but the cost / benefit doesn't pay off for a single rule.
//!
//! Suppress per-file with a module-level
//! `// xtask:check-debug-secrets-allow` comment when the type's
//! `Secret<T>` field genuinely shouldn't redact (very rare —
//! prefer the lint over a suppression).

use std::path::Path;

use anyhow::{Context, Result};

const CRATES_TO_CHECK: &[&str] = &["crates/ffi-uniffi/src", "crates/keystore/src"];

const ALLOW_MARKER: &str = "xtask:check-debug-secrets-allow";

#[derive(Debug)]
struct Violation {
    file: String,
    line: usize,
    type_name: String,
    detail: String,
}

pub fn run(workspace_root: &Path) -> Result<()> {
    let mut violations = Vec::new();
    for rel in CRATES_TO_CHECK {
        let dir = workspace_root.join(rel);
        if !dir.exists() {
            continue;
        }
        scan_dir(&dir, &mut violations)
            .with_context(|| format!("scanning {}", dir.display()))?;
    }

    if violations.is_empty() {
        println!(
            "ok: no Debug-derived types holding Secret<T> across {} crate root(s)",
            CRATES_TO_CHECK.len()
        );
        return Ok(());
    }

    eprintln!(
        "fail: {} type(s) auto-derive Debug while holding Secret<T> — write a manual `impl Debug` that redacts the secret field instead, or annotate the file with `// {ALLOW_MARKER}` if the leak is intentional:\n",
        violations.len(),
    );
    for v in &violations {
        eprintln!(
            "  {}:{} — `{}`: {}",
            v.file, v.line, v.type_name, v.detail
        );
    }
    eprintln!();
    std::process::exit(1);
}

fn scan_dir(dir: &Path, out: &mut Vec<Violation>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_dir(&path, out)?;
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|s| s == "rs")
        {
            scan_file(&path, out)
                .with_context(|| format!("scanning {}", path.display()))?;
        }
    }
    Ok(())
}

fn scan_file(path: &Path, out: &mut Vec<Violation>) -> Result<()> {
    let contents = std::fs::read_to_string(path)?;
    if contents.contains(ALLOW_MARKER) {
        return Ok(());
    }

    let lines: Vec<&str> = contents.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_start();
        if let Some(d) = parse_derive(line) {
            if !d.has_debug {
                i += 1;
                continue;
            }
            // Look ahead for the type definition + its body.
            if let Some((type_name, body_start, body_end)) = find_type_body(&lines, i + 1) {
                let body: Vec<&str> = lines[body_start..=body_end].to_vec();
                if let Some(secret_line) = body
                    .iter()
                    .enumerate()
                    .find(|(_, l)| holds_secret(l))
                    .map(|(idx, l)| (body_start + idx + 1, l))
                {
                    out.push(Violation {
                        file: short_path(path),
                        line: i + 1,
                        type_name,
                        detail: format!(
                            "Debug-derived but contains Secret<…> field at line {}: `{}`",
                            secret_line.0,
                            secret_line.1.trim()
                        ),
                    });
                }
            }
        }
        i += 1;
    }
    Ok(())
}

#[derive(Debug)]
struct DeriveLine {
    has_debug: bool,
}

/// Match any `#[derive(...)]` line and report whether it includes the
/// `Debug` derive. The match is whitespace-agnostic and tolerant of
/// nested attribute namespacing (`std::fmt::Debug`,
/// `derive_more::Debug`, etc. all match the textual `Debug` token —
/// good enough for a pragmatic gate).
fn parse_derive(line: &str) -> Option<DeriveLine> {
    let trimmed = line.trim_start();
    let after = trimmed.strip_prefix("#[derive(")?;
    // Strip the trailing ")]" if present on the same line.
    let inner = after.split(")]").next()?;
    let has_debug = inner
        .split(',')
        .map(str::trim)
        .any(|s| s == "Debug" || s.ends_with("::Debug"));
    Some(DeriveLine { has_debug })
}

/// Find the next `pub struct X` / `pub enum X` after `start_idx`,
/// returning (type_name, body_start_line_idx, body_end_line_idx).
/// Body bracket matching is naive: counts `{` / `}` on raw lines.
/// Tuple structs return their definition line as both start and end.
fn find_type_body(lines: &[&str], start_idx: usize) -> Option<(String, usize, usize)> {
    let mut i = start_idx;
    while i < lines.len() {
        let line = lines[i].trim_start();
        // Skip continuation of attribute lines or visibility modifiers.
        if line.starts_with("#[") || line.is_empty() {
            i += 1;
            continue;
        }
        let head = line.split_whitespace().collect::<Vec<_>>();
        let (head_kind_idx, head_name_idx) = match head.first().copied() {
            Some("pub") => (1, 2),
            Some("pub(crate)") | Some("pub(super)") => (1, 2),
            _ => (0, 1),
        };
        match head.get(head_kind_idx).copied() {
            Some("struct") | Some("enum") => {
                let name = head
                    .get(head_name_idx)
                    .map(|n| n.trim_end_matches('{').trim_end_matches('('))
                    .map(str::to_owned)?;
                // Tuple structs end on the same line: `pub struct Name(Foo);`.
                if line.ends_with(';') {
                    return Some((name, i, i));
                }
                // Brace-delimited: scan for matching close.
                let body_start = i;
                let mut depth: i32 = 0;
                let mut entered = false;
                let mut j = i;
                while j < lines.len() {
                    for ch in lines[j].chars() {
                        if ch == '{' {
                            depth += 1;
                            entered = true;
                        } else if ch == '}' {
                            depth -= 1;
                        }
                    }
                    if entered && depth == 0 {
                        return Some((name, body_start, j));
                    }
                    j += 1;
                }
                return None;
            }
            _ => return None,
        }
    }
    None
}

/// Match a field whose type is `Secret<…>` (the keystore's redacting
/// wrapper). Tolerates path-qualified forms like
/// `moonproof_keystore::Secret<…>` — anything ending in `Secret<` is
/// in scope.
fn holds_secret(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("//") {
        return false;
    }
    // The rule is "the field type contains Secret<". To avoid matching
    // identifiers like `MySecretField` or comments, look for the token
    // followed by a generic `<`.
    trimmed.contains("Secret<")
}

fn short_path(path: &Path) -> String {
    let s = path.display().to_string();
    let needle = "/moonproof/";
    s.find(needle)
        .map_or_else(|| s.clone(), |i| s[i + needle.len()..].to_owned())
}
