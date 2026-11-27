//! `moonproof codegen` — emit typed bindings for every contract in
//! `[contracts.*]`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, lock::IrLock, ContentAddressedManifest};
use notify::{EventKind, RecursiveMode, Watcher};

use moonproof_config::paths::{managed_contract_dir, managed_dir};

use crate::cli::{CodegenArgs, CodegenLang};
use crate::commands::compactc;
use crate::config::resolver::{resolve, ResolvedConfig};
use crate::config::schema::ContractSection;
use crate::output;

pub fn run(args: &CodegenArgs) -> Result<()> {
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
                "lang": args.lang.as_id(),
                "compiled": 0,
                "up_to_date": 0,
                "contracts": [],
            }))?;
        } else {
            output::hint("no [contracts.*] in moonproof.toml — nothing to generate");
        }
        return Ok(());
    }
    if args.watch {
        run_watch(args, &cfg, &project_root)
    } else {
        run_once(args, &cfg, &project_root)
    }
}

fn run_once(args: &CodegenArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    // Run compactc first so codegen always reads fresh artifacts —
    // mirrors `moonproof build`'s step 1. Users can call
    // `moonproof codegen --lang <lang>` directly without chaining
    // `moonproof build` for the compile step.
    let json = output::is_json(false);
    let ir_source = compactc::resolve_ir_source(None, cfg.merged.toolchain.as_ref())?;
    let (compiled, up_to_date) = compactc::ensure_outputs(
        project_root,
        &cfg.merged.contracts,
        args.contract.as_deref(),
        ir_source,
    )?;
    if compiled + up_to_date > 0 && !json {
        println!(
            "{} compactc: compiled {compiled}, up-to-date {up_to_date}",
            output::badge::ok()
        );
    }

    let mut errors: Vec<String> = Vec::new();
    let mut reports: Vec<serde_json::Value> = Vec::new();
    let contracts: Vec<(String, ContractSection)> = cfg
        .merged
        .contracts
        .iter()
        .filter(|(name, _)| match args.contract.as_deref() {
            None => true,
            Some(want) => *name == want,
        })
        .map(|(n, s)| (n.clone(), s.clone()))
        .collect();
    if contracts.is_empty() {
        bail!(
            "no contracts matched {:?} in [contracts.*]",
            args.contract.as_deref().unwrap_or("<all>")
        );
    }
    for (name, section) in &contracts {
        // Per-contract output dir (managed/<name>/contract/) unless
        // the user pinned an explicit shared dir on the CLI / in
        // [codegen]. Lets multi-contract projects coexist cleanly
        // and matches midnight's `managed/` layout.
        let out_dir = resolve_out_dir(args, cfg, project_root, name);
        std::fs::create_dir_all(&out_dir)
            .with_context(|| format!("creating {}", out_dir.display()))?;
        match emit_one(args, project_root, &out_dir, name, section, cfg) {
            Ok(report) => {
                if json {
                    reports.push(serde_json::json!({
                        "name": name,
                        "out_dir": out_dir.display().to_string(),
                        "summary": report,
                    }));
                } else {
                    println!("{} {report}", output::badge::ok());
                }
            }
            Err(e) => errors.push(format!("{name}: {e:#}")),
        }
    }
    if !errors.is_empty() {
        bail!("codegen failed:\n  {}", errors.join("\n  "));
    }
    if json {
        output::print_json(&serde_json::json!({
            "lang": args.lang.as_id(),
            "compiled": compiled,
            "up_to_date": up_to_date,
            "contracts": reports,
        }))?;
    }
    Ok(())
}

