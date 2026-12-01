//! `moonproof contract new` — scaffold a new contract.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};

use crate::cli::ContractNewArgs;
use crate::config::{edit, paths};

const COUNTER_TEMPLATE: &str = "\
// Minimal counter contract — increments a `Counter` ledger field.
//
// Compile with `compactc <src> --output zk/<name>` (or `moonproof
// build`).  The compiled artifacts are then consumed by `moonproof
// codegen` to emit typed Rust bindings.

import CompactStandardLibrary;

export ledger round: Counter;

export circuit increment(): [] {
  round.increment(1);
}
";

const EMPTY_TEMPLATE: &str = "\
pragma language_version 0.23.0;

import CompactStandardLibrary;

// Declare ledger fields here (e.g. `export ledger count: Counter;`).
// Add witnesses with `witness localFoo(): Bytes<32>;`.
// Export circuits with `export circuit doThing(): []  { … }`.
";

pub fn run(args: &ContractNewArgs) -> Result<()> {
    validate_contract_name(&args.name)?;

    let project_root = locate_project_root()?;
    let manifest = project_root.join("moonproof.toml");
    if !manifest.exists() {
        bail!(
            "no moonproof.toml at {} — run `moonproof init <project>` first",
            project_root.display()
        );
    }

    let source_rel = format!("contracts/{}.compact", args.name);
    let source_abs = project_root.join(&source_rel);
    if source_abs.exists() {
        bail!(
            "{} already exists — pick a different name or remove the file first",
            source_abs.display()
        );
    }
    if contract_already_declared(&manifest, &args.name)? {
        bail!(
            "[contracts.{}] is already declared in {} — pick a different name",
            args.name,
            manifest.display()
        );
    }

    let body = pick_template_body(&args.template).with_context(|| {
        format!(
            "resolving template `{}` for contract `{}`",
            args.template, args.name
        )
    })?;
    if let Some(parent) = source_abs.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(&source_abs, body)
        .with_context(|| format!("writing {}", source_abs.display()))?;

    edit::set(
        &manifest,
        &format!("contracts.{}.source", args.name),
        &source_rel,
    )
    .with_context(|| format!("registering [contracts.{}] in moonproof.toml", args.name))?;

    crate::output::success(&format!(
        "created {} {}",
        crate::output::style::path(&source_abs.display().to_string()),
        crate::output::style::dim(&format!("({} template)", args.template))
    ));
    crate::output::success(&format!(
        "registered {} in {}",
        crate::output::style::bold(&format!("[contracts.{}]", args.name)),
        crate::output::style::path(&manifest.display().to_string())
    ));

    if args.no_compile {
        crate::output::hint("skipping compactc + codegen + cargo check (--no-compile)");
        return Ok(());
    }

    match try_first_compile_pass(&project_root, &args.name, &source_rel) {
        Ok(report) => {
            for line in report {
                crate::output::info(&line);
            }
        }
        Err(e) => {
            crate::output::warn(&format!("first compile pass skipped: {e:#}"));
            crate::output::hint("re-run `moonproof build` once the toolchain is ready");
        }
    }
    Ok(())
}

fn pick_template_body(template: &str) -> Result<String> {
    match template {
        "counter" => Ok(COUNTER_TEMPLATE.to_owned()),
        "empty" => Ok(EMPTY_TEMPLATE.to_owned()),
        other => {
            let p = PathBuf::from(other);
            if p.exists() {
                std::fs::read_to_string(&p)
                    .with_context(|| format!("reading template file {}", p.display()))
            } else {
                Err(anyhow!(
                    "unknown template `{other}` — use `counter`, `empty`, or a local file path"
                ))
            }
        }
    }
}

fn contract_already_declared(manifest: &Path, name: &str) -> Result<bool> {
    let raw = std::fs::read_to_string(manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let doc: toml::Table =
        toml::from_str(&raw).with_context(|| format!("parsing TOML at {}", manifest.display()))?;
    Ok(doc
        .get("contracts")
        .and_then(|v| v.as_table())
        .is_some_and(|t| t.contains_key(name)))
}

fn validate_contract_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("contract name is empty");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!(
            "contract name `{name}` contains invalid characters — \
             only ASCII alphanumeric, `_`, and `-` are allowed"
        );
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        bail!("contract name `{name}` cannot start with a digit");
    }
    Ok(())
}

