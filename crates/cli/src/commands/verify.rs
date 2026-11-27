//! `moonproof verify` — reconcile deployed contracts' on-chain
//! verifier keys against the local build's `keys/<circuit>.verifier`.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_testkit::verify::{verify_deployment, Verification};
use moonproof_testkit::Project;

use crate::cli::VerifyArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::output;
use crate::wallet::chain;

pub fn run(args: VerifyArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: VerifyArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
    let cache = deploy::read_cache(&cache_path)?;

    // Pick targets: requested names → those names; empty → every
    // contract that has a cache entry. Honest about which contracts
    // we actually have an address for.
    let names: Vec<String> = if args.contracts.is_empty() {
        cache.contracts.keys().cloned().collect()
    } else {
        args.contracts.clone()
    };
    let json = output::is_json(args.json);
    if names.is_empty() {
        if json {
            output::print_json(&serde_json::json!({
                "network": network.name,
                "contracts": [],
            }))?;
        } else {
            output::hint(&format!(
                "no contracts to verify (cache empty for network `{}`)",
                network.name
            ));
        }
        return Ok(());
    }

    let project = Project::new(project_root.clone(), cfg.merged.clone());
    let mut any_mismatch = false;
    for name in &names {
        let outcome = verify_one(
            &project,
            name,
            &cache,
            args.address.as_deref(),
            &network.indexer_http,
        )
        .await;
        match outcome {
            Ok(report) => {
                if !report.ok {
                    any_mismatch = true;
                }
                emit_line(name, &report, json);
            }
            Err(e) => {
                any_mismatch = true;
                emit_error(name, &e, json);
            }
        }
    }

    if any_mismatch {
        bail!("one or more contracts failed verification");
    }
    Ok(())
}

/// `name`'s deployment (at `address_override`, else where the cache
/// records it) against the project's build.
async fn verify_one(
    project: &Project,
    name: &str,
    cache: &deploy::DeploymentCache,
    address_override: Option<&str>,
    indexer_http: &str,
) -> Result<Verification> {
    let address = match address_override {
        Some(s) => s.to_owned(),
        None => cache
            .contracts
            .get(name)
            .map(|e| e.address.clone())
            .ok_or_else(|| {
                anyhow!("no deployment cache entry for `{name}`; deploy first or pass --address")
            })?,
    };
    let address =
        moonproof_testkit::bytes32(&address).map_err(|e| anyhow!("contract address: {e}"))?;
    let artifact = project
        .artifact(name)
        .with_context(|| format!("loading `{name}`"))?;
    Ok(verify_deployment(&artifact, address, indexer_http).await?)
}

fn emit_line(name: &str, report: &Verification, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "address": report.address,
                "matched": report.matched,
                "mismatched": report.mismatched,
                "status": if report.ok { "ok" } else { "mismatch" },
            })
        );
        return;
    }
    if report.ok {
        println!(
            "{} {} {} {}",
            output::badge::ok(),
            output::style::bold(name),
            output::style::green(&format!("{} circuit(s) match", report.matched.len())),
            output::style::dim(&format!("at {}", report.address)),
        );
    } else {
        println!(
            "{} {} {} {}",
            output::badge::fail(),
            output::style::bold(name),
            output::style::red(&format!(
                "{} circuit(s) diverged: {}",
                report.mismatched.len(),
                report.mismatched.join(", ")
            )),
            output::style::dim(&format!("at {}", report.address)),
        );
    }
}

fn emit_error(name: &str, err: &anyhow::Error, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "status": "error",
                "error": format!("{err:#}"),
            })
        );
    } else {
        eprintln!("{name}: {err:#}");
    }
}
