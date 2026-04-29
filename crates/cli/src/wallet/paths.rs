//! Keystore directory layout per scope.
//!
//! - `Scope::Project` → `<project_root>/.moonproof/keystores/`
//! - `Scope::User`    → `<dirs::home_dir>/.moonproof/keystores/`
//!
//! The directory is created lazily when the first keystore is
//! written. Both layouts mirror what `moonproof init` scaffolds
//! into the project's `.moonproof/` and gitignores accordingly.

use std::path::PathBuf;

use anyhow::{Context, Result};
use moonproof_keystore::format;

use crate::cli::Scope;
use crate::config::paths as config_paths;

const KEYSTORE_DIR_NAME: &str = ".moonproof";
const KEYSTORE_SUBDIR: &str = "keystores";

/// Directory that holds encrypted keystore files for `scope`. Project
/// scope errors when invoked outside any moonproof project.
pub fn keystores_dir(scope: Scope) -> Result<PathBuf> {
    let base = match scope {
        Scope::Project => project_root()?,
        Scope::User => {
            dirs::home_dir().ok_or_else(|| anyhow::anyhow!("no home directory available"))?
        }
    };
    Ok(base.join(KEYSTORE_DIR_NAME).join(KEYSTORE_SUBDIR))
}

/// Full path of the keystore file for `(scope, name)`. Validates the
/// name (no path separators, no empty / `.` / `..`).
pub fn keystore_path(scope: Scope, name: &str) -> Result<PathBuf> {
    let dir = keystores_dir(scope)?;
    Ok(format::keystore_path(&dir, name).map_err(|e| anyhow::anyhow!("{e}"))?)
}

fn project_root() -> Result<PathBuf> {
    config_paths::project_path()?
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no project moonproof.toml in this directory tree; cd into a project, run \
                 `moonproof init`, or pass --scope user"
            )
        })
}

/// Enumerate keystore files in `scope`'s directory. Returns the
/// basenames (without extension); `Vec::new()` when the directory
/// doesn't exist.
pub fn list_keystore_names(scope: Scope) -> Result<Vec<String>> {
    let dir = keystores_dir(scope)?;
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            out.push(stem.to_owned());
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystores_dir_for_user_scope_lives_under_home() {
        let dir = keystores_dir(Scope::User).unwrap();
        assert!(dir.ends_with(format!("{KEYSTORE_DIR_NAME}/{KEYSTORE_SUBDIR}")));
    }

    #[test]
    fn keystore_path_for_user_scope_uses_json_extension() {
        let p = keystore_path(Scope::User, "dev").unwrap();
        assert!(p.to_string_lossy().ends_with("/keystores/dev.json"));
    }

    #[test]
    fn keystore_path_rejects_path_separators() {
        let r = keystore_path(Scope::User, "a/b");
        assert!(r.is_err());
    }
}
