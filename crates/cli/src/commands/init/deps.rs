//! Compute the right-hand side of every moonproof Cargo dep that
//! ships in the rust scaffold, parameterised by `--deps` mode +
//! `--ref` + workspace location.
//!
//! Three modes:
//!
//! - `Https` (default): `{ git = "https://...", <ref-pin> }`. Works
//!   against public repos with no auth, and against private repos
//!   when the scaffolded project's `.cargo/config.toml` enables
//!   `net.git-fetch-with-cli`. The ref-pin shape is auto-detected
//!   from the ref string (40-hex → `rev`, `vN.x` → `tag`, else
//!   `branch`; bare `main`/`master` emits no pin so cargo follows
//!   the default branch).
//!
//! - `Ssh`: same as Https but the URL is rewritten to `ssh://...`.
//!   Useful for private repos when the user has ssh keys but no
//!   gh-cli / credential helper.
//!
//! - `LocalPaths`: `{ path = "<workspace>/crates/<dir>" }`. Lets a
//!   developer working inside the moonproof repo (or alongside it)
//!   build a scaffolded project against unpublished crates.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

use crate::cli::DepMode;

/// Subset of the workspace's moonproof crates the rust scaffold pulls
/// in. Indexed in the same order as [`ScaffoldDeps`]'s fields.
/// Templates depend on `moonproof-dapp` for the lifecycle surface —
/// it re-exports the providers framework, deploy/find/call helpers,
/// and the project/keystore/network plumbing under one stable
/// crate name. `moonproof-runtime` is also listed because the
/// codegen-emitted contract code expands `::moonproof_runtime::*`
/// paths and needs the crate name on the rust scaffold's classpath.
const SCAFFOLD_CRATES: &[CrateInfo] = &[
    CrateInfo {
        directory: "moonproof",
    },
    CrateInfo {
        directory: "runtime",
    },
    CrateInfo { directory: "dapp" },
    CrateInfo {
        directory: "codegen-build",
    },
    CrateInfo {
        directory: "simulator",
    },
    CrateInfo {
        directory: "harness",
    },
    // moonproof-test is added twice into the rendered `Cargo.toml`:
    // once under `[dependencies]` (bare spec — the codegen-emitted
    // `Contract` impl + `impl_calls!`-emitted methods on `Deployed`
    // need only the trait surface) and once under
    // `[dev-dependencies]` (with `features = [\"sandbox\"]` so the
    // SandboxBackend + TestContext are visible to integration tests).
    CrateInfo { directory: "test" },
];

#[derive(Debug, Clone, Copy)]
struct CrateInfo {
    directory: &'static str,
}

/// Specs the renderer substitutes into `Cargo.toml.tmpl`.
#[derive(Debug, Clone)]
pub struct ScaffoldDeps {
    pub moonproof: String,
    pub runtime: String,
    pub dapp: String,
    pub codegen_build: String,
    pub simulator: String,
    pub harness: String,
    /// `moonproof-test` for the user crate's `[dependencies]` —
    /// bare spec, no sandbox feature.
    pub test: String,
    /// `moonproof-test` for `[dev-dependencies]` with the
    /// `sandbox` feature enabled.
    pub test_sandbox: String,
}

pub fn compute(
    mode: DepMode,
    repo_url: &str,
    git_ref: &str,
    workspace_root: Option<&Path>,
    crates_io_version: Option<&str>,
) -> Result<ScaffoldDeps> {
    let render = match mode {
        DepMode::Https => DepRenderer::Git {
            url: normalize_https(repo_url)?,
            pin: ref_pin(git_ref),
        },
        DepMode::Ssh => DepRenderer::Git {
            url: https_to_ssh(repo_url)?,
            pin: ref_pin(git_ref),
        },
        DepMode::LocalPaths => {
            let root = resolve_workspace_root(workspace_root)?;
            verify_workspace_layout(&root)?;
            DepRenderer::Path { workspace: root }
        }
        DepMode::CratesIo => {
            let v = crates_io_version
                .map_or_else(|| env!("CARGO_PKG_VERSION").to_string(), str::to_string);
            if v.trim().is_empty() {
                bail!("--deps-version must not be empty when using crates-io");
            }
            DepRenderer::CratesIo { version: v }
        }
    };

    let mut emitted: Vec<String> = Vec::with_capacity(SCAFFOLD_CRATES.len());
    for c in SCAFFOLD_CRATES {
        emitted.push(render.render(c)?);
    }
    let test_sandbox = render.render_with_extras(
        &CrateInfo { directory: "test" },
        &[("features", "[\"sandbox\"]")],
    )?;
    Ok(ScaffoldDeps {
        moonproof: emitted[0].clone(),
        runtime: emitted[1].clone(),
        dapp: emitted[2].clone(),
        codegen_build: emitted[3].clone(),
        simulator: emitted[4].clone(),
        harness: emitted[5].clone(),
        test: emitted[6].clone(),
        test_sandbox,
    })
}