fn run_watch(args: &CodegenArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    println!("moonproof codegen --watch: initial pass");
    let _ = run_once(args, cfg, project_root);

    let (tx, rx) = channel();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(ev) => {
                let _ = tx.send(ev);
            }
            Err(e) => eprintln!("watch error: {e}"),
        })?;

    let mut watched_paths: Vec<PathBuf> = Vec::new();
    for (name, section) in &cfg.merged.contracts {
        let dir = contract_output_dir(project_root, name, section);
        if dir.exists() {
            watched_paths.push(dir);
        }
        if let Some(src) = section.source.as_ref() {
            let p = project_root.join(src);
            if p.exists() {
                watched_paths.push(p);
            }
        }
    }
    for p in &watched_paths {
        watcher
            .watch(p, RecursiveMode::Recursive)
            .with_context(|| format!("watching {}", p.display()))?;
    }
    if watched_paths.is_empty() {
        bail!("nothing to watch — no contract output dirs or .compact sources exist on disk");
    }
    println!("watching {} path(s); ctrl-c to exit", watched_paths.len());

    // Coalesce events with a short debounce window so a single
    // compactc run that touches a dozen files only triggers one
    // codegen pass.
    let debounce = Duration::from_millis(300);
    while let Ok(ev) = rx.recv() {
        if !is_relevant_event(&ev) {
            continue;
        }
        let deadline = Instant::now() + debounce;
        while let Some(extra) = wait_for_event(&rx, deadline) {
            let _ = extra; // drain
        }
        println!("change detected; re-running");
        if let Err(e) = run_once(args, cfg, project_root) {
            eprintln!("codegen error: {e:#}");
        }
    }
    Ok(())
}

fn is_relevant_event(ev: &notify::Event) -> bool {
    matches!(
        ev.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) && ev.paths.iter().any(|p| {
        let s = p.to_string_lossy();
        s.ends_with(".compact")
            || s.ends_with("runtime-ir.cbor")
            || s.ends_with("manifest.toml")
            || s.ends_with(".bzkir")
            || s.ends_with(".verifier")
            || s.ends_with(".prover")
    })
}

fn wait_for_event(
    rx: &std::sync::mpsc::Receiver<notify::Event>,
    deadline: Instant,
) -> Option<notify::Event> {
    let now = Instant::now();
    if now >= deadline {
        return None;
    }
    rx.recv_timeout(deadline - now).ok()
}

/// One contract's emit: load typed IR, build new lock, compare against
/// the committed lock (or write source).
fn emit_one(
    args: &CodegenArgs,
    project_root: &Path,
    out_dir: &Path,
    name: &str,
    section: &ContractSection,
    cfg: &ResolvedConfig,
) -> Result<String> {
    let contract_dir = contract_output_dir(project_root, name, section);
    if !contract_dir.exists() {
        return Err(anyhow!(
            "contract output dir not found at {} — run `compactc` (or `moonproof build`) first",
            contract_dir.display()
        ));
    }
    let mut typed = load_typed_contract_ir(name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))?;
    typed.project_name = cfg
        .merged
        .project
        .as_ref()
        .and_then(|p| p.name.clone())
        .unwrap_or_default();

    let new_lock = IrLock::from_typed(&typed);
    let lock_path = codegen_lock_path(project_root, args.lang.as_id(), name);
    let legacy_lock_path = out_dir.join(format!("{name}.ir.lock.json"));

    if args.check {
        let check_path = if lock_path.exists() {
            &lock_path
        } else {
            &legacy_lock_path
        };
        return run_check(name, &new_lock, check_path);
    }

    // Single dispatcher: codegen crate maps `Lang` to its in-process
    // emitter submodule (`rust/`, `ts/`, …). One process, one binary,
    // no plugin protocol — adding a language is a new submodule in
    // `crates/codegen/src/<lang>/` plus a new `Lang` variant.
    let lang = match args.lang {
        CodegenLang::Rust => moonproof_codegen::Lang::Rust,
        CodegenLang::Ts => moonproof_codegen::Lang::Ts,
        CodegenLang::Python => moonproof_codegen::Lang::Python,
        CodegenLang::Kotlin => moonproof_codegen::Lang::Kotlin,
        CodegenLang::Swift => moonproof_codegen::Lang::Swift,
        CodegenLang::Csharp => moonproof_codegen::Lang::Csharp,
        CodegenLang::Go => moonproof_codegen::Lang::Go,
        CodegenLang::Ruby => moonproof_codegen::Lang::Ruby,
        CodegenLang::Dart => moonproof_codegen::Lang::Dart,
    };
    let emitted = moonproof_codegen::emit(&typed, lang)
        .with_context(|| format!("emitting `{}` source for `{name}`", args.lang.as_id()))?;
    let target_dir = if matches!(lang, moonproof_codegen::Lang::Go)
        && out_dir.file_name().and_then(|s| s.to_str()) != Some(name)
        && out_dir.file_name().and_then(|s| s.to_str()) != Some("contract")
    {
        out_dir.join(name)
    } else {
        out_dir.to_path_buf()
    };
    let source_path = target_dir.join(&emitted.source_filename);
    let runtime_ir_path = target_dir.join(&emitted.runtime_ir_filename);

    write_if_changed_bytes(&source_path, emitted.source.as_bytes())
        .with_context(|| format!("writing {}", source_path.display()))?;
    if !emitted.runtime_ir_cbor.is_empty() {
        write_if_changed_bytes(&runtime_ir_path, &emitted.runtime_ir_cbor)
            .with_context(|| format!("writing {}", runtime_ir_path.display()))?;
    }
    let lock_json = new_lock
        .to_json_string()
        .map_err(|e| anyhow!("serializing lock: {e}"))?;
    write_if_changed(&lock_path, &lock_json)
        .with_context(|| format!("writing {}", lock_path.display()))?;

    let circuit_count = typed
        .runtime_ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
        .count();
    let manifest_summary = manifest_summary(&typed.manifest);

    Ok(format!(
        "{name}: {} circuits, {} ledger fields, {} witnesses ({manifest_summary}) -> {}",
        circuit_count,
        typed.runtime_ir.ledger.len(),
        typed.runtime_ir.witnesses.len(),
        source_path.display(),
    ))
}

