//! Multi-file Compact workspace index & prefixed-import resolver.
//!
//! Resolves `import "openzeppelin/access/Ownable" prefix Ownable_;` into real
//! cross-file symbols (`Ownable_initialize`, `Ownable_assertOnlyOwner`, ...)
//! with upstream signatures, doc comments, and file+range locations, and powers
//! `workspace/symbol` (`Cmd+T`) and cross-file references across the project.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use tower_lsp_server::ls_types::{Location, Range, SymbolInformation, Uri};

use crate::analysis::{discover_project, resolve_import_path};
use crate::line_index::LineIndex;
use crate::syntax::{
    extract_symbols, flatten_symbols, parse_compact, CompactImport, CompactSymbol,
    CompactSymbolKind, ParamInfo,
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

/// Resolve all symbols brought into scope by `imports` of `source_path`.
#[must_use]
pub fn resolve_imported_symbols(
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
        let Ok(raw) = std::fs::read_to_string(&target_path) else {
            continue;
        };
        let Some(tree) = parse_compact(&raw) else {
            continue;
        };
        let idx = LineIndex::new(&raw);
        let symbols = extract_symbols(&raw, &idx, &tree);

        // Exported declarations live either at top level or inside a `module Foo { ... }`.
        let mut exported_decls: Vec<&CompactSymbol> = Vec::new();
        for sym in &symbols {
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

/// Collect all `.compact` source files belonging to the project rooted around
/// `seed_path` (project contracts + `contracts/` + installed `.moonproof/deps/`).
#[must_use]
pub fn collect_workspace_compact_files(seed_path: &Path, include_deps: bool) -> Vec<PathBuf> {
    let project = discover_project(seed_path);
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

/// Search symbols across the workspace (`workspace/symbol`, `Cmd+T`).
#[must_use]
pub fn search_workspace_symbols(
    seed_paths: &[PathBuf],
    query: &str,
) -> Vec<SymbolInformation> {
    let q = query.trim().to_ascii_lowercase();
    let mut visited = BTreeSet::new();
    let mut out = Vec::new();

    for seed in seed_paths {
        for file in collect_workspace_compact_files(seed, true) {
            if !visited.insert(file.clone()) {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&file) else {
                continue;
            };
            let Some(tree) = parse_compact(&raw) else {
                continue;
            };
            let Some(uri) = Uri::from_file_path(&file) else {
                continue;
            };
            let idx = LineIndex::new(&raw);
            let symbols = extract_symbols(&raw, &idx, &tree);
            let container = file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned());

            for sym in flatten_symbols(&symbols) {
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
    use crate::syntax::extract_imports;

    #[test]
    fn resolves_prefixed_openzeppelin_imports_cross_file() {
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
  export ledger _owner: Bytes<32>;
  // Restricts circuit to the current owner.
  export circuit assertOnlyOwner(): [] {
    assert(true, \"ok\");
  }
  export circuit initialize(initialOwner: Bytes<32>): [] {
    _owner = disclose(initialOwner);
  }
}
",
        )
        .unwrap();

        let contract = root.join("contracts/vault.compact");
        std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
        let text = "\
pragma language_version >= 0.28;
import \"openzeppelin/access/Ownable\" prefix Ownable_;
export circuit guarded(): [] {
  Ownable_assertOnlyOwner();
}
";
        std::fs::write(&contract, text).unwrap();

        let idx = LineIndex::new(text);
        let tree = parse_compact(text).unwrap();
        let imports = extract_imports(text, &idx, &tree);

        let resolved = resolve_imported_symbols(&contract, &imports);
        let assert_owner = resolved
            .iter()
            .find(|s| s.qualified_name == "Ownable_assertOnlyOwner")
            .expect("Ownable_assertOnlyOwner resolved");
        assert_eq!(assert_owner.kind, CompactSymbolKind::Circuit);
        assert_eq!(
            assert_owner.doc_comment.as_deref(),
            Some("Restricts circuit to the current owner.")
        );

        let init = resolved
            .iter()
            .find(|s| s.qualified_name == "Ownable_initialize")
            .expect("Ownable_initialize resolved");
        assert_eq!(init.params.len(), 1);
        assert_eq!(init.params[0].name, "initialOwner");

        let ws_syms = search_workspace_symbols(std::slice::from_ref(&contract), "assertOnly");
        assert_eq!(ws_syms.len(), 1);
        assert_eq!(ws_syms[0].name, "assertOnlyOwner");
    }
}
