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
