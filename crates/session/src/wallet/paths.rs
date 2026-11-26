//! Wallet directory layout per scope.
//!
//! - `Scope::Project` → `<project_root>/.moonproof/wallets/`
//! - `Scope::User`    → `<dirs::config_dir>/moonproof/wallets/`
//!
//! The user scope follows XDG (`~/.config/moonproof` on Linux) — the
//! same per-user root `config.toml` lives under and the desktop app
//! reads, so the CLI and app share one set of wallets. The project
//! scope keeps a gitignored `<project_root>/.moonproof/` (like `.git`),
//! matching what `moonproof init` scaffolds. The directory is created
//! lazily when the first wallet is written.
//!
//! Older releases stored these files under `<base>/keystores/`; the
//! directory is renamed to `wallets/` in place on first access (see
//! [`migrate_legacy_dir`]) so existing wallets keep working.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use moonproof_keystore::format;

use moonproof_config::paths as config_paths;

use crate::Scope;

/// Project-local moonproof dir — gitignored, at the project root.
const PROJECT_DIR_NAME: &str = ".moonproof";
/// User-scope moonproof dir — joined under `dirs::config_dir()`
/// (XDG `~/.config/moonproof`), where `config.toml` already lives.
const USER_DIR_NAME: &str = "moonproof";
/// Subdirectory holding the encrypted wallet files.
const WALLET_SUBDIR: &str = "wallets";
/// Pre-rename subdirectory name, migrated to [`WALLET_SUBDIR`] on access.
const LEGACY_WALLET_SUBDIR: &str = "keystores";

/// The user-scope moonproof home — `dirs::config_dir()/moonproof`
/// (XDG `~/.config/moonproof` on Linux). The single per-user root
/// shared by the CLI and the desktop app: `config.toml`, `wallets/`,
/// and the wallet snapshot store all live under it. cwd-independent, so
/// wallet-keyed artefacts resume no matter where `moonproof` runs.
pub fn user_base_dir() -> Result<PathBuf> {
    let cfg = dirs::config_dir()
        .ok_or_else(|| anyhow::anyhow!("no XDG / Known Folder config dir available"))?;
    Ok(cfg.join(USER_DIR_NAME))
}

/// Directory that holds encrypted wallet files for `scope`. Project
/// scope errors when invoked outside any moonproof project.
pub fn wallets_dir(scope: Scope) -> Result<PathBuf> {
    let base = match scope {
        Scope::Project => project_root()?.join(PROJECT_DIR_NAME),
        Scope::User => user_base_dir()?,
    };
    let dir = base.join(WALLET_SUBDIR);
    migrate_legacy_dir(&base, &dir);
    Ok(dir)
}

/// One-time, in-place migration: older releases stored wallet files
/// under `<base>/keystores/`. Move every file from there into the new
/// `wallets/` directory (which may already exist — it also holds the
/// per-wallet snapshot redb stores), skipping name conflicts, then
/// remove the now-empty legacy directory. Best-effort and
/// non-destructive: a conflict or error leaves the original file in
/// place rather than clobbering anything.
fn migrate_legacy_dir(base: &Path, new_dir: &Path) {
    let legacy = base.join(LEGACY_WALLET_SUBDIR);
    if !legacy.is_dir() {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(new_dir) {
        tracing::warn!("could not create wallets dir {}: {e}", new_dir.display());
        return;
    }
    let entries = match std::fs::read_dir(&legacy) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!(
                "could not read legacy wallets dir {}: {e}",
                legacy.display()
            );
            return;
        }
    };
    for entry in entries.flatten() {
        let from = entry.path();
        let Some(name) = from.file_name() else {
            continue;
        };
        let to = new_dir.join(name);
        if to.exists() {
            continue; // never clobber an existing wallet
        }
        match std::fs::rename(&from, &to) {
            Ok(()) => tracing::info!("migrated wallet {} -> {}", from.display(), to.display()),
            Err(e) => tracing::warn!(
                "could not migrate {} -> {}: {e}",
                from.display(),
                to.display()
            ),
        }
    }
    // Remove the legacy dir only if it's now empty (rename left nothing).
    let _ = std::fs::remove_dir(&legacy);
}

/// Full path of the wallet file for `(scope, name)`. Validates the
/// name (no path separators, no empty / `.` / `..`).
pub fn keystore_path(scope: Scope, name: &str) -> Result<PathBuf> {
    let dir = wallets_dir(scope)?;
    format::keystore_path(&dir, name).map_err(|e| anyhow::anyhow!("{e}"))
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

/// Enumerate wallet files in `scope`'s directory. Returns the
/// basenames (without extension); `Vec::new()` when the directory
/// doesn't exist.
pub fn list_keystore_names(scope: Scope) -> Result<Vec<String>> {
    let dir = wallets_dir(scope)?;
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
    fn wallets_dir_for_user_scope_lives_under_xdg_config() {
        let dir = wallets_dir(Scope::User).unwrap();
        assert!(dir.ends_with(format!("{USER_DIR_NAME}/{WALLET_SUBDIR}")));
        // XDG config root, never a home dotfile.
        assert!(dir.starts_with(dirs::config_dir().unwrap()));
    }

    #[test]
    fn keystore_path_for_user_scope_uses_json_extension() {
        let p = keystore_path(Scope::User, "dev").unwrap();
        assert!(p.to_string_lossy().ends_with("/wallets/dev.json"));
    }

    #[test]
    fn keystore_path_rejects_path_separators() {
        let r = keystore_path(Scope::User, "a/b");
        assert!(r.is_err());
    }
}
