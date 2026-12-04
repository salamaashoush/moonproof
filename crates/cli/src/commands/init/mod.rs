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

use crate::cli::{DepMode, InitArgs, Language};
use crate::output;

mod deps;
mod fetch;
mod render;
mod source;

pub use source::TemplateSource;

pub fn run(args: &InitArgs) -> Result<()> {
    let cwd = std::env::current_dir().context("read current dir")?;
    run_at(&cwd, args)
}

/// Like [`run`] but emits the project under `parent` instead of the
/// current working directory. Lets the test suite scaffold into a
/// sandboxed tempdir without race-prone `chdir`.
pub fn run_at(parent: &Path, args: &InitArgs) -> Result<()> {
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
        Language::Python => "python",
        Language::Kotlin => "kotlin",
        Language::Swift => "swift",
        Language::Csharp => "csharp",
        Language::Go => "go",
        Language::Ruby => "ruby",
    };

    let source = TemplateSource::resolve(args)?;
    let templates_root = source.root()?;
    let template_dir = templates_root.join(lang_slug).join(&args.template);
    if !template_dir.is_dir() {
        let available =
            list_variants(&templates_root, lang_slug).unwrap_or_else(|_| "<none>".into());
        // Common confusion: user typed a language name as the
        // `--template` arg (e.g. `--template rust` when they meant
        // `--language rust --template counter`). When `args.template`
        // matches one of the known language slugs and the requested
        // dir doesn't exist, surface the hint up-front.
        let language_hint = matches!(args.template.as_str(), "rust" | "typescript")
            .then_some(format!(
                "\n  hint: `--template {}` looks like a language name; \
                 did you mean `--language {} --template counter`?",
                args.template, args.template,
            ))
            .unwrap_or_default();
        anyhow::bail!(
            "template `{}/{}` not found in source `{}` (looked in {}). \
             available variants: {}{}",
            lang_slug,
            args.template,
            source.describe(),
            template_dir.display(),
            available,
            language_hint,
        );
    }

    let project_name = project_name_from_dir(&dir, &args.name);
    // The dep ref + repo URL come from `--ref` / `--source` if the
    // user supplied them, regardless of which template source won
    // (local / bundled / github fetch). That way `--local-templates
    // <repo> --ref v0.1.0` still pins emitted deps to v0.1.0.
    let dep_ref = args.git_ref.clone().unwrap_or_else(|| source.git_ref());
    let dep_repo = args.source.clone().unwrap_or_else(|| source.repo_url());
    let (dep_mode, workspace_root) = match (args.deps, &args.workspace_root) {
        (Some(mode), root) => (mode, root.clone()),
        (None, Some(root)) => (DepMode::LocalPaths, Some(root.clone())),
        (None, None) => match deps::source_checkout() {
            Some(checkout) => (DepMode::LocalPaths, Some(checkout)),
            None => (DepMode::CratesIo, None),
        },
    };
    let scaffold_deps = deps::compute(
        dep_mode,
        &dep_repo,
        &dep_ref,
        workspace_root.as_deref(),
        args.deps_version.as_deref(),
    )
    .with_context(|| "compute scaffold dependency specs")?;

    let vars = render::Vars {
        name: project_name,
        language: lang_slug.to_string(),
        moonproof_version: env!("CARGO_PKG_VERSION").to_string(),
        deps: scaffold_deps,
        emit_git_cargo_config: matches!(dep_mode, DepMode::Https | DepMode::Ssh),
    };

    render::render_tree(&template_dir, &dir, &vars)
        .with_context(|| format!("render template into {}", dir.display()))?;

    if output::is_json(false) {
        output::print_json(&serde_json::json!({
            "name": vars.name,
            "path": dir.display().to_string(),
            "language": lang_slug,
            "template": args.template,
            "source": source.describe(),
            "deps": format!("{dep_mode:?}"),
        }))?;
        return Ok(());
    }

    output::success(&format!(
        "scaffolded {} at {} {}",
        output::style::bold(&vars.name),
        output::style::path(&dir.display().to_string()),
        output::style::dim(&format!(
            "(language: {lang_slug}, templates: {}, deps: {dep_mode:?})",
            source.describe()
        )),
    ));
    let cd_cmd = format!("cd {}", dir.display());
    output::next_steps(&[
        (&cd_cmd, "enter the project directory"),
        ("moonproof test", "build contracts and run simulator tests"),
        ("moonproof dev start", "start a local network to deploy to"),
    ]);
    Ok(())
}

fn project_name_from_dir(dir: &Path, raw_name: &str) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .map_or_else(|| raw_name.to_owned(), std::borrow::ToOwned::to_owned)
}

fn list_variants(root: &Path, lang: &str) -> Result<String> {
    let dir = root.join(lang);
    if !dir.is_dir() {
        return Ok("<no templates for this language>".into());
    }
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .with_context(|| format!("read {}", dir.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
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