enum DepRenderer {
    Git { url: String, pin: Option<RefPin> },
    Path { workspace: PathBuf },
    CratesIo { version: String },
}

#[derive(Clone)]
struct RefPin {
    field: &'static str,
    value: String,
}

impl DepRenderer {
    fn render(&self, c: &CrateInfo) -> Result<String> {
        self.render_with_extras(c, &[])
    }

    /// Same as [`Self::render`] but injects extra `key = value` pairs
    /// into the inline-table form (or the verbatim version-string
    /// case, which becomes a table when extras are present). Used by
    /// the `[dev-dependencies]` `moonproof-test = { ..., features =
    /// [\"sandbox\"] }` spec.
    fn render_with_extras(&self, c: &CrateInfo, extras: &[(&str, &str)]) -> Result<String> {
        let extra_str = if extras.is_empty() {
            String::new()
        } else {
            let mut s = String::new();
            for (k, v) in extras {
                s.push_str(", ");
                s.push_str(k);
                s.push_str(" = ");
                s.push_str(v);
            }
            s
        };
        match self {
            Self::Git { url, pin } => Ok(match pin {
                Some(p) => format!(
                    "{{ git = \"{}\", {} = \"{}\"{} }}",
                    url, p.field, p.value, extra_str
                ),
                None => format!("{{ git = \"{url}\"{extra_str} }}"),
            }),
            Self::Path { workspace } => {
                let dir = workspace.join("crates").join(c.directory);
                if !dir.is_dir() {
                    bail!(
                        "--deps local-paths: expected `{}` to exist (looked under {}); pass --workspace-root pointing at a moonproof checkout",
                        c.directory,
                        workspace.display(),
                    );
                }
                Ok(format!("{{ path = \"{}\"{} }}", path_str(&dir), extra_str))
            }
            Self::CratesIo { version } => {
                if extras.is_empty() {
                    Ok(format!("\"{version}\""))
                } else {
                    Ok(format!("{{ version = \"{version}\"{extra_str} }}"))
                }
            }
        }
    }
}

/// The moonproof checkout a debug build was compiled from, when it is
/// still on disk: a development binary scaffolds against the sources
/// it was built from rather than a published commit.
#[must_use]
pub fn source_checkout() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .parent()?
        .to_path_buf();
    verify_workspace_layout(&root).ok().map(|()| root)
}

fn ref_pin(git_ref: &str) -> Option<RefPin> {
    let r = git_ref.trim();
    if r.is_empty() || r == "main" || r == "master" || r == "HEAD" {
        return None;
    }
    if r.len() == 40 && r.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(RefPin {
            field: "rev",
            value: r.to_string(),
        });
    }
    if looks_like_tag(r) {
        return Some(RefPin {
            field: "tag",
            value: r.to_string(),
        });
    }
    Some(RefPin {
        field: "branch",
        value: r.to_string(),
    })
}

fn looks_like_tag(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some('v')) && chars.next().is_some_and(|c| c.is_ascii_digit())
}

/// Strip any trailing `.git` and trailing slash so emitted URLs match
/// what cargo expects. Cargo treats `.git` and no-`.git` as the same
/// remote, but normalising avoids users seeing two cache entries.
fn normalize_https(url: &str) -> Result<String> {
    let trimmed = url.trim_end_matches('/').trim_end_matches(".git");
    if trimmed.is_empty() {
        bail!("--source URL is empty");
    }
    Ok(trimmed.to_string())
}

fn https_to_ssh(url: &str) -> Result<String> {
    let trimmed = url.trim_end_matches('/').trim_end_matches(".git");
    // Idempotent: when the URL already speaks ssh, normalize the
    // `.git` suffix and return it. Lets the default `--source`
    // (which is now ssh) survive a round-trip through this fn.
    if trimmed.starts_with("ssh://") || trimmed.starts_with("git@") {
        return Ok(format!("{trimmed}.git"));
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("git://"))
        .ok_or_else(|| anyhow!("can't convert URL to ssh form: {url}"))?;
    let (host, path) = after_scheme
        .split_once('/')
        .ok_or_else(|| anyhow!("malformed git URL: {url}"))?;
    Ok(format!("ssh://git@{host}/{path}.git"))
}

fn resolve_workspace_root(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return canonicalise(p);
    }
    if let Ok(env) = std::env::var("MOONPROOF_DEV_REPO") {
        return canonicalise(Path::new(&env));
    }
    bail!(
        "--deps local-paths needs a workspace root; pass --workspace-root <path> or set MOONPROOF_DEV_REPO"
    );
}

fn canonicalise(p: &Path) -> Result<PathBuf> {
    p.canonicalize()
        .map_err(|e| anyhow!("workspace root {} not accessible: {e}", p.display()))
}

fn verify_workspace_layout(root: &Path) -> Result<()> {
    let crates_dir = root.join("crates");
    if !crates_dir.is_dir() {
        bail!(
            "--deps local-paths: {} doesn't look like a moonproof checkout (no `crates/` dir)",
            root.display()
        );
    }
    Ok(())
}

