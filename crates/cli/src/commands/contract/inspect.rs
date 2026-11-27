//! `moonproof contract inspect <name>`: what a project contract declares
//! (`Artifact::summary`, as every binding shows it) and where it is
//! deployed.

use std::path::Path;

use anyhow::{Context, Result};
use moonproof_testkit::Project;

use crate::cli::ContractInspectArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: &ContractInspectArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));
    let project = Project::new(project_root.clone(), cfg.merged.clone());
    let summary = project
        .artifact(&args.name)
        .with_context(|| format!("loading `{}`", args.name))?
        .summary();

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache = deploy::read_cache(&deploy::deployment_cache_path(&project_root, &network.name))?;
    let cached = cache.contracts.get(&args.name);

    if crate::output::is_json(args.json) {
        let mut report = serde_json::to_value(&summary)?;
        report["deployed"] = match cached {
            Some(e) => serde_json::json!({
                "network": network.name,
                "address": e.address,
                "txHash": e.tx_hash,
                "runtimeIrHash": e.runtime_ir_hash,
                "manifestHash": e.manifest_hash,
            }),
            None => serde_json::Value::Null,
        };
        crate::output::print_json(&report)?;
        return Ok(());
    }

    println!("{}", summary.name);
    println!(
        "  compactc {} (lang {}, runtime {}, schema v{})",
        summary.compactc_version,
        summary.language_version,
        summary.runtime_version,
        summary.schema_version
    );
    println!("  output: {}", summary.contract_dir);
    println!(
        "  manifest: {} verifier key(s), {} prover key(s), {} zkir(s)",
        summary.manifest.verifier_keys, summary.manifest.prover_keys, summary.manifest.zkir
    );
    println!("  circuits ({}):", summary.circuits.len());
    for c in &summary.circuits {
        println!("    {}({}) -> {}", c.name, c.arguments.join(", "), c.result);
    }
    println!("  ledger fields ({}):", summary.ledger.len());
    for f in &summary.ledger {
        println!(
            "    {} ({})",
            f.name,
            if f.exported { "exported" } else { "private" }
        );
    }
    println!("  witnesses ({}):", summary.witnesses.len());
    for w in &summary.witnesses {
        println!("    {}({}) -> {}", w.name, w.arguments.join(", "), w.result);
    }
    match cached {
        Some(e) => println!(
            "  deployed at {} on `{}` (tx {})",
            e.address, network.name, e.tx_hash
        ),
        None => println!("  deployed: <not on `{}`>", network.name),
    }
    Ok(())
}
