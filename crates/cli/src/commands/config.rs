//! `moonproof config` subcommand handlers.

use anyhow::{Context, Result};

use crate::cli::{
    ConfigArgs, ConfigCommand, ConfigEditArgs, ConfigFormat, ConfigGetArgs, ConfigListArgs,
    ConfigPathArgs, ConfigPathScope, ConfigSetArgs, ConfigUnsetArgs, Scope,
};
use crate::config::{edit, paths, resolver, schema, LayerSource};

pub fn run(args: ConfigArgs) -> Result<()> {
    match args.command {
        ConfigCommand::Get(a) => get(&a),
        ConfigCommand::Set(a) => set(&a),
        ConfigCommand::Unset(a) => unset(&a),
        ConfigCommand::List(a) => list(&a),
        ConfigCommand::Path(a) => path(&a),
        ConfigCommand::Edit(a) => edit_handler(&a),
    }
}

fn get(args: &ConfigGetArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    if let Some(scope) = args.scope {
        let layer = match scope {
            Scope::Project => resolved.project_layer.as_ref(),
            Scope::User => resolved.user_layer.as_ref(),
        };
        let value = layer.and_then(|c| read_via_lookup(c, &args.key));
        match value {
            Some(v) => println!("{v}"),
            None => println!("(unset in {scope:?})"),
        }
        return Ok(());
    }
    match resolved.lookup(&args.key) {
        Some((value, source)) => {
            println!("{value}\t# from {}", describe_source(&source));
        }
        None => {
            println!("(unset)");
        }
    }
    Ok(())
}

fn set(args: &ConfigSetArgs) -> Result<()> {
    let path = scope_to_path(args.scope)?;
    edit::set(&path, &args.key, &args.value)?;
    eprintln!("set {} in {}", args.key, path.display());
    Ok(())
}

fn unset(args: &ConfigUnsetArgs) -> Result<()> {
    let path = scope_to_path(args.scope)?;
    edit::unset(&path, &args.key)?;
    eprintln!("unset {} in {}", args.key, path.display());
    Ok(())
}

fn list(args: &ConfigListArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    match args.format {
        ConfigFormat::Json => {
            let value = serde_json::to_value(&resolved.merged)
                .context("serializing merged config to JSON")?;
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        ConfigFormat::Toml => {
            let raw = toml::to_string_pretty(&resolved.merged)
                .context("serializing merged config to TOML")?;
            println!("{raw}");
        }
        ConfigFormat::Table => {
            print_table(&resolved);
        }
    }
    Ok(())
}

fn path(args: &ConfigPathArgs) -> Result<()> {
    match args.scope {
        ConfigPathScope::Project => match paths::project_path()? {
            Some(p) => println!("{}", p.display()),
            None => println!("(no moonproof.toml in this directory tree)"),
        },
        ConfigPathScope::User => println!("{}", paths::user_path()?.display()),
        ConfigPathScope::Effective => {
            if let Some(p) = paths::project_path()? {
                println!("{}", p.display());
            } else {
                println!("(no project config)");
            }
            println!("{}", paths::user_path()?.display());
            println!("(built-in defaults)");
        }
    }
    Ok(())
}

fn edit_handler(args: &ConfigEditArgs) -> Result<()> {
    let path = scope_to_path(args.scope)?;
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&path, "").with_context(|| format!("creating {}", path.display()))?;
    }
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| "vi".to_owned());
    let status = std::process::Command::new(&editor)
        .arg(&path)
        .status()
        .with_context(|| format!("invoking $EDITOR ({editor})"))?;
    if !status.success() {
        anyhow::bail!("{editor} {} exited non-zero", path.display());
    }
    Ok(())
}

fn scope_to_path(scope: Scope) -> Result<std::path::PathBuf> {
    let resolved = match scope {
        Scope::Project => paths::scope_path(paths::Scope::Project)?,
        Scope::User => paths::scope_path(paths::Scope::User)?,
    };
    resolved.ok_or_else(|| {
        anyhow::anyhow!(
            "no project moonproof.toml in this directory tree; cd into a project, run \
             `moonproof init`, or pass --scope user"
        )
    })
}