fn path_str(p: &Path) -> String {
    // TOML strings need backslashes escaped on Windows. The display
    // form is fine for POSIX; on Windows `\` becomes `\\` so the
    // emitted toml round-trips. Use forward slashes when we can to
    // avoid the escape entirely.
    let s = p.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.replace('\\', "\\\\")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_pin_skips_default_branches() {
        assert!(ref_pin("main").is_none());
        assert!(ref_pin("master").is_none());
        assert!(ref_pin("HEAD").is_none());
        assert!(ref_pin("").is_none());
    }

    #[test]
    fn ref_pin_detects_sha_tag_branch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let p = ref_pin(sha).unwrap();
        assert_eq!(p.field, "rev");
        assert_eq!(p.value, sha);

        let tag = ref_pin("v0.1.0").unwrap();
        assert_eq!(tag.field, "tag");
        assert_eq!(tag.value, "v0.1.0");

        let branch = ref_pin("feat/foo").unwrap();
        assert_eq!(branch.field, "branch");
        assert_eq!(branch.value, "feat/foo");
    }

    #[test]
    fn https_to_ssh_round_trip_examples() {
        assert_eq!(
            https_to_ssh("https://github.com/salamaashoush/moonproof").unwrap(),
            "ssh://git@github.com/salamaashoush/moonproof.git"
        );
        assert_eq!(
            https_to_ssh("https://github.com/salamaashoush/moonproof.git").unwrap(),
            "ssh://git@github.com/salamaashoush/moonproof.git"
        );
        assert_eq!(
            https_to_ssh("https://gitlab.com/foo/bar.git/").unwrap(),
            "ssh://git@gitlab.com/foo/bar.git"
        );
    }

    #[test]
    fn https_to_ssh_is_idempotent_on_ssh_input() {
        // Default --source is now ssh because moonproof is private,
        // so feeding ssh through here is a normal-path operation —
        // not an error.
        assert_eq!(
            https_to_ssh("ssh://git@github.com/x/y.git").unwrap(),
            "ssh://git@github.com/x/y.git"
        );
        assert_eq!(
            https_to_ssh("ssh://git@github.com/x/y").unwrap(),
            "ssh://git@github.com/x/y.git"
        );
    }

    #[test]
    fn normalize_https_strips_trailing_slash_and_dotgit() {
        assert_eq!(
            normalize_https("https://github.com/x/y.git/").unwrap(),
            "https://github.com/x/y"
        );
        assert_eq!(
            normalize_https("https://github.com/x/y").unwrap(),
            "https://github.com/x/y"
        );
    }

    #[test]
    fn compute_https_emits_git_with_branch_pin() {
        let deps = compute(
            DepMode::Https,
            "https://github.com/example/repo.git",
            "feat/foo",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            deps.runtime,
            "{ git = \"https://github.com/example/repo\", branch = \"feat/foo\" }"
        );
    }

    #[test]
    fn compute_https_default_branch_emits_no_pin() {
        let deps = compute(
            DepMode::Https,
            "https://github.com/example/repo",
            "main",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            deps.runtime,
            "{ git = \"https://github.com/example/repo\" }"
        );
    }

    #[test]
    fn compute_ssh_rewrites_url() {
        let deps = compute(
            DepMode::Ssh,
            "https://github.com/example/repo",
            "v1.2.3",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            deps.harness,
            "{ git = \"ssh://git@github.com/example/repo.git\", tag = \"v1.2.3\" }"
        );
    }

    #[test]
    fn compute_local_paths_requires_workspace_root() {
        let err = compute(DepMode::LocalPaths, "x", "main", None, None).unwrap_err();
        assert!(err.to_string().contains("workspace root"), "{err}");
    }

    #[test]
    fn compute_local_paths_emits_path_specs_for_real_workspace() {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .unwrap();
        let deps = compute(DepMode::LocalPaths, "x", "main", Some(&workspace), None).unwrap();
        assert!(deps.runtime.starts_with("{ path = \""));
        let runtime_norm = deps.runtime.replace("\\\\", "/");
        let harness_norm = deps.harness.replace("\\\\", "/");
        assert!(runtime_norm.contains("crates/runtime"), "{}", deps.runtime);
        assert!(harness_norm.contains("crates/harness"), "{}", deps.harness);
    }

    #[test]
    fn compute_crates_io_emits_bare_version_string() {
        let deps = compute(DepMode::CratesIo, "x", "main", None, Some("0.2.0")).unwrap();
        assert_eq!(deps.runtime, "\"0.2.0\"");
        assert_eq!(deps.harness, "\"0.2.0\"");
    }

    #[test]
    fn compute_crates_io_defaults_to_cli_version() {
        let deps = compute(DepMode::CratesIo, "x", "main", None, None).unwrap();
        assert_eq!(deps.runtime, format!("\"{}\"", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn compute_crates_io_rejects_blank_version() {
        let err = compute(DepMode::CratesIo, "x", "main", None, Some("   ")).unwrap_err();
        assert!(err.to_string().contains("must not be empty"), "{err}");
    }
}
