//! Multi-file Compact workspace index, prefixed-import resolver, cross-file
//! references/rename, go-to-implementation, call hierarchy, and auto-imports.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use tower_lsp_server::ls_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, Location, Position,
    Range, SymbolInformation, TextEdit, Uri,
};

use crate::analysis::{list_package_imports, resolve_import_path};
use crate::cache::WorkspaceCache;
use crate::syntax::{
    flatten_symbols, CallSite, CompactImport, CompactSymbol, CompactSymbolKind,
    IdentifierOccurrence, ParamInfo,
};

/// A symbol imported from another `.compact` file (either relative or from
/// `.moonproof/deps/`), exposed under its effective prefixed name.
#[derive(Debug, Clone)]
pub struct ImportedSymbol {
    /// Effective identifier usable in the importing file (e.g. `"Ownable_assertOnlyOwner"`).
    pub qualified_name: String,
    /// Original name in the defining module (e.g. `"assertOnlyOwner"`).
    pub original_name: String,
    pub kind: CompactSymbolKind,
    pub signature: String,
    pub params: Vec<ParamInfo>,
    pub return_type: Option<String>,
    pub field_type: Option<String>,
    pub doc_comment: Option<String>,
    pub target_path: PathBuf,
    pub target_range: Range,
    pub module_path: String,
}

/// An unimported symbol from an installed `.moonproof/deps/` package eligible
/// for one-click auto-import completion.
#[derive(Debug, Clone)]
pub struct AutoImportCandidate {
    /// Suggested qualified identifier (`Ownable_assertOnlyOwner`).
    pub qualified_name: String,
    /// Prefix to insert (`Ownable_`).
    pub prefix: String,
    /// Package import path (`openzeppelin/access/Ownable`).
    pub module_path: String,
    pub kind: CompactSymbolKind,
    pub signature: String,
}

/// Snapshot of an open editor buffer passed to cross-file workspace queries so
/// unsaved changes always take precedence over on-disk files.
#[derive(Debug, Clone)]
pub struct OpenBufferView {
    pub uri: Uri,
    pub path: PathBuf,
    pub symbols: Vec<CompactSymbol>,
    pub occurrences: Vec<IdentifierOccurrence>,
    pub calls: Vec<CallSite>,
}

/// Resolve all symbols brought into scope by `imports` of `source_path` using
/// the mtime-keyed [`WorkspaceCache`].
#[must_use]
pub fn resolve_imported_symbols(
    cache: &WorkspaceCache,
    source_path: &Path,
    imports: &[CompactImport],
) -> Vec<ImportedSymbol> {
    let mut out = Vec::new();
    for imp in imports {
        if !imp.is_file {
            continue;
        }
        let Some(target_path) = resolve_import_path(source_path, &imp.module_path) else {
            continue;
        };
        let Some(cached) = cache.get_or_parse_file(&target_path) else {
            continue;
        };

        let mut exported_decls: Vec<&CompactSymbol> = Vec::new();
        for sym in &cached.symbols {
            if sym.kind == CompactSymbolKind::Module {
                for child in &sym.children {
                    if child.exported {
                        exported_decls.push(child);
                    }
                }
            } else if sym.exported {
                exported_decls.push(sym);
            }
        }

        let prefix = imp.prefix.as_deref().unwrap_or("");
        for sym in exported_decls {
            let qualified_name = format!("{prefix}{}", sym.name);
            out.push(ImportedSymbol {
                qualified_name,
                original_name: sym.name.clone(),
                kind: sym.kind,
                signature: sym.signature.clone(),
                params: sym.params.clone(),
                return_type: sym.return_type.clone(),
                field_type: sym.field_type.clone(),
                doc_comment: sym.doc_comment.clone(),
                target_path: target_path.clone(),
                target_range: sym.selection_range,
                module_path: imp.module_path.clone(),
            });
        }
    }
    out
}

