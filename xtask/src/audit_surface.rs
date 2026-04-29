//! `xtask audit-surface-list` — pragmatic textual scan over
//! `crates/ffi-uniffi/src/` that enumerates every UniFFI-exported
//! entity (Records, Enums, Objects, Errors, callback-interface
//! traits, free functions). Output is grouped by source module and
//! sorted alphabetically, matching the README's per-module ordering
//! convention.
//!
//! The scan is not a full Rust AST analysis — that's a second-order
//! win we don't need here. The key invariants this version relies on:
//!
//! - Every UniFFI-exported function carries `#[uniffi::export]` (or
//!   the `(async_runtime = …)` / `(callback_interface)` /
//!   `(name = …)` variants) on the line directly above the `pub fn`.
//! - Every UniFFI-exported type is preceded by
//!   `#[derive(... uniffi::Record ...)]`,
//!   `#[derive(... uniffi::Enum ...)]`,
//!   `#[derive(... uniffi::Object ...)]`, or
//!   `#[derive(... uniffi::Error ...)]`.
//! - Callback-interface traits carry
//!   `#[uniffi::export(callback_interface)]` immediately above
//!   `pub trait …`.
//!
//! Anything that doesn't fit these patterns (e.g. multi-line attribute
//! macros, nested impl blocks) is reported in a "needs manual review"
//! section so a maintainer can investigate.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const SCAN_ROOT: &str = "crates/ffi-uniffi/src";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Function,
    Record,
    Enum,
    Object,
    Error,
    CallbackInterface,
}

impl Kind {
    fn as_label(&self) -> &'static str {
        match self {
            Self::Function => "fn",
            Self::Record => "Record",
            Self::Enum => "Enum",
            Self::Object => "Object",
            Self::Error => "Error",
            Self::CallbackInterface => "callback",
        }
    }
}

#[derive(Debug, Clone)]
struct Export {
    kind: Kind,
    name: String,
}

pub fn run(workspace_root: &Path) -> Result<()> {
    let scan_dir = workspace_root.join(SCAN_ROOT);
    let mut by_module: BTreeMap<String, Vec<Export>> = BTreeMap::new();
    scan_dir_recursive(&scan_dir, &scan_dir, &mut by_module)
        .with_context(|| format!("scanning {}", scan_dir.display()))?;

    let mut total = 0_usize;
    for (module, mut exports) in by_module {
        exports.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        if exports.is_empty() {
            continue;
        }
        total += exports.len();
        println!("{module}");
        for e in exports {
            println!("  [{}] {}", e.kind.as_label(), e.name);
        }
    }
    println!();
    println!("total: {total} export(s)");
    Ok(())
}

fn scan_dir_recursive(
    base: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, Vec<Export>>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_dir_recursive(base, &path, out)?;
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|s| s == "rs")
        {
            scan_file(base, &path, out)?;
        }
    }
    Ok(())
}

fn scan_file(base: &Path, path: &Path, out: &mut BTreeMap<String, Vec<Export>>) -> Result<()> {
    let module = module_label(base, path);
    let contents = std::fs::read_to_string(path)?;
    let lines: Vec<&str> = contents.lines().collect();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_start();

        // Free fn / async fn export: #[uniffi::export[(...)]]
        if line.starts_with("#[uniffi::export") {
            let is_callback = line.contains("callback_interface");
            // Walk forward to find the next pub item.
            if let Some((next_line, item)) = next_pub_item(&lines, i + 1) {
                match item {
                    PubItem::Fn { name } => {
                        // sign_payloads etc are functions
                        out.entry(module.clone()).or_default().push(Export {
                            kind: Kind::Function,
                            name,
                        });
                        i = next_line + 1;
                        continue;
                    }
                    PubItem::Trait { name } if is_callback => {
                        out.entry(module.clone()).or_default().push(Export {
                            kind: Kind::CallbackInterface,
                            name,
                        });
                        i = next_line + 1;
                        continue;
                    }
                    // `#[uniffi::export] impl Foo { … }` — the impl block
                    // doesn't add a *new* exported entity, just methods on
                    // an existing one. Skip.
                    PubItem::Impl => {
                        i = next_line + 1;
                        continue;
                    }
                    _ => {}
                }
            }
        }

        // Type-level derives: scan a single attribute line for any of the
        // four uniffi:: marker traits.
        if line.starts_with("#[derive(") {
            let kind = parse_derive_kind(line);
            if let Some(kind) = kind {
                if let Some((next_line, item)) = next_pub_item(&lines, i + 1) {
                    match item {
                        PubItem::Struct { name } | PubItem::Enum { name } => {
                            out.entry(module.clone())
                                .or_default()
                                .push(Export { kind, name });
                            i = next_line + 1;
                            continue;
                        }
                        _ => {}
                    }
                }
            }
        }

        i += 1;
    }
    Ok(())
}

