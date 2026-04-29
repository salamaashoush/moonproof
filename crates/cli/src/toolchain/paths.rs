//! Filesystem layout for installed compactc toolchains.
//!
//! - `~/.compact/versions/<version>/`  installed binary tree per version
//! - `~/.compact/active-version`       text file holding the active label
//! - `~/.compact/cache/`               downloaded installer scripts +
//!                                     archives, kept for re-verify

use std::path::PathBuf;

use anyhow::Result;

const COMPACT_DIR: &str = ".compact";

pub fn root() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("no home dir"))?;
    Ok(home.join(COMPACT_DIR))
}

pub fn versions_dir() -> Result<PathBuf> {
    Ok(root()?.join("versions"))
}

pub fn version_dir(version: &str) -> Result<PathBuf> {
    Ok(versions_dir()?.join(version))
}

pub fn active_version_file() -> Result<PathBuf> {
    Ok(root()?.join("active-version"))
}

pub fn cache_dir() -> Result<PathBuf> {
    Ok(root()?.join("cache"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_compose_under_compact_root() {
        let root = root().unwrap();
        assert!(root.ends_with(".compact"));
        let v = version_dir("0.30.0").unwrap();
        assert!(v.ends_with(".compact/versions/0.30.0"));
        let active = active_version_file().unwrap();
        assert!(active.ends_with(".compact/active-version"));
    }
}
