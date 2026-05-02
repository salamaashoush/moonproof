//! Shallow-clone the moonproof template repo into a per-(url, ref)
//! cache directory and hand back the `templates/` subtree.
//!
//! Cache layout: `<cache_root>/git/<slug>/<ref>/`. A clone is
//! considered fresh once the `<cache>/.moonproof-fetched` marker
//! exists; subsequent calls reuse it. `--ref` doubles as the cache
//! key, so refreshing means deleting the per-ref directory (or
//! passing a different ref).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Context, Result};

use super::source::cache_root;

/// Clone `url` at `git_ref` into a cached path and return the
/// templates root inside the clone (`<cache>/templates`). Reuses an
/// existing clone if one is present.
pub fn clone(url: &str, git_ref: &str) -> Result<PathBuf> {
    ensure_git_available()?;

    let target = git_cache_dir(url, git_ref)?;
    let templates = target.join("templates");
    if marker_path(&target).is_file() && templates.is_dir() {
        return Ok(templates);
    }

    if target.exists() {
        std::fs::remove_dir_all(&target)
            .with_context(|| format!("clear stale clone at {}", target.display()))?;
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create cache parent {}", parent.display()))?;
    }

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            git_ref,
            url,
        ])
        .arg(&target)
        .status()
        .context("invoke `git clone` (is git installed and on PATH?)")?;

    if !status.success() {
        if target.exists() {
            std::fs::remove_dir_all(&target).ok();
        }
        return Err(anyhow!(
            "git clone failed for {url}@{git_ref}; check the ref exists and you have network access"
        ));
    }

    if !templates.is_dir() {
        return Err(anyhow!(
            "cloned {url}@{git_ref} but no `templates/` directory exists at the repo root",
        ));
    }

    std::fs::write(marker_path(&target), git_ref)
        .with_context(|| format!("write fetch marker into {}", target.display()))?;
    Ok(templates)
}

fn git_cache_dir(url: &str, git_ref: &str) -> Result<PathBuf> {
    Ok(cache_root()?.join("git").join(slugify(url)).join(git_ref))
}

fn marker_path(dir: &Path) -> PathBuf {
    dir.join(".moonproof-fetched")
}

fn slugify(url: &str) -> String {
    url.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn ensure_git_available() -> Result<()> {
    let status = Command::new("git")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("`git` binary not found on PATH")?;
    if !status.success() {
        return Err(anyhow!("`git --version` failed (status {status})"));
    }
    Ok(())
}
