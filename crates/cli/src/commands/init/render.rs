//! Walk a template directory and emit it into a fresh project,
//! substituting `{{var}}` placeholders inside files whose name ends
//! in `.tmpl`. Non-templated files copy verbatim (binary-safe).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::deps::ScaffoldDeps;

#[derive(Debug, Clone)]
pub struct Vars {
    pub name: String,
    pub language: String,
    pub moonproof_version: String,
    /// The compactc release the project pins (`[toolchain] compactc`).
    pub compactc_version: String,
    pub deps: ScaffoldDeps,
    /// Whether to copy `.cargo/config.toml` (`net.git-fetch-with-cli = true`).
    /// Enabled only for git-based dep modes (`--deps https` / `--deps ssh`).
    pub emit_git_cargo_config: bool,
}

pub fn render_tree(src_root: &Path, dst_root: &Path, vars: &Vars) -> Result<()> {
    fs::create_dir_all(dst_root)
        .with_context(|| format!("create project dir {}", dst_root.display()))?;
    visit(src_root, src_root, dst_root, vars)
}

fn visit(root: &Path, current: &Path, dst_root: &Path, vars: &Vars) -> Result<()> {
    for entry in
        fs::read_dir(current).with_context(|| format!("read template dir {}", current.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .expect("read_dir entries are children of `root`");
        if !vars.emit_git_cargo_config && rel == Path::new(".cargo") {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let target = dst_root.join(rel);
            fs::create_dir_all(&target)
                .with_context(|| format!("create dir {}", target.display()))?;
            visit(root, &path, dst_root, vars)?;
        } else if file_type.is_file() {
            render_file(&path, rel, dst_root, vars)?;
        }
    }
    Ok(())
}

fn render_file(src: &Path, rel: &Path, dst_root: &Path, vars: &Vars) -> Result<()> {
    let target_rel = strip_tmpl_suffix(rel);
    let target = dst_root.join(&target_rel);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent dir {}", parent.display()))?;
    }
    let bytes = fs::read(src).with_context(|| format!("read template file {}", src.display()))?;
    let is_template = rel.extension().and_then(|s| s.to_str()) == Some("tmpl");
    if is_template {
        let text = std::str::from_utf8(&bytes)
            .with_context(|| format!("template {} is not valid UTF-8", src.display()))?;
        let rendered = substitute(text, vars);
        fs::write(&target, rendered).with_context(|| format!("write {}", target.display()))?;
    } else {
        fs::write(&target, &bytes).with_context(|| format!("write {}", target.display()))?;
    }
    Ok(())
}

fn strip_tmpl_suffix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    s.strip_suffix(".tmpl")
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn substitute(input: &str, vars: &Vars) -> String {
    input
        .replace("{{name}}", &vars.name)
        // `{{name_pascal}}` — PascalCase form of the project name,
        // used by templates that surface the name as a host-language
        // identifier (e.g. C# top-level namespace prefix).
        .replace("{{name_pascal}}", &pascal_case(&vars.name))
        // `{{name_snake}}` — snake_case form (kebabs -> underscores).
        // Kotlin / Go templates need this for the package prefix
        // emitters derive the same way (snake_case of project name).
        .replace("{{name_snake}}", &snake_case(&vars.name))
        .replace("{{language}}", &vars.language)
        .replace("{{moonproof_version}}", &vars.moonproof_version)
        .replace("{{compactc_version}}", &vars.compactc_version)
        .replace("{{dep_moonproof}}", &vars.deps.moonproof)
        .replace("{{dep_vm}}", &vars.deps.vm)
        .replace("{{dep_dapp}}", &vars.deps.dapp)
        .replace("{{dep_codegen_build}}", &vars.deps.codegen_build)
        .replace("{{dep_simulator}}", &vars.deps.simulator)
        .replace("{{dep_harness}}", &vars.deps.harness)
        .replace("{{dep_test}}", &vars.deps.test)
        .replace("{{dep_test_sandbox}}", &vars.deps.test_sandbox)
        .replace("{{dep_testkit}}", &vars.deps.testkit)
}

fn snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '-' || ch.is_whitespace() {
            out.push('_');
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    out
}

fn pascal_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut up = true;
    for ch in s.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            up = true;
        } else if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        Vars {
            name: "demo".into(),
            language: "rust".into(),
            moonproof_version: "0.1.0".into(),
            compactc_version: "0.37.0".into(),
            deps: ScaffoldDeps {
                moonproof: "{ git = \"https://x/y\" }".into(),
                vm: "{ git = \"https://x/y\" }".into(),
                dapp: "{ git = \"https://x/y\" }".into(),
                codegen_build: "{ git = \"https://x/y\" }".into(),
                simulator: "{ git = \"https://x/y\" }".into(),
                harness: "{ git = \"https://x/y\" }".into(),
                test: "{ git = \"https://x/y\" }".into(),
                test_sandbox: "{ git = \"https://x/y\", features = [\"sandbox\"] }".into(),
                testkit: "{ git = \"https://x/y\" }".into(),
            },
            emit_git_cargo_config: true,
        }
    }

    #[test]
    fn substitute_replaces_known_vars_only() {
        let out = substitute(
            "name={{name}} lang={{language}} ver={{moonproof_version}} unknown={{other}}",
            &vars(),
        );
        assert_eq!(out, "name=demo lang=rust ver=0.1.0 unknown={{other}}");
    }

    #[test]
    fn strip_tmpl_drops_only_the_suffix() {
        assert_eq!(
            strip_tmpl_suffix(Path::new("Cargo.toml.tmpl")),
            PathBuf::from("Cargo.toml")
        );
        assert_eq!(
            strip_tmpl_suffix(Path::new("src/main.rs")),
            PathBuf::from("src/main.rs")
        );
        assert_eq!(
            strip_tmpl_suffix(Path::new("foo.tmpl.bak")),
            PathBuf::from("foo.tmpl.bak")
        );
    }
}
