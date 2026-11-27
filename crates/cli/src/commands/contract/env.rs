//! `moonproof contract env` — export deployed contract addresses from
//! `.moonproof/deployments/<network>.toml` as `.env` lines, `export` shell
//! commands, or JSON, honoring `[contracts.<name>] env_var` in `moonproof.toml`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

use crate::cli::ContractEnvArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::wallet::chain;

pub fn run(args: &ContractEnvArgs) -> Result<()> {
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

    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    for (name, deployed) in &cache.contracts {
        let env_key = cfg
            .merged
            .contracts
            .get(name)
            .and_then(|c| c.env_var.clone())
            .unwrap_or_else(|| default_env_var(name));
        entries.insert(env_key, deployed.address.clone());
    }

    if let Some(ref out_path) = args.write {
        let mut content = String::new();
        for (key, value) in &entries {
            if args.export {
                let _ = writeln!(content, "export {key}={value}");
            } else {
                let _ = writeln!(content, "{key}={value}");
            }
        }
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).with_context(|| {
                    format!("creating parent directory for {}", out_path.display())
                })?;
            }
        }
        std::fs::write(out_path, &content)
            .with_context(|| format!("writing contract env file {}", out_path.display()))?;
        if json {
            crate::output::print_json(&serde_json::json!({
                "path": out_path.display().to_string(),
                "network": network.name,
                "count": entries.len(),
                "entries": entries,
            }))?;
        } else {
            println!(
                "{} wrote {} address(es) for `{}` to {}",
                crate::output::style::green("✓"),
                entries.len(),
                network.name,
                out_path.display()
            );
        }
        return Ok(());
    }

    if json {
        crate::output::print_json(&entries)?;
        return Ok(());
    }

    if entries.is_empty() {
        crate::output::hint(&format!(
            "no deployments cached at {} — run `moonproof deploy` first",
            cache_path.display()
        ));
        return Ok(());
    }

    for (key, value) in &entries {
        if args.export {
            println!("export {key}={value}");
        } else {
            println!("{key}={value}");
        }
    }
    Ok(())
}

fn default_env_var(contract_name: &str) -> String {
    let normalized: String = contract_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("MIDNIGHT_{normalized}_ADDRESS")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_env_var_uppercases_and_normalizes() {
        assert_eq!(
            default_env_var("issuer_registry"),
            "MIDNIGHT_ISSUER_REGISTRY_ADDRESS"
        );
        assert_eq!(
            default_env_var("predicate-age"),
            "MIDNIGHT_PREDICATE_AGE_ADDRESS"
        );
    }
}
