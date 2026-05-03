//! `moonproof network` subcommand handlers.

use anyhow::{Context, Result};

use crate::cli::{NetworkArgs, NetworkCommand, NetworkListArgs, NetworkUseArgs, Scope};
use crate::config::{edit as config_edit, paths as config_paths, resolver};

pub fn run(args: NetworkArgs) -> Result<()> {
    match args.command {
        NetworkCommand::List(a) => list(&a),
        NetworkCommand::Use(a) => use_network(&a),
    }
}

fn list(args: &NetworkListArgs) -> Result<()> {
    let cfg = resolver::resolve()?;
    let active = cfg
        .merged
        .dev
        .as_ref()
        .and_then(|d| d.default_network.clone());

    if args.json {
        let entries: Vec<_> = cfg
            .merged
            .networks
            .iter()
            .map(|(name, sec)| {
                serde_json::json!({
                    "name": name,
                    "active": active.as_deref() == Some(name.as_str()),
                    "node_ws": sec.node_ws,
                    "indexer_http": sec.indexer_http,
                    "proof_server_url": sec.proof_server_url,
                    "chain_kind": sec.chain_kind,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }

    if cfg.merged.networks.is_empty() {
        println!("no networks configured");
        return Ok(());
    }
    for (name, sec) in &cfg.merged.networks {
        let mark = if active.as_deref() == Some(name.as_str()) {
            "*"
        } else {
            " "
        };
        let kind = sec.chain_kind.as_deref().unwrap_or("?");
        let node = sec.node_ws.as_deref().unwrap_or("-");
        println!("{mark} {name} ({kind}) {node}");
    }
    Ok(())
}

fn use_network(args: &NetworkUseArgs) -> Result<()> {
    let cfg = resolver::resolve()?;
    if !cfg.merged.networks.contains_key(&args.name) {
        let known: Vec<&String> = cfg.merged.networks.keys().collect();
        anyhow::bail!(
            "no network named {} in [networks.*] (known: {:?}); \
             declare it under [networks.{}] in moonproof.toml first",
            args.name,
            known,
            args.name
        );
    }
    let target = match args.scope {
        Scope::User => config_paths::user_path()?,
        Scope::Project => config_paths::project_path()?.ok_or_else(|| {
            anyhow::anyhow!(
                "no project moonproof.toml found in current dir or any ancestor; \
                 run `moonproof network use --scope user {}` to set a user-scope default",
                args.name
            )
        })?,
    };
    config_edit::set(&target, "dev.default_network", &args.name)
        .with_context(|| format!("writing dev.default_network in {}", target.display()))?;
    println!(
        "set [dev] default_network = {} in {}",
        args.name,
        target.display()
    );
    Ok(())
}
