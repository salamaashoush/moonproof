//! `moonproof inspect contract <name>`: what a project contract declares
//! (`Artifact::summary`, as every binding shows it) and where it is
//! deployed.

use anyhow::{Context, Result};
use moonproof_testkit::Project;

use crate::cli::ContractInspectArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: &ContractInspectArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;
    let project = Project::new(project_root.clone(), cfg.merged.clone());
    let summary = project
        .artifact(&args.name)
        .with_context(|| format!("loading `{}`", args.name))?
        .summary();

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache = deploy::read_cache(&deploy::deployment_cache_path(&project_root, &network.name))?;
    let cached = cache.contracts.get(&args.name);

    if crate::output::is_json(false) {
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

    print_inspect_human(&summary, cached, &network.name);
    Ok(())
}

fn print_inspect_human(
    summary: &moonproof_testkit::ArtifactSummary,
    cached: Option<&moonproof_session::deployments::DeploymentEntry>,
    network_name: &str,
) {
    use crate::output::{self, style};

    output::banner(
        &summary.name,
        Some(&format!(
            "compactc {} · lang {} · runtime {} · schema v{}",
            summary.compactc_version,
            summary.language_version,
            summary.runtime_version,
            summary.schema_version
        )),
    );
    let mut meta = output::Kv::new().indent(2);
    meta.row("output", style::path(&summary.contract_dir));
    meta.row(
        "manifest",
        format!(
            "{} verifier key(s), {} prover key(s), {} zkir(s)",
            style::bold(&summary.manifest.verifier_keys.to_string()),
            style::bold(&summary.manifest.prover_keys.to_string()),
            style::bold(&summary.manifest.zkir.to_string()),
        ),
    );
    match cached {
        Some(e) => meta.row(
            "deployed",
            format!(
                "{} on {} {}",
                style::hash(&e.address),
                style::cyan(network_name),
                style::dim(&format!("(tx {})", e.tx_hash))
            ),
        ),
        None => meta.row(
            "deployed",
            style::dim(&format!("<not on `{network_name}`>")),
        ),
    }
    meta.print();

    println!();
    output::section(&format!("Circuits ({})", summary.circuits.len()));
    for c in &summary.circuits {
        println!(
            "  {} {}({}) {} {}",
            output::badge::info(),
            style::bold(&c.name),
            style::dim(&c.arguments.join(", ")),
            output::badge::arrow(),
            style::cyan(&c.result)
        );
    }
    println!();
    output::section(&format!("Ledger fields ({})", summary.ledger.len()));
    for f in &summary.ledger {
        let vis = if f.exported {
            style::green("exported")
        } else {
            style::dim("private")
        };
        println!(
            "  {} {} {}",
            output::badge::info(),
            style::bold(&f.name),
            vis
        );
    }
    println!();
    output::section(&format!("Witnesses ({})", summary.witnesses.len()));
    for w in &summary.witnesses {
        println!(
            "  {} {}({}) {} {}",
            output::badge::info(),
            style::bold(&w.name),
            style::dim(&w.arguments.join(", ")),
            output::badge::arrow(),
            style::magenta(&w.result)
        );
    }
}