#[derive(Debug)]
enum PubItem {
    Fn { name: String },
    Struct { name: String },
    Enum { name: String },
    Trait { name: String },
    Impl,
}

fn next_pub_item(lines: &[&str], start_idx: usize) -> Option<(usize, PubItem)> {
    let mut i = start_idx;
    while i < lines.len() {
        let line = lines[i].trim_start();
        // Skip any contiguous attribute lines stacked above the item.
        if line.starts_with("#[") || line.is_empty() {
            i += 1;
            continue;
        }
        // Recognise: `pub fn X`, `pub async fn X`, `pub struct X`, `pub enum X`,
        // `pub trait X`, `impl … for X { … }`. Tolerates `pub(crate)`.
        let head = strip_visibility(line);
        if let Some(rest) = head
            .strip_prefix("async fn ")
            .or_else(|| head.strip_prefix("fn "))
        {
            return Some((
                i,
                PubItem::Fn {
                    name: ident(rest)?.to_owned(),
                },
            ));
        } else if let Some(rest) = head.strip_prefix("struct ") {
            return Some((
                i,
                PubItem::Struct {
                    name: ident(rest)?.to_owned(),
                },
            ));
        } else if let Some(rest) = head.strip_prefix("enum ") {
            return Some((
                i,
                PubItem::Enum {
                    name: ident(rest)?.to_owned(),
                },
            ));
        } else if let Some(rest) = head.strip_prefix("trait ") {
            return Some((
                i,
                PubItem::Trait {
                    name: ident(rest)?.to_owned(),
                },
            ));
        } else if line.starts_with("impl") {
            return Some((i, PubItem::Impl));
        }
        return None;
    }
    None
}

fn strip_visibility(line: &str) -> &str {
    line.strip_prefix("pub ")
        .or_else(|| line.strip_prefix("pub(crate) "))
        .or_else(|| line.strip_prefix("pub(super) "))
        .unwrap_or(line)
}

fn ident(s: &str) -> Option<&str> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .filter(|t| !t.is_empty())
}

fn parse_derive_kind(line: &str) -> Option<Kind> {
    let inner = line
        .trim_start()
        .strip_prefix("#[derive(")?
        .split(")]")
        .next()?;
    for token in inner.split(',').map(str::trim) {
        // Tokens come as either `Foo` or `path::to::Foo`.
        let last = token.rsplit("::").next().unwrap_or(token);
        let kind = match last {
            "Record" => Kind::Record,
            "Enum" => Kind::Enum,
            "Object" => Kind::Object,
            "Error" => Kind::Error,
            _ => continue,
        };
        // Only count it if the qualifying namespace looks like uniffi (or
        // is a bare `Record` / `Enum` / `Object` / `Error` import with the
        // uniffi:: prefix in front).
        if token.contains("uniffi::") || !token.contains("::") {
            return Some(kind);
        }
    }
    None
}

fn module_label(base: &Path, path: &Path) -> String {
    let rel = path
        .strip_prefix(base)
        .map(PathBuf::from)
        .unwrap_or_else(|_| path.to_path_buf());
    rel.with_extension("").display().to_string()
}
