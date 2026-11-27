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
use crate::output;

pub fn run(args: &BuildArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));
    let json = output::is_json(false);
    if cfg.merged.contracts.is_empty() {
        if json {
            output::print_json(&serde_json::json!({
                "compiled": 0,
                "up_to_date": 0,
                "generated": [],
            }))?;
        } else {
            output::hint("no [contracts.*] in moonproof.toml — nothing to build");
        }
        return Ok(());
    }

    let ir_source = compactc::resolve_ir_source(args.ir_source, cfg.merged.toolchain.as_ref())?;
    output::step(1, 3, &format!("compactc ({ir_source})"));
    let (compiled, up_to_date) = compactc::ensure_outputs(
        &project_root,
        &cfg.merged.contracts,
        args.contract.as_deref(),
        ir_source,
    )?;
    if !json {
        println!(
            "  {} compiled {compiled}, up-to-date {up_to_date}",
            output::badge::ok()
        );
    }

    let lang = project_lang(&cfg);
    let (generated, types_dir_written) = if args.no_codegen {
        output::step(2, 3, "codegen (skipped, --no-codegen)");
        (Vec::new(), None)
    } else {
        run_codegen_step(&cfg, &project_root, args.contract.as_deref(), lang, json)?
    };

    let mut native_built = false;
    if args.no_cargo {
        output::step(3, 3, "native build (skipped, --no-cargo)");
    } else if matches!(lang, moonproof_codegen::Lang::Rust) {
        output::step(3, 3, "cargo build");
        run_cargo_build(&project_root)?;
        native_built = true;
    } else {
        output::step(
            3,
            3,
            &format!(
                "native build (skipped for `{}`; use the host build tool)",
                lang_label(lang)
            ),
        );
    }

    if json {
        output::print_json(&serde_json::json!({
            "compiled": compiled,
            "up_to_date": up_to_date,
            "language": lang_label(lang),
            "generated": generated,
            "types_dir": types_dir_written,
            "native_built": native_built,
        }))?;
    }
    Ok(())
}

fn run_codegen_step(
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    contract_filter: Option<&str>,
    default_lang: moonproof_codegen::Lang,
    json: bool,
) -> Result<(Vec<serde_json::Value>, Option<String>)> {
    let multi_targets = cfg
        .merged
        .codegen
        .as_ref()
        .map_or_default(|c| c.targets.clone());
    if multi_targets.is_empty() {
        output::step(2, 3, &format!("codegen ({})", lang_label(default_lang)));
        let generated = run_codegen(cfg, project_root, contract_filter, default_lang, None, json)?;
        let types_dir = if matches!(default_lang, moonproof_codegen::Lang::Ts) {
            Some(write_test_types(cfg, project_root, json)?)
        } else {
            None
        };
        return Ok((generated, types_dir));
    }

    let labels: Vec<&str> = multi_targets.iter().map(|t| t.lang.as_str()).collect();
    output::step(2, 3, &format!("codegen ({})", labels.join(", ")));
    let mut generated = Vec::new();
    let mut has_ts = false;
    for target in &multi_targets {
        let target_lang = match crate::commands::codegen::parse_codegen_lang(&target.lang)? {
            crate::cli::CodegenLang::Rust => moonproof_codegen::Lang::Rust,
            crate::cli::CodegenLang::Ts => moonproof_codegen::Lang::Ts,
            crate::cli::CodegenLang::Python => moonproof_codegen::Lang::Python,
            crate::cli::CodegenLang::Kotlin => moonproof_codegen::Lang::Kotlin,
            crate::cli::CodegenLang::Swift => moonproof_codegen::Lang::Swift,
            crate::cli::CodegenLang::Go => moonproof_codegen::Lang::Go,
            crate::cli::CodegenLang::Csharp => moonproof_codegen::Lang::Csharp,
            crate::cli::CodegenLang::Ruby => moonproof_codegen::Lang::Ruby,
            crate::cli::CodegenLang::Dart => moonproof_codegen::Lang::Dart,
        };
        if matches!(target_lang, moonproof_codegen::Lang::Ts) {
            has_ts = true;
        }
        let out_override = target.out.as_ref().map(|d| project_root.join(d));
        let mut part = run_codegen(
            cfg,
            project_root,
            contract_filter,
            target_lang,
            out_override,
            json,
        )?;
        generated.append(&mut part);
    }
    let types_dir = if has_ts {
        Some(write_test_types(cfg, project_root, json)?)
    } else {
        None
    };
    Ok((generated, types_dir))
}

