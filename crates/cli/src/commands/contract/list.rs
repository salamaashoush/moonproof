//! `moonproof contract list` — show every cached deployment.

use std::path::Path;

use anyhow::{Context, Result};

use crate::cli::ContractListArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: &ContractListArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().context("getting cwd").unwrap());

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
    let cache = deploy::read_cache(&cache_path)?;
    if cache.contracts.is_empty() {
        println!(
            "no deployments cached at {} — run `moonproof deploy <name>` first",
            cache_path.display()
        );
        return Ok(());
    }
    if args.json {
        let entries: Vec<_> = cache
            .contracts
            .iter()
            .map(|(name, e)| {
                serde_json::json!({
                    "name": name,
                    "address": e.address,
                    "tx_hash": e.tx_hash,
                    "runtime_ir_hash": e.runtime_ir_hash,
                    "manifest_hash": e.manifest_hash,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&entries)
                .context("serializing deployment list as JSON")?
        );
    } else {
        println!("network: {}", network.name);
        println!("cache:   {}", cache_path.display());
        for (name, e) in &cache.contracts {
            println!("  {name:20}  {}  (tx {})", e.address, e.tx_hash);
        }
    }
    Ok(())
}
