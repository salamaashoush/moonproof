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
    let json = crate::output::is_json(args.json);
    if cache.contracts.is_empty() {
        if json {
            crate::output::print_json(&Vec::<serde_json::Value>::new())?;
        } else {
            crate::output::hint(&format!(
                "no deployments cached at {} — run `moonproof deploy <name>` first",
                cache_path.display()
            ));
        }
        return Ok(());
    }
    if json {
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
        crate::output::print_json(&entries)?;
    } else {
        let mut kv = crate::output::Kv::new();
        kv.row("network", &network.name);
        kv.row("cache", cache_path.display().to_string());
        kv.print();
        println!();
        let mut table = crate::output::Table::new(&["contract", "address", "tx hash"]);
        for (name, e) in &cache.contracts {
            table.row([
                crate::output::style::bold(name),
                e.address.clone(),
                crate::output::style::dim(&e.tx_hash),
            ]);
        }
        table.print();
    }
    Ok(())
}
