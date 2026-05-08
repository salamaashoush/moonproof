//! `moonproof warm` — prefetch the SRS files every project contract
//! needs so the first proof after a clean checkout is not paying the
//! S3 download cost mid-build.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_prover::ProverEngine;

use crate::cli::WarmArgs;
use crate::config::resolver::resolve;
use crate::config::schema::ContractSection;

pub fn run(args: WarmArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: WarmArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    if cfg.merged.contracts.is_empty() {
        bail!("no [contracts.*] in moonproof.toml");
    }

    let names: Vec<String> = if args.contracts.is_empty() {
        cfg.merged.contracts.keys().cloned().collect()
    } else {
        args.contracts.clone()
    };

    // Walk every contract's `zkir/*.zkir` and collect distinct k's.
    let mut ks: BTreeSet<u8> = BTreeSet::new();
    for name in &names {
        let section = cfg
            .merged
            .contracts
            .get(name)
            .ok_or_else(|| anyhow!("no [contracts.{name}] in moonproof.toml"))?;
        let dir = contract_output_dir(&project_root, name, section);
        let zkir_dir = dir.join("zkir");
        if !zkir_dir.is_dir() {
            bail!(
                "{}: zkir/ missing under {} — run `moonproof build` first",
                name,
                dir.display()
            );
        }
        for entry in std::fs::read_dir(&zkir_dir)
            .with_context(|| format!("reading {}", zkir_dir.display()))?
        {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some("zkir") {
                continue;
            }
            let raw = std::fs::read_to_string(entry.path())
                .with_context(|| format!("reading {}", entry.path().display()))?;
            let ir = ProverEngine::parse_zkir(&raw)
                .map_err(|e| anyhow!("parse ZKIR {}: {e}", entry.path().display()))?;
            let k = ProverEngine::circuit_k(&ir);
            if !args.json {
                println!(
                    "  {} / {}: k={k}",
                    name,
                    entry
                        .path()
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("<unknown>")
                );
            }
            ks.insert(k);
        }
    }

    if ks.is_empty() {
        bail!("found no .zkir files across {} contract(s)", names.len());
    }

    println!(
        "warming SRS for {} distinct circuit size(s): {:?}",
        ks.len(),
        ks.iter().copied().collect::<Vec<_>>()
    );

    let engine = Arc::new(
        moonproof_server::build_engine(None)
            .map_err(|e| anyhow!("build prover engine: {e}"))?,
    );

    // Parallel-fetch every k.
    let mut handles = Vec::new();
    for k in ks {
        let eng = engine.clone();
        let json = args.json;
        handles.push(tokio::spawn(async move {
            let started = std::time::Instant::now();
            let outcome = eng.fetch_srs(k).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            (k, outcome, elapsed_ms, json)
        }));
    }

    let mut any_error = false;
    for h in handles {
        let (k, outcome, elapsed_ms, json) = h.await.context("joining warm task")?;
        match outcome {
            Ok(()) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "k": k,
                            "status": "ok",
                            "elapsed_ms": elapsed_ms,
                        })
                    );
                } else {
                    println!("k={k}: ok ({}ms)", elapsed_ms);
                }
            }
            Err(e) => {
                any_error = true;
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "k": k,
                            "status": "error",
                            "elapsed_ms": elapsed_ms,
                            "error": format!("{e}"),
                        })
                    );
                } else {
                    eprintln!("k={k}: failed ({}ms): {e}", elapsed_ms);
                }
            }
        }
    }

    if any_error {
        bail!("one or more SRS fetches failed");
    }
    Ok(())
}

fn contract_output_dir(project_root: &Path, name: &str, section: &ContractSection) -> PathBuf {
    if let Some(d) = &section.output_dir {
        return project_root.join(d);
    }
    moonproof_config::paths::managed_dir(project_root, name)
}
