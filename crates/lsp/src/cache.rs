//! Mtime-keyed in-memory [`WorkspaceCache`] for sub-millisecond LSP requests.
//!
//! Avoids re-walking parent directories, re-parsing `moonproof.toml`,
//! re-reading `.moonproof-profile`, and re-parsing `.moonproof/deps/**/*.compact`
//! on every keystroke, hover, completion, `CodeLens`, or workspace symbol query.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use dashmap::DashMap;

use crate::analysis::{
    discover_project, load_circuit_profile_hints, CircuitProfileHint, ProjectContext,
};
use crate::line_index::LineIndex;
use crate::syntax::{
    collect_call_sites, collect_identifier_occurrences, extract_imports, extract_symbols,
    parse_compact, CallSite, CompactImport, CompactSymbol, IdentifierOccurrence,
};

/// Cached parsed representation of an on-disk `.compact` file.
#[derive(Debug, Clone)]
pub struct CachedCompactFile {
    pub mtime: Option<SystemTime>,
    pub text: String,
    pub symbols: Vec<CompactSymbol>,
    pub imports: Vec<CompactImport>,
    pub occurrences: Vec<IdentifierOccurrence>,
    pub calls: Vec<CallSite>,
}

#[derive(Debug, Clone)]
struct CachedProject {
    manifest_mtime: Option<SystemTime>,
    context: ProjectContext,
}

#[derive(Debug, Clone)]
struct CachedProfile {
    profile_mtime: Option<SystemTime>,
    hints: BTreeMap<String, CircuitProfileHint>,
}

/// Thread-safe, mtime-validated workspace cache shared across all LSP handlers.
#[derive(Debug, Default)]
pub struct WorkspaceCache {
    files: DashMap<PathBuf, Arc<CachedCompactFile>>,
    projects: DashMap<PathBuf, CachedProject>,
    profiles: DashMap<PathBuf, CachedProfile>,
}

impl WorkspaceCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Return cached parsed metadata for `path`, re-parsing only if the file's
    /// modification timestamp changed.
    #[must_use]
    pub fn get_or_parse_file(&self, path: &Path) -> Option<Arc<CachedCompactFile>> {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let mtime = file_mtime(&canonical);

        if let Some(entry) = self.files.get(&canonical) {
            if entry.mtime == mtime {
                return Some(Arc::clone(entry.value()));
            }
        }

        let text = std::fs::read_to_string(&canonical).ok()?;
        let tree = parse_compact(&text)?;
        let idx = LineIndex::new(&text);
        let symbols = extract_symbols(&text, &idx, &tree);
        let imports = extract_imports(&text, &idx, &tree);
        let occurrences = collect_identifier_occurrences(&text, &idx, &tree);
        let calls = collect_call_sites(&text, &idx, &tree);

        let parsed = Arc::new(CachedCompactFile {
            mtime,
            text,
            symbols,
            imports,
            occurrences,
            calls,
        });
        self.files.insert(canonical, Arc::clone(&parsed));
        Some(parsed)
    }

    /// Return cached [`ProjectContext`] for `source_path`, re-reading
    /// `moonproof.toml` only when its mtime changes.
    #[must_use]
    pub fn project_for(&self, source_path: &Path) -> ProjectContext {
        let dir_key = source_path.parent().unwrap_or(source_path).to_path_buf();
        if let Some(entry) = self.projects.get(&dir_key) {
            let current_mtime = entry
                .context
                .root
                .as_ref()
                .and_then(|r| file_mtime(&r.join("moonproof.toml")));
            if current_mtime == entry.manifest_mtime {
                return entry.context.clone();
            }
        }

        let ctx = discover_project(source_path);
        let manifest_mtime = ctx
            .root
            .as_ref()
            .and_then(|r| file_mtime(&r.join("moonproof.toml")));
        self.projects.insert(
            dir_key,
            CachedProject {
                manifest_mtime,
                context: ctx.clone(),
            },
        );
        ctx
    }

    /// Return cached `.moonproof-profile` hints for `source_path`, re-reading
    /// only when `.moonproof-profile` mtime changes.
    #[must_use]
    pub fn profile_hints_for(&self, source_path: &Path) -> BTreeMap<String, CircuitProfileHint> {
        let project = self.project_for(source_path);
        let Some(root) = project.root else {
            return BTreeMap::new();
        };
        let profile_mtime = file_mtime(&root.join(".moonproof-profile"));
        let key = source_path.to_path_buf();

        if let Some(entry) = self.profiles.get(&key) {
            if entry.profile_mtime == profile_mtime {
                return entry.hints.clone();
            }
        }

        let hints = load_circuit_profile_hints(source_path);
        self.profiles.insert(
            key,
            CachedProfile {
                profile_mtime,
                hints: hints.clone(),
            },
        );
        hints
    }

    /// Invalidate cached entries when a watched file changes on disk.
    pub fn invalidate_path(&self, path: &Path) {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.files.remove(&canonical);
        if path.file_name().and_then(|n| n.to_str()) == Some("moonproof.toml") {
            self.projects.clear();
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(".moonproof-profile") {
            self.profiles.clear();
        }
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_cache_serves_warm_hits_without_reparsing() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("counter.compact");
        std::fs::write(
            &file,
            "pragma language_version >= 0.28;\nexport ledger round: Counter;\n",
        )
        .unwrap();

        let cache = WorkspaceCache::new();
        let first = cache.get_or_parse_file(&file).expect("first parse");
        let second = cache.get_or_parse_file(&file).expect("cache hit");
        assert!(
            Arc::ptr_eq(&first, &second),
            "expected identical Arc on warm cache hit"
        );

        cache.invalidate_path(&file);
        let third = cache
            .get_or_parse_file(&file)
            .expect("post-invalidate parse");
        assert!(!Arc::ptr_eq(&first, &third));
    }
}