fn run_check(name: &str, new_lock: &IrLock, lock_path: &Path) -> Result<String> {
    if !lock_path.exists() {
        bail!(
            "{name}: no committed lock at {} — run `moonproof codegen` to create one",
            lock_path.display()
        );
    }
    let raw = std::fs::read_to_string(lock_path)
        .with_context(|| format!("reading {}", lock_path.display()))?;
    let old: IrLock =
        IrLock::from_json_str(&raw).with_context(|| format!("parsing {}", lock_path.display()))?;
    let changes = moonproof_codegen_core::lock::diff(&old, new_lock);
    if changes.is_empty() {
        return Ok(format!("{name}: in sync"));
    }
    let mut report = format!("{name}: structural changes detected");
    for c in &changes {
        let mark = if c.is_potentially_breaking() {
            "  [breaking] "
        } else {
            "             "
        };
        report.push('\n');
        report.push_str(mark);
        report.push_str(&c.render());
    }
    Err(anyhow!(report))
}

fn manifest_summary(m: &ContentAddressedManifest) -> String {
    let v = m.verifier_keys.len();
    let p = m.prover_keys.len();
    let z = m.zkir.len();
    format!("{v} VK, {p} PK, {z} bzkir")
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn write_if_changed_bytes(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    if let Ok(existing) = std::fs::read(path) {
        if existing == content {
            return Ok(());
        }
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Resolve the per-contract output dir.
///
/// Priority:
/// 1. Explicit CLI `--out` flag (legacy: shared across all contracts)
/// 2. `[codegen] out_dir` in moonproof.toml (legacy: shared)
/// 3. `managed/<name>/contract/` (default — matches midnight's
///    `managed/` layout; one tree per contract)
fn resolve_out_dir(
    args: &CodegenArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
    name: &str,
) -> PathBuf {
    if let Some(out) = &args.out {
        if out.is_absolute() {
            return out.clone();
        }
        return project_root.join(out);
    }
    if let Some(configured) = cfg.merged.codegen.as_ref().and_then(|c| c.out_dir.clone()) {
        return project_root.join(configured);
    }
    managed_contract_dir(project_root, name)
}

pub(crate) fn codegen_lock_path(project_root: &Path, lang_id: &str, name: &str) -> PathBuf {
    project_root
        .join(".moonproof")
        .join("codegen-locks")
        .join(lang_id)
        .join(format!("{name}.ir.lock.json"))
}

fn contract_output_dir(project_root: &Path, name: &str, section: &ContractSection) -> PathBuf {
    if let Some(d) = &section.output_dir {
        return project_root.join(d);
    }
    managed_dir(project_root, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn touch_contract_dir(root: &Path, name: &str) {
        let dir = managed_dir(root, name);
        std::fs::create_dir_all(dir.join("keys")).unwrap();
        std::fs::create_dir_all(dir.join("zkir")).unwrap();
    }

    #[test]
    fn resolve_out_dir_prefers_cli_then_config_then_default() {
        let tmp = TempDir::new().unwrap();
        let cfg = ResolvedConfig {
            merged: crate::config::schema::Config {
                codegen: Some(crate::config::schema::CodegenSection {
                    commit: Some(true),
                    out_dir: Some("custom/out".to_owned()),
                }),
                ..Default::default()
            },
            project_path: None,
            user_path: PathBuf::new(),
            project_layer: None,
            user_layer: None,
        };
        let cli = CodegenArgs {
            lang: CodegenLang::Rust,
            contract: None,
            out: None,
            check: false,
            watch: false,
        };
        let resolved = resolve_out_dir(&cli, &cfg, tmp.path(), "counter");
        assert!(resolved.ends_with("custom/out"), "{}", resolved.display());

        let cli = CodegenArgs {
            lang: CodegenLang::Rust,
            contract: None,
            out: Some(PathBuf::from("explicit")),
            check: false,
            watch: false,
        };
        let resolved = resolve_out_dir(&cli, &cfg, tmp.path(), "counter");
        assert!(resolved.ends_with("explicit"));

        let cfg_no_codegen = ResolvedConfig {
            merged: crate::config::schema::Config::default(),
            project_path: None,
            user_path: PathBuf::new(),
            project_layer: None,
            user_layer: None,
        };
        let cli = CodegenArgs {
            lang: CodegenLang::Rust,
            contract: None,
            out: None,
            check: false,
            watch: false,
        };
        let resolved = resolve_out_dir(&cli, &cfg_no_codegen, tmp.path(), "counter");
        // No `[codegen]` section -> per-contract `managed/<name>/contract/`.
        assert!(
            resolved.ends_with("managed/counter/contract"),
            "{}",
            resolved.display()
        );
    }

    #[test]
    fn missing_contract_dir_surfaces_typed_error() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path();
        let args = CodegenArgs {
            lang: CodegenLang::Rust,
            contract: None,
            out: None,
            check: false,
            watch: false,
        };
        let section = ContractSection {
            output_dir: None,
            ..ContractSection::default()
        };
        let cfg_stub = ResolvedConfig {
            merged: crate::config::schema::Config::default(),
            project_path: None,
            user_path: PathBuf::new(),
            project_layer: None,
            user_layer: None,
        };
        let err = emit_one(
            &args,
            project,
            &project.join("src/contracts"),
            "nonexistent",
            &section,
            &cfg_stub,
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("contract output dir"));
    }

    #[test]
    fn write_if_changed_skips_identical_content() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("a.txt");
        write_if_changed(&p, "hello").unwrap();
        let mtime1 = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_if_changed(&p, "hello").unwrap();
        let mtime2 = std::fs::metadata(&p).unwrap().modified().unwrap();
        assert_eq!(mtime1, mtime2);
    }

    #[test]
    fn unused_helper_keeps_compiler_quiet() {
        // Anchor for warnings during refactor — referenced from the
        // test module so the helper itself can't go unused.
        let _ = touch_contract_dir;
        let _: BTreeMap<String, ContractSection> = BTreeMap::new();
    }
}
