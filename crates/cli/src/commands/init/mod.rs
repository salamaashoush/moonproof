//! `moonproof init <name>` — scaffold a new project from a template.
//!
//! Templates live in this repo at `<root>/templates/<language>/<variant>/`.
//! The CLI fetches the requested template via one of three sources, in
//! priority order:
//!
//! 1. `--local-templates <path>` — read from a local directory (dev loop).
//! 2. `--offline` — extract the bundle compiled into this binary.
//! 3. Default — `git clone --depth 1` from `--source` at `--ref`,
//!    cached under the user's cache dir. Falls back to the bundled
//!    set if the network or git is unavailable.
//!
//! File handling: `*.tmpl` files are read as UTF-8 and run through
//! `{{var}}` substitution before being written without the suffix.
//! All other files copy verbatim (binary-safe).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cli::{InitArgs, Language};

mod fetch;
mod render;
mod source;

pub use source::TemplateSource;

pub fn run(args: InitArgs) -> Result<()> {
    let cwd = std::env::current_dir().context("read current dir")?;
    run_at(&cwd, args)
}

/// Like [`run`] but emits the project under `parent` instead of the
/// current working directory. Lets the test suite scaffold into a
/// sandboxed tempdir without race-prone `chdir`.
pub fn run_at(parent: &Path, args: InitArgs) -> Result<()> {
    let dir = parent.join(&args.name);
    if dir.exists() {
        anyhow::bail!(
            "{} already exists; pick a different name or remove the directory first",
            dir.display()
        );
    }

    let lang_slug = match args.language {
        Language::Rust => "rust",
        Language::Typescript => "typescript",
        other => anyhow::bail!(
            "language template `{:?}` is not yet shipping; use --language rust or \
             --language typescript today",
            other
        ),
    };

    let source = TemplateSource::resolve(&args)?;
    let templates_root = source.root()?;
    let template_dir = templates_root.join(lang_slug).join(&args.template);
    if !template_dir.is_dir() {
        anyhow::bail!(
            "template `{}/{}` not found in source `{}` (looked in {}). available variants: {}",
            lang_slug,
            args.template,
            source.describe(),
            template_dir.display(),
            list_variants(&templates_root, lang_slug).unwrap_or_else(|_| "<none>".into()),
        );
    }

    let project_name = project_name_from_dir(&dir, &args.name);
    let vars = render::Vars {
        name: project_name,
        language: lang_slug.to_string(),
        moonproof_version: env!("CARGO_PKG_VERSION").to_string(),
        moonproof_repo: source.repo_url(),
        moonproof_ref: source.git_ref(),
    };

    render::render_tree(&template_dir, &dir, &vars)
        .with_context(|| format!("render template into {}", dir.display()))?;

    println!(
        "scaffolded {} at {} (templates: {})",
        vars.name,
        dir.display(),
        source.describe(),
    );
    println!("next steps:");
    println!("  cd {}", dir.display());
    println!("  moonproof dev start");
    println!("  moonproof wallet new dev");
    Ok(())
}

fn project_name_from_dir(dir: &Path, raw_name: &str) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_owned())
        .unwrap_or_else(|| raw_name.to_owned())
}

fn list_variants(root: &Path, lang: &str) -> Result<String> {
    let dir = root.join(lang);
    if !dir.is_dir() {
        return Ok("<no templates for this language>".into());
    }
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .with_context(|| format!("read {}", dir.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(if names.is_empty() {
        "<empty>".into()
    } else {
        names.join(", ")
    })
}

/// Bundled-templates path, exposed so tests can derive expected
/// content without re-implementing the lookup logic.
pub fn bundled_root() -> Result<PathBuf> {
    source::materialize_bundled()
}
