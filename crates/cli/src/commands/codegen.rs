//! `moonproof codegen` — emit typed bindings for every contract in
//! `[contracts.*]`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, lock::IrLock, ContentAddressedManifest};
use notify::{EventKind, RecursiveMode, Watcher};

use moonproof_config::paths::{contract_output_dir, managed_contract_dir};

use crate::cli::{CodegenArgs, CodegenLang};
use crate::commands::compactc;
use crate::config::resolver::{resolve, ResolvedConfig};
use crate::config::schema::ContractSection;
use crate::output;

pub fn run(args: &CodegenArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;
    let json = output::is_json(false);
    if cfg.merged.contracts.is_empty() {
        if json {
            output::print_json(&serde_json::json!({
                "lang": args.lang.map_or("auto", |l| l.as_id()),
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

    let targets = resolve_targets(args, cfg, project_root)?;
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
    for target in &targets {
        for (name, section) in &contracts {
            let out_dir = target
                .out_dir
                .clone()
                .unwrap_or_else(|| managed_contract_dir(project_root, name));
            std::fs::create_dir_all(&out_dir)
                .with_context(|| format!("creating {}", out_dir.display()))?;
            match emit_one(
                target.lang,
                args.check,
                project_root,
                &out_dir,
                name,
                section,
                cfg,
            ) {
                Ok(report) => {
                    if json {
                        reports.push(serde_json::json!({
                            "name": name,
                            "lang": target.lang.as_id(),
                            "out_dir": out_dir.display().to_string(),
                            "summary": report,
                        }));
                    } else {
                        println!(
                            "  {} {} {report}",
                            output::badge::ok(),
                            output::style::cyan(&format!("[{}]", target.lang.as_id()))
                        );
                    }
                }
                Err(e) => errors.push(format!("{name} ({}): {e:#}", target.lang.as_id())),
            }
        }
    }
    if !errors.is_empty() {
        bail!("codegen failed:\n  {}", errors.join("\n  "));
    }
    if json {
        let langs: Vec<&str> = targets.iter().map(|t| t.lang.as_id()).collect();
        output::print_json(&serde_json::json!({
            "langs": langs,
            "compiled": compiled,
            "up_to_date": up_to_date,
            "contracts": reports,
        }))?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct ResolvedTarget {
    lang: CodegenLang,
    out_dir: Option<PathBuf>,
}

pub(crate) fn parse_codegen_lang(raw: &str) -> Result<CodegenLang> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => Ok(CodegenLang::Rust),
        "typescript" | "ts" | "javascript" | "js" => Ok(CodegenLang::Ts),
        "python" | "py" => Ok(CodegenLang::Python),
        "kotlin" | "kt" => Ok(CodegenLang::Kotlin),
        "swift" => Ok(CodegenLang::Swift),
        "go" | "golang" => Ok(CodegenLang::Go),
        "csharp" | "c#" | "cs" | "dotnet" => Ok(CodegenLang::Csharp),
        "ruby" | "rb" => Ok(CodegenLang::Ruby),
        "dart" | "flutter" => Ok(CodegenLang::Dart),
        other => bail!(
            "unsupported codegen target language `{other}` \
             (expected rust, ts, python, kotlin, swift, go, csharp, ruby, or dart)"
        ),
    }
}

fn resolve_targets(
    args: &CodegenArgs,
    cfg: &ResolvedConfig,
    project_root: &Path,
) -> Result<Vec<ResolvedTarget>> {
    // Explicit CLI `--lang` or `--out` overrides `[[codegen.targets]]`.
    if args.lang.is_some() || args.out.is_some() {
        let lang = match args.lang {
            Some(l) => l,
            None => default_project_codegen_lang(cfg),
        };
        let out_dir = args
            .out
            .as_ref()
            .map(|p| {
                if p.is_absolute() {
                    p.clone()
                } else {
                    project_root.join(p)
                }
            })
            .or_else(|| {
                cfg.merged
                    .codegen
                    .as_ref()
                    .and_then(|c| c.out_dir.as_ref())
                    .map(|d| project_root.join(d))
            });
        return Ok(vec![ResolvedTarget { lang, out_dir }]);
    }

    if let Some(codegen) = cfg.merged.codegen.as_ref() {
        if !codegen.targets.is_empty() {
            let mut out = Vec::with_capacity(codegen.targets.len());
            for t in &codegen.targets {
                let lang = parse_codegen_lang(&t.lang)?;
                let out_dir = t.out.as_ref().map(|d| project_root.join(d));
                out.push(ResolvedTarget { lang, out_dir });
            }
            return Ok(out);
        }
    }

    let lang = default_project_codegen_lang(cfg);
    let out_dir = cfg
        .merged
        .codegen
        .as_ref()
        .and_then(|c| c.out_dir.as_ref())
        .map(|d| project_root.join(d));
    Ok(vec![ResolvedTarget { lang, out_dir }])
}

fn default_project_codegen_lang(cfg: &ResolvedConfig) -> CodegenLang {
    cfg.merged
        .project
        .as_ref()
        .and_then(|p| p.language.as_deref())
        .and_then(|raw| parse_codegen_lang(raw).ok())
        .unwrap_or(CodegenLang::Rust)
}

fn run_watch(args: &CodegenArgs, cfg: &ResolvedConfig, project_root: &Path) -> Result<()> {
    if !output::is_json(false) {
        output::banner("moonproof codegen --watch", Some("initial pass"));
    }
    let _ = run_once(args, cfg, project_root);

    let (tx, rx) = channel();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(ev) => {
                let _ = tx.send(ev);
            }
            Err(e) => output::fail(&format!("watch error: {e}")),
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
    if !output::is_json(false) {
        output::hint(&format!(
            "watching {} path(s) — press Ctrl-C to exit",
            watched_paths.len()
        ));
    }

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
        if !output::is_json(false) {
            println!();
            output::info("change detected — regenerating bindings");
        }
        if let Err(e) = run_once(args, cfg, project_root) {
            output::fail(&format!("codegen error: {e:#}"));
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
    target_lang: CodegenLang,
    check_only: bool,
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
    let lock_path = codegen_lock_path(project_root, target_lang.as_id(), name);
    let legacy_lock_path = out_dir.join(format!("{name}.ir.lock.json"));

    if check_only {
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
    let lang = match target_lang {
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
        .with_context(|| format!("emitting `{}` source for `{name}`", target_lang.as_id()))?;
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

pub(crate) fn codegen_lock_path(project_root: &Path, lang_id: &str, name: &str) -> PathBuf {
    project_root
        .join(".moonproof")
        .join("codegen-locks")
        .join(lang_id)
        .join(format!("{name}.ir.lock.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn touch_contract_dir(root: &Path, name: &str) {
        let dir = moonproof_config::paths::managed_dir(root, name);
        std::fs::create_dir_all(dir.join("keys")).unwrap();
        std::fs::create_dir_all(dir.join("zkir")).unwrap();
    }

    #[test]
    fn resolve_targets_supports_multi_target_and_cli_override() {
        let tmp = TempDir::new().unwrap();
        let cfg = ResolvedConfig {
            merged: crate::config::schema::Config {
                codegen: Some(crate::config::schema::CodegenSection {
                    commit: Some(true),
                    out_dir: Some("custom/out".to_owned()),
                    targets: vec![
                        crate::config::schema::CodegenTargetSection {
                            lang: "rust".to_owned(),
                            out: Some("crates/sdk/src/contracts".to_owned()),
                        },
                        crate::config::schema::CodegenTargetSection {
                            lang: "swift".to_owned(),
                            out: Some("apps/wallet/Contracts".to_owned()),
                        },
                    ],
                }),
                ..Default::default()
            },
            project_path: None,
            user_path: PathBuf::new(),
            project_layer: None,
            user_layer: None,
        };
        let cli = CodegenArgs {
            lang: None,
            contract: None,
            out: None,
            check: false,
            watch: false,
        };
        let targets = resolve_targets(&cli, &cfg, tmp.path()).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].lang, CodegenLang::Rust);
        assert!(targets[0]
            .out_dir
            .as_ref()
            .unwrap()
            .ends_with("crates/sdk/src/contracts"));
        assert_eq!(targets[1].lang, CodegenLang::Swift);
        assert!(targets[1]
            .out_dir
            .as_ref()
            .unwrap()
            .ends_with("apps/wallet/Contracts"));

        let cli_override = CodegenArgs {
            lang: Some(CodegenLang::Ts),
            contract: None,
            out: Some(PathBuf::from("explicit")),
            check: false,
            watch: false,
        };
        let single = resolve_targets(&cli_override, &cfg, tmp.path()).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].lang, CodegenLang::Ts);
        assert!(single[0].out_dir.as_ref().unwrap().ends_with("explicit"));
    }

    #[test]
    fn missing_contract_dir_surfaces_typed_error() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path();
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
            CodegenLang::Rust,
            false,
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