/// Discover unimported symbols from `.moonproof/deps/` modules so typing
/// `Ownable_` or `Pausable_` offers an auto-import completion that inserts
/// `import "<module>" prefix <Module>_;` automatically.
#[must_use]
pub fn collect_auto_import_candidates(
    cache: &WorkspaceCache,
    source_path: &Path,
    existing_imports: &[CompactImport],
) -> Vec<AutoImportCandidate> {
    let already_imported: BTreeSet<&str> = existing_imports
        .iter()
        .filter(|i| i.is_file)
        .map(|i| i.module_path.as_str())
        .collect();

    let mut out = Vec::new();
    for module_path in list_package_imports(source_path) {
        if already_imported.contains(module_path.as_str()) {
            continue;
        }
        let Some(target) = resolve_import_path(source_path, &module_path) else {
            continue;
        };
        let Some(cached) = cache.get_or_parse_file(&target) else {
            continue;
        };
        let module_stem = module_path.rsplit('/').next().unwrap_or(&module_path);
        let prefix = format!("{module_stem}_");

        for sym in &cached.symbols {
            if sym.kind == CompactSymbolKind::Module {
                for child in &sym.children {
                    if child.exported && child.kind == CompactSymbolKind::Circuit {
                        out.push(AutoImportCandidate {
                            qualified_name: format!("{prefix}{}", child.name),
                            prefix: prefix.clone(),
                            module_path: module_path.clone(),
                            kind: child.kind,
                            signature: child.signature.clone(),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Build the `TextEdit` that inserts `import "<module>" prefix <prefix>;` right
/// after the last existing `import` or `pragma` line in `source`.
#[must_use]
pub fn make_auto_import_edit(source: &str, module_path: &str, prefix: &str) -> TextEdit {
    let mut insert_line = 0u32;
    for (i, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("import ") || trimmed.starts_with("pragma ") {
            insert_line = u32::try_from(i + 1).unwrap_or(0);
        }
    }
    let pos = Position::new(insert_line, 0);
    TextEdit {
        range: Range::new(pos, pos),
        new_text: format!("import \"{module_path}\" prefix {prefix};\n"),
    }
}

/// Collect all `.compact` source files belonging to the project rooted around
/// `seed_path` (project `contracts/` + optional `.moonproof/deps/`).
#[must_use]
pub fn collect_workspace_compact_files(
    cache: &WorkspaceCache,
    seed_path: &Path,
    include_deps: bool,
) -> Vec<PathBuf> {
    let project = cache.project_for(seed_path);
    let mut files = BTreeSet::new();

    if let Some(root) = &project.root {
        let contracts_dir = root.join("contracts");
        if contracts_dir.is_dir() {
            walk_compact(contracts_dir.as_path(), &mut files);
        }
    } else if let Some(parent) = seed_path.parent() {
        walk_compact(parent, &mut files);
    }

    if include_deps {
        for dep_dir in &project.compact_paths {
            if dep_dir.is_dir() {
                walk_compact(dep_dir, &mut files);
            }
        }
    }

    files.into_iter().collect()
}

fn walk_compact(dir: &Path, out: &mut BTreeSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | "managed" | "target" | "node_modules" | "test-results"
        ) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk_compact(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("compact") {
            out.insert(path.canonicalize().unwrap_or(path));
        }
    }
}

/// Find every exported `circuit` implementation named `circuit_name` across all
/// project `.compact` files (powers `textDocument/implementation`, e.g. jumping
/// from `trustRegistry.isRevoked(...)` in `identity_registry.compact` straight
/// to `export circuit isRevoked(...)` in `trust_registry.compact`!).
#[must_use]
pub fn find_circuit_implementations(
    cache: &WorkspaceCache,
    open_buffers: &[OpenBufferView],
    seed_path: &Path,
    circuit_name: &str,
) -> Vec<Location> {
    let mut open_by_path: HashMap<PathBuf, &OpenBufferView> = HashMap::new();
    for buf in open_buffers {
        let canonical = buf.path.canonicalize().unwrap_or_else(|_| buf.path.clone());
        open_by_path.insert(canonical, buf);
    }

    let mut out = Vec::new();
    for file in collect_workspace_compact_files(cache, seed_path, false) {
        if let Some(open) = open_by_path.get(&file) {
            for sym in &open.symbols {
                if sym.kind == CompactSymbolKind::Circuit
                    && sym.exported
                    && sym.name == circuit_name
                {
                    out.push(Location::new(open.uri.clone(), sym.selection_range));
                }
            }
        } else if let Some(cached) = cache.get_or_parse_file(&file) {
            if let Some(uri) = Uri::from_file_path(&file) {
                for sym in &cached.symbols {
                    if sym.kind == CompactSymbolKind::Circuit
                        && sym.exported
                        && sym.name == circuit_name
                    {
                        out.push(Location::new(uri.clone(), sym.selection_range));
                    }
                }
            }
        }
    }
    out
}

/// Find AST-accurate references to `ident` across all project `.compact` files
/// (preferring unsaved open editor buffers over on-disk copies).
#[must_use]
pub fn find_workspace_references(
    cache: &WorkspaceCache,
    open_buffers: &[OpenBufferView],
    seed_path: &Path,
    ident: &str,
    include_declaration: bool,
) -> Vec<Location> {
    let mut open_by_path: HashMap<PathBuf, &OpenBufferView> = HashMap::new();
    for buf in open_buffers {
        let canonical = buf.path.canonicalize().unwrap_or_else(|_| buf.path.clone());
        open_by_path.insert(canonical, buf);
    }

    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    for file in collect_workspace_compact_files(cache, seed_path, false) {
        visited.insert(file.clone());
        if let Some(open) = open_by_path.get(&file) {
            for occ in &open.occurrences {
                if occ.name == ident && (include_declaration || !occ.is_write) {
                    out.push(Location::new(open.uri.clone(), occ.range));
                }
            }
        } else if let Some(cached) = cache.get_or_parse_file(&file) {
            if let Some(uri) = Uri::from_file_path(&file) {
                for occ in &cached.occurrences {
                    if occ.name == ident && (include_declaration || !occ.is_write) {
                        out.push(Location::new(uri.clone(), occ.range));
                    }
                }
            }
        }
    }

    // Also include open buffers that aren't under `contracts/` (e.g. standalone scratch files).
    for buf in open_buffers {
        let canonical = buf.path.canonicalize().unwrap_or_else(|_| buf.path.clone());
        if visited.contains(&canonical) {
            continue;
        }
        for occ in &buf.occurrences {
            if occ.name == ident && (include_declaration || !occ.is_write) {
                out.push(Location::new(buf.uri.clone(), occ.range));
            }
        }
    }
    out
}

/// Build a [`CallHierarchyItem`] for a circuit or witness declaration.
#[must_use]
pub fn symbol_to_call_hierarchy_item(uri: &Uri, sym: &CompactSymbol) -> CallHierarchyItem {
    CallHierarchyItem {
        name: sym.name.clone(),
        kind: sym.kind.lsp_kind(),
        tags: None,
        detail: Some(sym.signature.clone()),
        uri: uri.clone(),
        range: sym.full_range,
        selection_range: sym.selection_range,
        data: None,
    }
}

/// Find every circuit or constructor in the open/workspace files that invokes
/// `target_name` (answers *"which circuits call this helper or read this witness?"*).
#[must_use]
pub fn find_incoming_calls(
    cache: &WorkspaceCache,
    open_buffers: &[OpenBufferView],
    seed_path: &Path,
    target_name: &str,
) -> Vec<CallHierarchyIncomingCall> {
    let mut open_by_path: HashMap<PathBuf, &OpenBufferView> = HashMap::new();
    for buf in open_buffers {
        let canonical = buf.path.canonicalize().unwrap_or_else(|_| buf.path.clone());
        open_by_path.insert(canonical, buf);
    }

    let mut out = Vec::new();
    let mut visited = BTreeSet::new();

    for file in collect_workspace_compact_files(cache, seed_path, false) {
        visited.insert(file.clone());
        if let Some(open) = open_by_path.get(&file) {
            collect_incoming_in_file(&open.uri, &open.symbols, &open.calls, target_name, &mut out);
        } else if let Some(cached) = cache.get_or_parse_file(&file) {
            if let Some(uri) = Uri::from_file_path(&file) {
                collect_incoming_in_file(
                    &uri,
                    &cached.symbols,
                    &cached.calls,
                    target_name,
                    &mut out,
                );
            }
        }
    }

    for buf in open_buffers {
        let canonical = buf.path.canonicalize().unwrap_or_else(|_| buf.path.clone());
        if !visited.contains(&canonical) {
            collect_incoming_in_file(&buf.uri, &buf.symbols, &buf.calls, target_name, &mut out);
        }
    }

    out
}

fn collect_incoming_in_file(
    uri: &Uri,
    symbols: &[CompactSymbol],
    calls: &[CallSite],
    target_name: &str,
    out: &mut Vec<CallHierarchyIncomingCall>,
) {
    for sym in symbols {
        if !matches!(
            sym.kind,
            CompactSymbolKind::Circuit | CompactSymbolKind::Constructor
        ) {
            continue;
        }
        let from_ranges: Vec<Range> = calls
            .iter()
            .filter(|c| c.callee == target_name && range_within(c.call_range, sym.full_range))
            .map(|c| c.call_range)
            .collect();
        if !from_ranges.is_empty() {
            out.push(CallHierarchyIncomingCall {
                from: symbol_to_call_hierarchy_item(uri, sym),
                from_ranges,
            });
        }
    }
}

/// Find every local circuit, witness, or imported circuit called from inside
/// `caller_name` in `uri`.
#[must_use]
pub fn find_outgoing_calls(
    uri: &Uri,
    symbols: &[CompactSymbol],
    imported: &[ImportedSymbol],
    calls: &[CallSite],
    caller_name: &str,
) -> Vec<CallHierarchyOutgoingCall> {
    let Some(caller) = symbols.iter().find(|s| {
        matches!(
            s.kind,
            CompactSymbolKind::Circuit | CompactSymbolKind::Constructor
        ) && s.name == caller_name
    }) else {
        return Vec::new();
    };

    let mut grouped: HashMap<String, Vec<Range>> = HashMap::new();
    for c in calls {
        if range_within(c.call_range, caller.full_range) {
            grouped
                .entry(c.callee.clone())
                .or_default()
                .push(c.call_range);
        }
    }

    let flat = flatten_symbols(symbols);
    let mut out = Vec::new();
    for (callee_name, from_ranges) in grouped {
        if let Some(target_sym) = flat.iter().find(|s| {
            matches!(
                s.kind,
                CompactSymbolKind::Circuit | CompactSymbolKind::Witness
            ) && s.name == callee_name
        }) {
            out.push(CallHierarchyOutgoingCall {
                to: symbol_to_call_hierarchy_item(uri, target_sym),
                from_ranges,
            });
        } else if let Some(imp) = imported.iter().find(|i| i.qualified_name == callee_name) {
            if let Some(target_uri) = Uri::from_file_path(&imp.target_path) {
                out.push(CallHierarchyOutgoingCall {
                    to: CallHierarchyItem {
                        name: imp.qualified_name.clone(),
                        kind: imp.kind.lsp_kind(),
                        tags: None,
                        detail: Some(imp.signature.clone()),
                        uri: target_uri,
                        range: imp.target_range,
                        selection_range: imp.target_range,
                        data: None,
                    },
                    from_ranges,
                });
            }
        }
    }
    out
}

fn range_within(inner: Range, outer: Range) -> bool {
    let starts_after = inner.start.line > outer.start.line
        || (inner.start.line == outer.start.line && inner.start.character >= outer.start.character);
    let ends_before = inner.end.line < outer.end.line
        || (inner.end.line == outer.end.line && inner.end.character <= outer.end.character);
    starts_after && ends_before
}

/// Search symbols across the workspace (`workspace/symbol`, `Cmd+T`) using the
/// mtime-keyed [`WorkspaceCache`].
#[must_use]
pub fn search_workspace_symbols(
    cache: &WorkspaceCache,
    seed_paths: &[PathBuf],
    query: &str,
) -> Vec<SymbolInformation> {
    let q = query.trim().to_ascii_lowercase();
    let mut visited = BTreeSet::new();
    let mut out = Vec::new();

    for seed in seed_paths {
        for file in collect_workspace_compact_files(cache, seed, true) {
            if !visited.insert(file.clone()) {
                continue;
            }
            let Some(cached) = cache.get_or_parse_file(&file) else {
                continue;
            };
            let Some(uri) = Uri::from_file_path(&file) else {
                continue;
            };
            let container = file.file_stem().map(|s| s.to_string_lossy().into_owned());

            for sym in flatten_symbols(&cached.symbols) {
                if !q.is_empty() && !sym.name.to_ascii_lowercase().contains(&q) {
                    continue;
                }
                #[allow(deprecated)]
                out.push(SymbolInformation {
                    name: sym.name.clone(),
                    kind: sym.kind.lsp_kind(),
                    tags: None,
                    deprecated: None,
                    location: Location::new(uri.clone(), sym.selection_range),
                    container_name: container.clone(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_index::LineIndex;
    use crate::syntax::{extract_imports, parse_compact};

    #[test]
    fn resolves_prefixed_imports_implementations_call_hierarchy_and_auto_imports() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("moonproof.toml"), "[project]\nname = \"demo\"\n").unwrap();

        let oz = root.join(".moonproof/deps/openzeppelin/access");
        std::fs::create_dir_all(&oz).unwrap();
        std::fs::write(
            oz.join("Ownable.compact"),
            "\
pragma language_version >= 0.28;
module Ownable {
  import CompactStandardLibrary;
  export circuit assertOnlyOwner(): [] { assert(true, \"ok\"); }
  export circuit initialize(initialOwner: Bytes<32>): [] {}
}
",
        )
        .unwrap();

        let oz_sec = root.join(".moonproof/deps/openzeppelin/security");
        std::fs::create_dir_all(&oz_sec).unwrap();
        std::fs::write(
            oz_sec.join("Pausable.compact"),
            "\
pragma language_version >= 0.28;
module Pausable {
  import CompactStandardLibrary;
  export circuit assertNotPaused(): [] { assert(true, \"ok\"); }
}
",
        )
        .unwrap();

        let trust = root.join("contracts/trust_registry.compact");
        std::fs::create_dir_all(trust.parent().unwrap()).unwrap();
        std::fs::write(
            &trust,
            "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
export circuit isRevoked(rootHash: Bytes<32>): Boolean { return false; }
",
        )
        .unwrap();

        let caller = root.join("contracts/predicate.compact");
        let text = "\
pragma language_version >= 0.28;
import CompactStandardLibrary;
import \"openzeppelin/access/Ownable\" prefix Ownable_;
contract TrustRegistry { circuit isRevoked(rootHash: Bytes<32>): Boolean; }
export ledger trustRegistry: TrustRegistry;
witness claimSalt(): Bytes<32>;
circuit assertNotRevoked(h: Bytes<32>): [] {
  assert(!trustRegistry.isRevoked(h), \"revoked\");
}
export circuit attestAge(h: Bytes<32>): [] {
  Ownable_assertOnlyOwner();
  const s = claimSalt();
  assertNotRevoked(h);
}
";
        std::fs::write(&caller, text).unwrap();

        let cache = WorkspaceCache::new();
        let idx = LineIndex::new(text);
        let tree = parse_compact(text).unwrap();
        let imports = extract_imports(text, &idx, &tree);

        // 1. Prefixed imports resolved via cache
        let resolved = resolve_imported_symbols(&cache, &caller, &imports);
        assert!(resolved
            .iter()
            .any(|s| s.qualified_name == "Ownable_assertOnlyOwner"));

        // 2. Auto-import discovers Pausable_assertNotPaused (not yet imported!)
        let auto = collect_auto_import_candidates(&cache, &caller, &imports);
        assert!(
            auto.iter()
                .any(|c| c.qualified_name == "Pausable_assertNotPaused"
                    && c.module_path == "openzeppelin/security/Pausable"),
            "{auto:?}"
        );

        // 3. Go-to-Implementation for `isRevoked` jumps to `trust_registry.compact`!
        let impls = find_circuit_implementations(&cache, &[], &caller, "isRevoked");
        assert_eq!(impls.len(), 1);
        assert!(impls[0]
            .uri
            .to_file_path()
            .unwrap()
            .ends_with("trust_registry.compact"));

        // 4. Call Hierarchy: incomingCalls on `claimSalt` finds `attestAge`; outgoingCalls on `attestAge` finds `claimSalt`, `assertNotRevoked`, `Ownable_assertOnlyOwner`!
        let parsed = cache.get_or_parse_file(&caller).unwrap();
        let caller_uri = Uri::from_file_path(&caller).unwrap();
        let incoming = find_incoming_calls(&cache, &[], &caller, "claimSalt");
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].from.name, "attestAge");

        let outgoing = find_outgoing_calls(
            &caller_uri,
            &parsed.symbols,
            &resolved,
            &parsed.calls,
            "attestAge",
        );
        let out_names: Vec<&str> = outgoing.iter().map(|o| o.to.name.as_str()).collect();
        assert!(out_names.contains(&"claimSalt"), "{out_names:?}");
        assert!(out_names.contains(&"assertNotRevoked"), "{out_names:?}");
        assert!(
            out_names.contains(&"Ownable_assertOnlyOwner"),
            "{out_names:?}"
        );
    }
}