fn locate_project_root() -> Result<PathBuf> {
    if let Some(p) = paths::project_path()? {
        return p
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("project path {} has no parent", p.display()));
    }
    let cwd = std::env::current_dir().context("getting current directory")?;
    Ok(cwd)
}

/// First-pass compactc + codegen + cargo check.  All three are
/// best-effort: the toolchain may not be installed yet on a fresh
/// machine.  Failures surface as a non-fatal report so the user sees
/// what to install.
fn try_first_compile_pass(
    project_root: &Path,
    name: &str,
    source_rel: &str,
) -> Result<Vec<String>> {
    let mut report = Vec::new();
    let compactc = which("compactc").context(
        "compactc not on PATH — install via `moonproof toolchain install <version>` then re-run",
    )?;
    let out_dir = moonproof_config::paths::managed_dir(project_root, name);
    std::fs::create_dir_all(&out_dir)?;
    let status = Command::new(&compactc)
        .arg(project_root.join(source_rel))
        .arg(&out_dir)
        .status()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    if !status.success() {
        bail!("compactc exited with status {status}");
    }
    report.push(format!("compactc {} -> {}", source_rel, out_dir.display()));

    // Codegen — invoke the in-process emitter rather than re-spawning
    // the moonproof binary.  Reuses the same load + emit + lock
    // pipeline `moonproof codegen` uses.
    let typed = moonproof_codegen_core::load_typed_contract_ir(name, &out_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))?;
    let emitted = moonproof_codegen::emit(&typed, moonproof_codegen::Lang::Rust)
        .with_context(|| format!("emitting Rust source for `{name}`"))?;
    let dest_dir = project_root.join("src").join("contracts");
    std::fs::create_dir_all(&dest_dir)?;
    std::fs::write(dest_dir.join(&emitted.source_filename), &emitted.source)?;
    std::fs::write(
        dest_dir.join(&emitted.runtime_ir_filename),
        &emitted.runtime_ir_cbor,
    )?;
    let lock = moonproof_codegen_core::lock::IrLock::from_typed(&typed);
    std::fs::write(
        dest_dir.join(format!("{name}.ir.lock.json")),
        lock.to_json_string().map_err(|e| anyhow!(e))?,
    )?;
    report.push(format!(
        "generated src/contracts/{}.rs ({} circuit{}, {} witness{}, {} ledger field{})",
        name,
        typed.runtime_ir.circuits.len(),
        plural(typed.runtime_ir.circuits.len()),
        typed.runtime_ir.witnesses.len(),
        plural_es(typed.runtime_ir.witnesses.len()),
        typed.runtime_ir.ledger.len(),
        plural(typed.runtime_ir.ledger.len()),
    ));

    let cargo = which("cargo").ok();
    if let Some(cargo) = cargo {
        let status = Command::new(&cargo)
            .arg("check")
            .current_dir(project_root)
            .status()
            .ok();
        match status {
            Some(s) if s.success() => {
                report.push("cargo check: ok".to_owned());
            }
            Some(s) => {
                report.push(format!("cargo check: failed ({s}) — see output above"));
            }
            None => {
                report.push("cargo check: skipped (could not invoke cargo)".to_owned());
            }
        }
    } else {
        report.push("cargo check: skipped (cargo not on PATH)".to_owned());
    }
    Ok(report)
}

fn which(bin: &str) -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(anyhow!("`{bin}` not found on PATH"))
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}
fn plural_es(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "es"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_names() {
        assert!(validate_contract_name("").is_err());
        assert!(validate_contract_name("9bad").is_err());
        assert!(validate_contract_name("ok name").is_err());
        assert!(validate_contract_name("ok!").is_err());
        validate_contract_name("counter").unwrap();
        validate_contract_name("counter_v2").unwrap();
        validate_contract_name("counter-2").unwrap();
        validate_contract_name("Counter").unwrap();
    }

    #[test]
    fn pick_template_falls_through_to_local_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("custom.compact");
        std::fs::write(&p, "// custom template\n").unwrap();
        let body = pick_template_body(p.to_str().unwrap()).unwrap();
        assert!(body.contains("custom template"));
    }

    #[test]
    fn contract_already_declared_walks_toml() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("moonproof.toml");
        std::fs::write(
            &p,
            r#"
[contracts.counter]
source = "contracts/counter.compact"
"#,
        )
        .unwrap();
        assert!(contract_already_declared(&p, "counter").unwrap());
        assert!(!contract_already_declared(&p, "missing").unwrap());
    }
}
