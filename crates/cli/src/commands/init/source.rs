//! Resolve the template tree the scaffolder should read from.
//!
//! Three providers, in priority order: explicit local path, the
//! bundle baked into the binary, or a shallow git clone of the
//! configured repo. The git provider falls back to the bundle if
//! `git` is unavailable or the remote ref can't be fetched, so
//! `moonproof init` keeps working offline.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use include_dir::{include_dir, Dir};

use crate::cli::InitArgs;

use super::fetch;

/// Default git remote that hosts the canonical templates. ssh form
/// because the moonproof repo is private — relies on the user's ssh
/// keys for both the template clone and the emitted cargo deps.
/// Override with `--source <url>` if you have https credentials wired
/// up instead.
pub const DEFAULT_REPO: &str = "ssh://git@github.com/salamaashoush/moonproof.git";

/// Default ref fetched when `--ref` isn't supplied. `main` keeps
/// unreleased CLI builds working before any version tags exist; once
/// release tags ship, swap this for `concat!("v", env!("CARGO_PKG_VERSION"))`.
pub const DEFAULT_REF: &str = "main";

/// Bundle compiled into the binary so `moonproof init --offline`
/// works on machines with no git or network. The path is relative to
/// `crates/cli/Cargo.toml`.
static BUNDLED_TEMPLATES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../templates");

#[derive(Debug)]
pub enum TemplateSource {
    Local {
        root: PathBuf,
    },
    Bundled {
        root: PathBuf,
    },
    Github {
        url: String,
        git_ref: String,
        root: PathBuf,
    },
}

impl TemplateSource {
    pub fn resolve(args: &InitArgs) -> Result<Self> {
        if let Some(path) = &args.local_templates {
            let canonical = std::fs::canonicalize(path).with_context(|| {
                format!(
                    "--local-templates {}: not a valid directory",
                    path.display()
                )
            })?;
            return Ok(Self::Local { root: canonical });
        }
        // The templates compiled into this binary match its version;
        // GitHub is only consulted when the caller names a source or ref.
        if args.offline || (args.source.is_none() && args.git_ref.is_none()) {
            return Ok(Self::Bundled {
                root: materialize_bundled()?,
            });
        }
        let url = args
            .source
            .clone()
            .unwrap_or_else(|| DEFAULT_REPO.to_string());
        let git_ref = args
            .git_ref
            .clone()
            .unwrap_or_else(|| DEFAULT_REF.to_string());
        match fetch::clone(&url, &git_ref) {
            Ok(root) => Ok(Self::Github { url, git_ref, root }),
            Err(e) => {
                crate::output::warn(&format!(
                    "github fetch failed ({e:#}); falling back to bundled templates"
                ));
                Ok(Self::Bundled {
                    root: materialize_bundled()?,
                })
            }
        }
    }

    pub fn root(&self) -> Result<PathBuf> {
        Ok(match self {
            Self::Local { root } | Self::Bundled { root } | Self::Github { root, .. } => {
                root.clone()
            }
        })
    }

    pub fn repo_url(&self) -> String {
        match self {
            Self::Github { url, .. } => url.clone(),
            _ => DEFAULT_REPO.to_string(),
        }
    }

    /// The ref the scaffold's moonproof dependencies pin to: the fetched
    /// ref, or else the commit this binary was built from, so a project
    /// compiles against the moonproof it was scaffolded by.
    pub fn git_ref(&self) -> String {
        match self {
            Self::Github { git_ref, .. } => git_ref.clone(),
            _ => built_from_commit().unwrap_or(DEFAULT_REF).to_string(),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Local { root } => format!("local:{}", root.display()),
            Self::Bundled { .. } => format!("bundled@{}", env!("CARGO_PKG_VERSION")),
            Self::Github { url, git_ref, .. } => format!("{url}@{git_ref}"),
        }
    }
}

/// Extract the in-binary template bundle to a stable cache path so
/// the rest of the scaffolder can treat every source the same (a
/// directory tree on disk).
pub(super) fn materialize_bundled() -> Result<PathBuf> {
    let cache = bundled_cache_dir()?;
    if marker_path(&cache).is_file() {
        return Ok(cache);
    }
    if cache.exists() {
        std::fs::remove_dir_all(&cache).with_context(|| {
            format!("clear stale bundled-templates cache at {}", cache.display())
        })?;
    }
    std::fs::create_dir_all(&cache)
        .with_context(|| format!("create bundled-templates cache at {}", cache.display()))?;
    BUNDLED_TEMPLATES
        .extract(&cache)
        .with_context(|| format!("extract bundled templates into {}", cache.display()))?;
    std::fs::write(marker_path(&cache), env!("CARGO_PKG_VERSION"))
        .with_context(|| format!("write bundle marker into {}", cache.display()))?;
    Ok(cache)
}

/// Keyed by what the bundle holds, not the crate version alone: two
/// builds of one version can bundle different templates, and the second
/// must not scaffold from the first's extraction.
fn bundled_cache_dir() -> Result<PathBuf> {
    Ok(cache_root()?.join("bundled").join(format!(
        "{}-{}",
        env!("CARGO_PKG_VERSION"),
        bundle_digest()
    )))
}

fn bundle_digest() -> String {
    use sha2::{Digest, Sha256};

    fn visit(dir: &Dir<'_>, hasher: &mut Sha256) {
        for file in dir.files() {
            hasher.update(file.path().to_string_lossy().as_bytes());
            hasher.update([0]);
            hasher.update((file.contents().len() as u64).to_le_bytes());
            hasher.update(file.contents());
        }
        for sub in dir.dirs() {
            visit(sub, hasher);
        }
    }
    let mut hasher = Sha256::new();
    visit(&BUNDLED_TEMPLATES, &mut hasher);
    hex::encode(&hasher.finalize()[..8])
}

fn marker_path(cache: &Path) -> PathBuf {
    cache.join(".moonproof-bundle-version")
}

/// Root cache dir for every template provider. Test code can override
/// it via `MOONPROOF_TEMPLATE_CACHE` so parallel tests don't collide.
pub(super) fn cache_root() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("MOONPROOF_TEMPLATE_CACHE") {
        return Ok(PathBuf::from(p));
    }
    Ok(dirs::cache_dir()
        .context("cache dir unknown for this platform")?
        .join("moonproof")
        .join("templates"))
}

/// The full commit SHA this binary was built from, when the build
/// recorded one (a build outside a git checkout does not).
fn built_from_commit() -> Option<&'static str> {
    let sha = env!("VERGEN_GIT_SHA");
    (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundle_cache_is_keyed_by_its_contents() {
        let dir = bundled_cache_dir().unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(
            name,
            format!("{}-{}", env!("CARGO_PKG_VERSION"), bundle_digest())
        );
    }

    #[test]
    fn every_language_template_bundles_its_tests() {
        for path in [
            "rust/counter/tests/circuit_simulation.rs",
            "typescript/counter/tests/counter.test.ts",
            "typescript/counter/scripts/simulate.ts",
            "python/counter/tests/test_counter.py",
            "python/counter/scripts/simulate.py",
            "go/counter/counter_test.go",
            "go/counter/scripts/simulate/main.go",
            "kotlin/counter/src/test/kotlin/CounterTest.kt",
            "swift/counter/Tests/CounterTests.swift",
            "csharp/counter/tests/CounterTests.cs",
            "ruby/counter/tests/counter_test.rb",
            "ruby/counter/scripts/simulate.rb",
        ] {
            assert!(
                BUNDLED_TEMPLATES.get_file(path).is_some(),
                "{path} is not bundled"
            );
        }
    }
}