fn run_codegen(
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    contract_filter: Option<&str>,
    lang: moonproof_codegen::Lang,
    out_dir_override: Option<PathBuf>,
    json: bool,
) -> Result<Vec<serde_json::Value>> {
    let explicit_out_dir = out_dir_override.or_else(|| {
        cfg.merged
            .codegen
            .as_ref()
            .and_then(|c| c.out_dir.clone())
            .map(|d| project_root.join(d))
    });
    let mut generated = Vec::new();
    for (name, section) in &cfg.merged.contracts {
        if let Some(want) = contract_filter {
            if want != name {
                continue;
            }
        }
        let out_dir = explicit_out_dir.clone().unwrap_or_else(|| match lang {
            moonproof_codegen::Lang::Rust | moonproof_codegen::Lang::Ts => {
                project_root.join("src/contracts")
            }
            _ => moonproof_config::paths::managed_contract_dir(project_root, name),
        });
        std::fs::create_dir_all(&out_dir)
            .with_context(|| format!("creating {}", out_dir.display()))?;
        let contract_dir = section
            .output_dir
            .as_ref()
            .map_or_else(|| managed_dir(project_root, name), |d| project_root.join(d));
        if !contract_dir.exists() {
            output::warn(&format!(
                "{name}: skipped (no compactc output at {})",
                contract_dir.display()
            ));
            continue;
        }
        let mut typed = moonproof_codegen_core::load_typed_contract_ir(name, &contract_dir)
            .with_context(|| format!("loading typed IR for `{name}`"))?;
        typed.project_name = project_name(cfg);
        let emitted = moonproof_codegen::emit(&typed, lang)
            .with_context(|| format!("emitting source for `{name}`"))?;
        let target_dir = if matches!(lang, moonproof_codegen::Lang::Go)
            && out_dir.file_name().and_then(|s| s.to_str()) != Some(name)
            && out_dir.file_name().and_then(|s| s.to_str()) != Some("contract")
        {
            let sub = out_dir.join(name);
            std::fs::create_dir_all(&sub).with_context(|| format!("creating {}", sub.display()))?;
            sub
        } else {
            out_dir.clone()
        };
        let dest = target_dir.join(&emitted.source_filename);
        std::fs::write(&dest, &emitted.source)?;
        if !emitted.runtime_ir_cbor.is_empty() {
            std::fs::write(
                target_dir.join(&emitted.runtime_ir_filename),
                &emitted.runtime_ir_cbor,
            )?;
        }
        let lock = moonproof_codegen_core::lock::IrLock::from_typed(&typed);
        let lock_path =
            crate::commands::codegen::codegen_lock_path(project_root, lang_label(lang), name);
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&lock_path, lock.to_json_string().map_err(|e| anyhow!(e))?)?;
        generated.push(serde_json::json!({
            "name": name,
            "path": dest.display().to_string(),
        }));
        if !json {
            println!(
                "  {} {} {}",
                output::badge::ok(),
                output::style::bold(name),
                output::style::dim(&format!("-> {}", dest.display()))
            );
        }
    }
    Ok(generated)
}

/// Declarations for scripts and tests: the `moonproof` modules of the
/// addon the project runs against, and each compiled contract's shape.
fn write_test_types(
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    json: bool,
) -> Result<String> {
    let dir = moonproof_config::paths::types_dir(project_root);
    let module = crate::js::module()
        .ok()
        .and_then(|index| index.parent().map(Path::to_path_buf));
    crate::ts_types::write(project_root, &cfg.merged, &dir, module.as_deref())?;
    if !json {
        println!(
            "  {} test types {}",
            output::badge::ok(),
            output::style::dim(&format!("-> {}", dir.display()))
        );
        if module.is_none() {
            output::hint(
                "add @moonproof/node to the project to type `moonproof` and `moonproof/test`",
            );
        }
    }
    Ok(dir.display().to_string())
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
        "typescript" | "ts" | "javascript" | "js" => moonproof_codegen::Lang::Ts,
        "python" => moonproof_codegen::Lang::Python,
        "kotlin" => moonproof_codegen::Lang::Kotlin,
        "swift" => moonproof_codegen::Lang::Swift,
        "csharp" | "c#" => moonproof_codegen::Lang::Csharp,
        "go" => moonproof_codegen::Lang::Go,
        "ruby" => moonproof_codegen::Lang::Ruby,
        "dart" | "flutter" => moonproof_codegen::Lang::Dart,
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
        moonproof_codegen::Lang::Dart => "dart",
    }
}
