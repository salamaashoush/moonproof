//! `moonproof build` — compactc + codegen + cargo build.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};

use crate::cli::BuildArgs;
use crate::config::resolver::resolve;
use crate::config::schema::ContractSection;

pub fn run(args: BuildArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));
    if cfg.merged.contracts.is_empty() {
        println!("no [contracts.*] in moonproof.toml — nothing to build");
        return Ok(());
    }

    println!("step 1/3: compactc");
    let mut compiled = 0usize;
    let mut skipped = 0usize;
    for (name, section) in &cfg.merged.contracts {
        if let Some(want) = args.contract.as_deref() {
            if want != name {
                continue;
            }
        }
        match compile_one(&project_root, name, section) {
            Ok(true) => compiled += 1,
            Ok(false) => skipped += 1,
            Err(e) => {
                bail!("compactc step failed for `{name}`: {e:#}");
            }
        }
    }
    println!("  compiled {compiled}, up-to-date {skipped}");

    if !args.no_codegen {
        println!("step 2/3: codegen");
        run_codegen(&cfg, &project_root, args.contract.as_deref())?;
    } else {
        println!("step 2/3: codegen (skipped, --no-codegen)");
    }

    if !args.no_cargo {
        println!("step 3/3: cargo build");
        run_cargo_build(&project_root)?;
    } else {
        println!("step 3/3: cargo build (skipped, --no-cargo)");
    }
    Ok(())
}

/// Compile one contract via `compactc`.  Returns `Ok(true)` if a
/// fresh compile happened, `Ok(false)` if the inputs were already
/// up-to-date.
fn compile_one(project_root: &Path, name: &str, section: &ContractSection) -> Result<bool> {
    let source_rel = section
        .source
        .clone()
        .unwrap_or_else(|| format!("contracts/{name}.compact"));
    let source = project_root.join(&source_rel);
    if !source.exists() {
        // Some contracts ship pre-compiled artifacts only; there is
        // no source.  Skip silently.
        return Ok(false);
    }
    let out_dir = section.output_dir.as_ref().map_or_else(
        || project_root.join("zk").join(name),
        |d| project_root.join(d),
    );
    if up_to_date(&source, &out_dir.join("runtime-ir.cbor"))? {
        return Ok(false);
    }
    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "compactc not on PATH and no `moonproof toolchain` version active — \
             run `moonproof toolchain install <version>` (the upstream binary does \
             not yet emit runtime-ir.cbor), then `moonproof toolchain use <version>`, \
             or set [contracts.{name}].output_dir to point at pre-compiled artifacts",
        )
    })?;
    std::fs::create_dir_all(&out_dir)?;
    let status = Command::new(&compactc)
        .arg(&source)
        .arg(&out_dir)
        .status()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    if !status.success() {
        bail!("compactc exited with status {status}");
    }
    Ok(true)
}

fn run_codegen(
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    contract_filter: Option<&str>,
) -> Result<()> {
    let out_dir = cfg
        .merged
        .codegen
        .as_ref()
        .and_then(|c| c.out_dir.clone())
        .map_or_else(
            || project_root.join("src/contracts"),
            |d| project_root.join(d),
        );
    std::fs::create_dir_all(&out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    for (name, section) in &cfg.merged.contracts {
        if let Some(want) = contract_filter {
            if want != name {
                continue;
            }
        }
        let contract_dir = section.output_dir.as_ref().map_or_else(
            || project_root.join("zk").join(name),
            |d| project_root.join(d),
        );
        if !contract_dir.exists() {
            eprintln!(
                "  {name}: skipped (no compactc output at {})",
                contract_dir.display()
            );
            continue;
        }
        let typed = moonproof_codegen_core::load_typed_contract_ir(name, &contract_dir)
            .with_context(|| format!("loading typed IR for `{name}`"))?;
        let emitted = moonproof_codegen::emit(&typed, moonproof_codegen::Lang::Rust)
            .with_context(|| format!("emitting Rust source for `{name}`"))?;
        std::fs::write(out_dir.join(&emitted.source_filename), &emitted.source)?;
        std::fs::write(
            out_dir.join(&emitted.runtime_ir_filename),
            &emitted.runtime_ir_cbor,
        )?;
        let lock = moonproof_codegen_core::lock::IrLock::from_typed(&typed);
        std::fs::write(
            out_dir.join(format!("{name}.ir.lock.json")),
            lock.to_json_string().map_err(|e| anyhow!(e))?,
        )?;
        println!(
            "  {name}: -> {}",
            out_dir.join(&emitted.source_filename).display()
        );
    }
    Ok(())
}

fn run_cargo_build(project_root: &Path) -> Result<()> {
    let cargo = which("cargo").ok_or_else(|| anyhow!("cargo not on PATH"))?;
    let status = Command::new(&cargo)
        .arg("build")
        .current_dir(project_root)
        .status()
        .with_context(|| format!("invoking {}", cargo.display()))?;
    if !status.success() {
        bail!("cargo build exited with status {status}");
    }
    Ok(())
}

fn up_to_date(source: &Path, output: &Path) -> Result<bool> {
    if !output.exists() {
        return Ok(false);
    }
    let s = std::fs::metadata(source)
        .with_context(|| format!("stat {}", source.display()))?
        .modified()?;
    let o = std::fs::metadata(output)
        .with_context(|| format!("stat {}", output.display()))?
        .modified()?;
    Ok(o >= s)
}

fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Locate the `compactc` binary.  Falls back through, in order:
/// `$PATH`, the active toolchain selected by `moonproof toolchain use`,
/// or the most recently installed toolchain version.
fn resolve_compactc() -> Option<PathBuf> {
    if let Some(p) = which("compactc") {
        return Some(p);
    }
    if let Some(p) = active_toolchain_compactc() {
        return Some(p);
    }
    latest_installed_compactc()
}

fn active_toolchain_compactc() -> Option<PathBuf> {
    let active_file = crate::toolchain::paths::active_version_file().ok()?;
    let raw = std::fs::read_to_string(&active_file).ok()?;
    let version = raw.trim();
    if version.is_empty() {
        return None;
    }
    compactc_in_version(version)
}

fn latest_installed_compactc() -> Option<PathBuf> {
    let dir = crate::toolchain::paths::versions_dir().ok()?;
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
        .into_iter()
        .rev()
        .find_map(|v| compactc_in_version(&v))
}

fn compactc_in_version(version: &str) -> Option<PathBuf> {
    let version_dir = crate::toolchain::paths::version_dir(version).ok()?;
    // The fork installs binaries under <version>/<triple>/compactc;
    // older layouts dropped them at the version root.  Try both.
    let direct = version_dir.join("compactc");
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(&version_dir).ok()? {
        let Ok(entry) = entry else { continue };
        let cand = entry.path().join("compactc");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}