fn describe_source(src: &LayerSource) -> String {
    match src {
        LayerSource::Project(p) => format!("project: {}", p.display()),
        LayerSource::User(p) => format!("user: {}", p.display()),
        LayerSource::Defaults => "defaults".to_owned(),
    }
}

fn print_table(resolved: &resolver::ResolvedConfig) {
    // Walk every leaf key in the merged config + report the source
    // layer. Hand-rolled rather than reflective to keep output stable
    // and avoid pulling in a reflection dep.
    let keys = enumerate_keys(&resolved.merged);
    let max_key_len = keys.iter().map(|k| k.len()).max().unwrap_or(0);
    for key in keys {
        match resolved.lookup(&key) {
            Some((value, source)) => {
                println!(
                    "{key:<width$}  {value}  ({})",
                    describe_source(&source),
                    width = max_key_len
                );
            }
            None => {
                println!("{key:<width$}  (unset)", width = max_key_len);
            }
        }
    }
}

fn enumerate_keys(cfg: &schema::Config) -> Vec<String> {
    let mut out = Vec::new();
    out.push("project.name".to_owned());
    out.push("project.language".to_owned());
    for net in cfg.networks.keys() {
        out.push(format!("networks.{net}.node_ws"));
        out.push(format!("networks.{net}.indexer_http"));
        out.push(format!("networks.{net}.proof_server_url"));
        out.push(format!("networks.{net}.chain_kind"));
    }
    out.push("wallet.default_keystore".to_owned());
    out.push("wallet.cache_unlock_in_keychain".to_owned());
    out.push("wallet.default_unlock_ttl".to_owned());
    out.push("dev.docker_socket".to_owned());
    out.push("dev.log_level".to_owned());
    out.push("dev.log_format".to_owned());
    out.push("dev.default_network".to_owned());
    if let Some(dev) = &cfg.dev {
        for svc in dev.harness.keys() {
            out.push(format!("dev.harness.{svc}.image"));
            out.push(format!("dev.harness.{svc}.tag"));
            out.push(format!("dev.harness.{svc}.digest"));
            out.push(format!("dev.harness.{svc}.container_name"));
        }
        for acct in dev.accounts.keys() {
            out.push(format!("dev.accounts.{acct}.mnemonic"));
            out.push(format!("dev.accounts.{acct}.mnemonic-env"));
            out.push(format!("dev.accounts.{acct}.keystore"));
        }
    }
    for name in cfg.contracts.keys() {
        out.push(format!("contracts.{name}.source"));
    }
    out
}

/// Helper for `get --scope <s>`: read a key out of one specific
/// layer without consulting any other. Mirrors the resolver's
/// `read_dotted` but operates on a borrowed Config.
fn read_via_lookup(cfg: &schema::Config, key: &str) -> Option<String> {
    // Build a one-layer ResolvedConfig and use `lookup`. This avoids
    // duplicating the dotted-key dispatch logic.
    let resolved = resolver::ResolvedConfig {
        merged: cfg.clone(),
        project_path: None,
        user_path: std::path::PathBuf::new(),
        project_layer: Some(cfg.clone()),
        user_layer: None,
    };
    resolved.lookup(key).map(|(v, _)| v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::{Config, WalletSection};

    #[test]
    fn enumerate_keys_includes_dev_harness_per_service_when_present() {
        let mut cfg = Config::default();
        let mut dev = crate::config::schema::DevSection::default();
        dev.harness.insert(
            "indexer".to_owned(),
            crate::config::schema::HarnessOverrideSection {
                tag: Some("4.3.0".to_owned()),
                ..Default::default()
            },
        );
        cfg.dev = Some(dev);
        let keys = enumerate_keys(&cfg);
        assert!(keys.iter().any(|k| k == "dev.harness.indexer.tag"));
        assert!(keys.iter().any(|k| k == "dev.harness.indexer.digest"));
    }

    #[test]
    fn read_via_lookup_returns_string_when_key_is_present() {
        let cfg = Config {
            wallet: Some(WalletSection {
                default_keystore: Some("alice".to_owned()),
                cache_unlock_in_keychain: None,
                default_unlock_ttl: None,
            }),
            ..Config::default()
        };
        assert_eq!(
            read_via_lookup(&cfg, "wallet.default_keystore"),
            Some("alice".to_owned())
        );
        assert!(read_via_lookup(&cfg, "wallet.unknown").is_none());
    }
}
