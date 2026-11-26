//! `moonproof build` — compactc + codegen + native build.
//!
//! The codegen step honors `[project] language` from `moonproof.toml`,
//! so the same `moonproof build` command produces Rust source for a
//! Rust project and (e.g.) Python source for a Python project. The
//! trailing native build only fires for Rust today (`cargo build`);
//! other host languages handle their own build via their native tool
//! (`gradle`, `swift build`, `dotnet build`, `go build`, etc.).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_config::paths::managed_dir;

use crate::cli::BuildArgs;
use crate::commands::compactc;
use crate::config::resolver::resolve;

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

    let ir_source = compactc::resolve_ir_source(args.ir_source, cfg.merged.toolchain.as_ref())?;
    println!("step 1/3: compactc ({ir_source})");
    let (compiled, up_to_date) = compactc::ensure_outputs(
        &project_root,
        &cfg.merged.contracts,
        args.contract.as_deref(),
        ir_source,
    )?;
    println!("  compiled {compiled}, up-to-date {up_to_date}");

    if !args.no_codegen {
        let lang = project_lang(&cfg);
        println!("step 2/3: codegen ({})", lang_label(lang));
        run_codegen(&cfg, &project_root, args.contract.as_deref(), lang)?;
        if matches!(lang, moonproof_codegen::Lang::Ts) {
            write_test_types(&cfg, &project_root)?;
        }
    } else {
        println!("step 2/3: codegen (skipped, --no-codegen)");
    }

    if !args.no_cargo {
        let lang = project_lang(&cfg);
        if matches!(lang, moonproof_codegen::Lang::Rust) {
            println!("step 3/3: cargo build");
            run_cargo_build(&project_root)?;
        } else {
            println!(
                "step 3/3: native build (skipped — `[project] language = {}`; \
                 use the host build tool to compile)",
                lang_label(lang)
            );
        }
    } else {
        println!("step 3/3: native build (skipped, --no-cargo)");
    }
    Ok(())
}

fn run_codegen(
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    contract_filter: Option<&str>,
    lang: moonproof_codegen::Lang,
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
            || managed_dir(project_root, name),
            |d| project_root.join(d),
        );
        if !contract_dir.exists() {
            eprintln!(
                "  {name}: skipped (no compactc output at {})",
                contract_dir.display()
            );
            continue;
        }
        let mut typed = moonproof_codegen_core::load_typed_contract_ir(name, &contract_dir)
            .with_context(|| format!("loading typed IR for `{name}`"))?;
        typed.project_name = project_name(cfg);
        let emitted = moonproof_codegen::emit(&typed, lang)
            .with_context(|| format!("emitting source for `{name}`"))?;
        std::fs::write(out_dir.join(&emitted.source_filename), &emitted.source)?;
        if !emitted.runtime_ir_cbor.is_empty() {
            std::fs::write(
                out_dir.join(&emitted.runtime_ir_filename),
                &emitted.runtime_ir_cbor,
            )?;
        }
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

/// Declarations for scripts and tests: the `moonproof` modules of the
/// addon the project runs against, and each compiled contract's shape.
fn write_test_types(cfg: &crate::config::resolver::ResolvedConfig, project_root: &Path) -> Result<()> {
    let dir = moonproof_config::paths::types_dir(project_root);
    let module = crate::js::module().ok().and_then(|index| index.parent().map(Path::to_path_buf));
    crate::ts_types::write(project_root, &cfg.merged, &dir, module.as_deref())?;
    println!("  test types: -> {}", dir.display());
    if module.is_none() {
        println!("  (no @moonproof/node found: add it to the project to type `moonproof` and `moonproof/test`)");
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

/// Read `[project] name` from moonproof.toml. Empty when unset.
fn project_name(cfg: &crate::config::resolver::ResolvedConfig) -> String {
    cfg.merged
        .project
        .as_ref()
        .and_then(|p| p.name.clone())
        .unwrap_or_default()
}

/// Resolve the project language from `[project] language` in
/// `moonproof.toml`. Defaults to Rust when missing or unrecognized.
fn project_lang(cfg: &crate::config::resolver::ResolvedConfig) -> moonproof_codegen::Lang {
    let raw = cfg
        .merged
        .project
        .as_ref()
        .and_then(|p| p.language.as_deref())
        .unwrap_or("rust");
    match raw {
        "rust" => moonproof_codegen::Lang::Rust,
        "typescript" | "ts" | "javascript" | "js" => moonproof_codegen::Lang::Ts,
        "python" => moonproof_codegen::Lang::Python,
        "kotlin" => moonproof_codegen::Lang::Kotlin,
        "swift" => moonproof_codegen::Lang::Swift,
        "csharp" | "c#" => moonproof_codegen::Lang::Csharp,
        "go" => moonproof_codegen::Lang::Go,
        "ruby" => moonproof_codegen::Lang::Ruby,
        _ => moonproof_codegen::Lang::Rust,
    }
}

fn lang_label(lang: moonproof_codegen::Lang) -> &'static str {
    match lang {
        moonproof_codegen::Lang::Rust => "rust",
        moonproof_codegen::Lang::Ts => "typescript",
        moonproof_codegen::Lang::Python => "python",
        moonproof_codegen::Lang::Kotlin => "kotlin",
        moonproof_codegen::Lang::Swift => "swift",
        moonproof_codegen::Lang::Csharp => "csharp",
        moonproof_codegen::Lang::Go => "go",
        moonproof_codegen::Lang::Ruby => "ruby",
    }
}
