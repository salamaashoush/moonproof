//! Path resolution for moonproof config files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const PROJECT_FILENAME: &str = "moonproof.toml";
const USER_DIR_NAME: &str = "moonproof";
const USER_FILENAME: &str = "config.toml";

/// Which scope a config-file path is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum Scope {
    Project,
    User,
}

/// Locate the project-level `moonproof.toml` by walking from `start`
/// up to the filesystem root. Returns `None` when no project file is
/// found (the user is invoking moonproof outside any project).
pub fn walk_project_root(start: &Path) -> Option<PathBuf> {
    let mut cursor = start;
    loop {
        let candidate = cursor.join(PROJECT_FILENAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        cursor = cursor.parent()?;
    }
}

/// Project config path resolved from the current working directory.
pub fn project_path() -> Result<Option<PathBuf>> {
    let cwd = std::env::current_dir().context("getting current working directory")?;
    Ok(walk_project_root(&cwd))
}

/// User config file path under XDG / Known Folder / macOS Standard
/// Directories. Errors only if the home directory itself can't be
/// resolved on the host.
pub fn user_path() -> Result<PathBuf> {
    let cfg = dirs::config_dir()
        .ok_or_else(|| anyhow::anyhow!("no XDG / Known Folder config dir available"))?;
    Ok(cfg.join(USER_DIR_NAME).join(USER_FILENAME))
}

/// Path corresponding to the requested scope. For `Scope::Project`
/// returns `None` when no project config exists in the walk.
pub fn scope_path(scope: Scope) -> Result<Option<PathBuf>> {
    match scope {
        Scope::Project => project_path(),
        Scope::User => Ok(Some(user_path()?)),
    }
}

// =====================================================================
// Per-contract `managed/<name>/` artifact tree
// =====================================================================
//
// Mirrors midnight's published convention (see `OwlID/.../managed/`,
// `example-counter/.../managed/`): every artifact for one contract
// lives under a single `managed/<name>/` umbrella with four canonical
// subdirs:
//
//   managed/<name>/contract/    codegen-emitted host bindings
//   managed/<name>/compiler/    contract-info.json + runtime-ir.cbor
//   managed/<name>/zkir/        *.zkir + *.bzkir per circuit
//   managed/<name>/keys/        *.prover + *.verifier per circuit
//
// Centralizing every per-contract artifact under one root avoids the
// scattered `zk/<name>/` + `src/contracts/<name>.<ext>` layout that
// preceded this and matches what midnight's tooling (compactc fork +
// upstream codegen) emits natively.

/// `<project_root>/managed/<contract_name>/` — the per-contract root.
#[must_use]
pub fn managed_dir(project_root: &Path, contract_name: &str) -> PathBuf {
    project_root.join("managed").join(contract_name)
}

/// Resolve a contract's compiled output directory: `[contracts.<name>].output_dir`
/// when configured, otherwise `<project_root>/managed/<name>/`.
#[must_use]
pub fn contract_output_dir(
    project_root: &Path,
    name: &str,
    section: &crate::schema::ContractSection,
) -> PathBuf {
    if let Some(dir) = &section.output_dir {
        return project_root.join(dir);
    }
    managed_dir(project_root, name)
}

/// Resolve the path to `runtime-ir.cbor` inside `contract_dir`, preferring
/// compactc's nested `compiler/runtime-ir.cbor` layout and falling back to
/// the flat `runtime-ir.cbor` layout.
#[must_use]
pub fn locate_runtime_ir(contract_dir: &Path) -> PathBuf {
    let nested = contract_dir.join("compiler").join("runtime-ir.cbor");
    if nested.exists() {
        return nested;
    }
    contract_dir.join("runtime-ir.cbor")
}

/// Like [`locate_runtime_ir`], returning `None` when neither path exists on disk.
#[must_use]
pub fn find_runtime_ir(contract_dir: &Path) -> Option<PathBuf> {
    let path = locate_runtime_ir(contract_dir);
    path.is_file().then_some(path)
}

/// `<project_root>/managed/<contract_name>/compiler/` — compactc
/// metadata: `contract-info.json`, `runtime-ir.cbor`, `manifest.toml`.
/// Also where the runtime-ir lives that codegen reads.
pub fn managed_compiler_dir(project_root: &Path, contract_name: &str) -> PathBuf {
    managed_dir(project_root, contract_name).join("compiler")
}

/// `<project_root>/managed/<contract_name>/zkir/` — `<circuit>.zkir`
/// and `<circuit>.bzkir` per provable circuit.
pub fn managed_zkir_dir(project_root: &Path, contract_name: &str) -> PathBuf {
    managed_dir(project_root, contract_name).join("zkir")
}

/// `<project_root>/managed/<contract_name>/keys/` — `<circuit>.prover`
/// and `<circuit>.verifier` per provable circuit.
pub fn managed_keys_dir(project_root: &Path, contract_name: &str) -> PathBuf {
    managed_dir(project_root, contract_name).join("keys")
}

/// `<project_root>/managed/<contract_name>/contract/` — codegen output
/// (typed host bindings). The emitted file lives at
/// `contract/<contract_name>.<ext>` for file-as-module languages and
/// `contract/<contract_name>/<contract_name>.<ext>` for per-package
/// languages (kotlin / csharp / go).
pub fn managed_contract_dir(project_root: &Path, contract_name: &str) -> PathBuf {
    managed_dir(project_root, contract_name).join("contract")
}

/// `<project_root>/.moonproof/types/` — TypeScript declarations for the
/// project's test files, generated by `moonproof build`.
pub fn types_dir(project_root: &Path) -> PathBuf {
    project_root.join(".moonproof").join("types")
}

/// `<project_root>/.moonproof/deps/` — materialized Compact library
/// dependencies installed by `moonproof pkg` and forwarded to
/// `compactc --compact-path`.
#[must_use]
pub fn deps_dir(project_root: &Path) -> PathBuf {
    project_root.join(".moonproof").join("deps")
}

/// `<project_root>/moonproof.lock` — deterministic lockfile pinning
/// installed Compact package revisions and SHA-256 tree hashes.
#[must_use]
pub fn lockfile_path(project_root: &Path) -> PathBuf {
    project_root.join("moonproof.lock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_finds_moonproof_toml_in_parent_chain() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(PROJECT_FILENAME), "").unwrap();
        let nested = root.join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        let found = walk_project_root(&nested).unwrap();
        assert_eq!(found, root.join(PROJECT_FILENAME));
    }

    #[test]
    fn walk_returns_none_when_no_moonproof_toml_above() {
        let dir = tempfile::tempdir().unwrap();
        assert!(walk_project_root(dir.path()).is_none());
    }

    #[test]
    fn user_path_lives_under_xdg_config_moonproof_directory() {
        let p = user_path().unwrap();
        assert!(p.ends_with(format!("{USER_DIR_NAME}/{USER_FILENAME}")));
    }

    #[test]
    fn scope_path_routes_to_project_or_user() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(PROJECT_FILENAME), "").unwrap();
        let project = walk_project_root(root).unwrap();
        assert_eq!(project, root.join(PROJECT_FILENAME));
        let user = scope_path(Scope::User).unwrap().unwrap();
        assert!(user.to_string_lossy().contains("moonproof"));
    }
}
