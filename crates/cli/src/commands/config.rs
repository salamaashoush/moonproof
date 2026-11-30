//! `moonproof config` subcommand handlers.

use anyhow::{Context, Result};

use crate::cli::{
    ConfigArgs, ConfigCommand, ConfigEditArgs, ConfigFormat, ConfigGetArgs, ConfigListArgs,
    ConfigPathArgs, ConfigPathScope, ConfigSetArgs, ConfigUnsetArgs, Scope,
};
use crate::config::{edit, paths, resolver, schema, LayerSource};
use crate::output;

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
        if output::is_json(false) {
            output::print_json(&serde_json::json!({
                "key": args.key,
                "scope": format!("{scope:?}").to_lowercase(),
                "value": value,
            }))?;
        } else {
            match value {
                Some(v) => println!("{v}"),
                None => println!("{}", output::style::dim(&format!("(unset in {scope:?})"))),
            }
        }
        return Ok(());
    }
    match resolved.lookup(&args.key) {
        Some((value, source)) => {
            if output::is_json(false) {
                output::print_json(&serde_json::json!({
                    "key": args.key,
                    "value": value,
                    "source": describe_source(&source),
                }))?;
            } else {
                println!(
                    "{value}  {}",
                    output::style::dim(&format!("# from {}", describe_source(&source)))
                );
            }
        }
        None => {
            if output::is_json(false) {
                output::print_json(&serde_json::json!({
                    "key": args.key,
                    "value": serde_json::Value::Null,
                    "source": serde_json::Value::Null,
                }))?;
            } else {
                println!("{}", output::style::dim("(unset)"));
            }
        }
    }
    Ok(())
}

fn set(args: &ConfigSetArgs) -> Result<()> {
    let path = scope_to_path(args.scope)?;
    edit::set(&path, &args.key, &args.value)?;
    if output::is_json(false) {
        output::print_json(&serde_json::json!({
            "action": "set",
            "key": args.key,
            "value": args.value,
            "path": path.display().to_string(),
        }))?;
    } else {
        output::success(&format!(
            "set {} = {} {}",
            output::style::bold(&args.key),
            args.value,
            output::style::dim(&format!("({})", path.display()))
        ));
    }
    Ok(())
}

fn unset(args: &ConfigUnsetArgs) -> Result<()> {
    let path = scope_to_path(args.scope)?;
    edit::unset(&path, &args.key)?;
    if output::is_json(false) {
        output::print_json(&serde_json::json!({
            "action": "unset",
            "key": args.key,
            "path": path.display().to_string(),
        }))?;
    } else {
        output::success(&format!(
            "unset {} {}",
            output::style::bold(&args.key),
            output::style::dim(&format!("({})", path.display()))
        ));
    }
    Ok(())
}

fn list(args: &ConfigListArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    if output::is_json(matches!(args.format, ConfigFormat::Json)) {
        let value =
            serde_json::to_value(&resolved.merged).context("serializing merged config to JSON")?;
        output::print_json(&value)?;
        return Ok(());
    }
    match args.format {
        ConfigFormat::Toml => {
            let raw = toml::to_string_pretty(&resolved.merged)
                .context("serializing merged config to TOML")?;
            println!("{raw}");
        }
        ConfigFormat::Table | ConfigFormat::Json => {
            print_table(&resolved);
        }
    }
    Ok(())
}

fn path(args: &ConfigPathArgs) -> Result<()> {
    if output::is_json(false) {
        let project = paths::project_path()?.map(|p| p.display().to_string());
        let user = paths::user_path()?.display().to_string();
        output::print_json(&serde_json::json!({
            "scope": format!("{:?}", args.scope).to_lowercase(),
            "project": project,
            "user": user,
        }))?;
        return Ok(());
    }
    match args.scope {
        ConfigPathScope::Project => match paths::project_path()? {
            Some(p) => println!("{}", p.display()),
            None => println!(
                "{}",
                output::style::dim("(no moonproof.toml in this directory tree)")
            ),
        },
        ConfigPathScope::User => println!("{}", paths::user_path()?.display()),
        ConfigPathScope::Effective => {
            let mut kv = output::Kv::new();
            kv.row(
                "project",
                paths::project_path()?
                    .map_or_else(|| output::style::dim("(none)"), |p| p.display().to_string()),
            );
            kv.row("user", paths::user_path()?.display().to_string());
            kv.row("defaults", output::style::dim("(built-in)"));
            kv.print();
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
    let mut table = output::Table::new(&["key", "value", "source"]);
    for key in keys {
        match resolved.lookup(&key) {
            Some((value, source)) => {
                table.row([key, value, output::style::dim(&describe_source(&source))]);
            }
            None => {
                table.row([key, output::style::dim("(unset)"), String::new()]);
            }
        }
    }
    table.print();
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
    out.push("default_network".to_owned());
    out.push("wallet.default_wallet".to_owned());
    out.push("wallet.cache_unlock_in_keychain".to_owned());
    out.push("wallet.default_unlock_ttl".to_owned());
    out.push("dev.docker_socket".to_owned());
    out.push("dev.log_level".to_owned());
    out.push("dev.log_format".to_owned());
    if let Some(dev) = &cfg.dev {
        for svc in dev.harness.keys() {
            out.push(format!("dev.harness.{svc}.image"));
            out.push(format!("dev.harness.{svc}.tag"));
            out.push(format!("dev.harness.{svc}.digest"));
            out.push(format!("dev.harness.{svc}.container_name"));
        }
    }
    for acct in cfg.accounts.keys() {
        out.push(format!("accounts.{acct}.mnemonic"));
        out.push(format!("accounts.{acct}.mnemonic_env"));
        out.push(format!("accounts.{acct}.wallet"));
    }
    for name in cfg.contracts.keys() {
        out.push(format!("contracts.{name}.source"));
    }
    if cfg.toolchain.is_some() {
        out.push("toolchain.compactc".to_owned());
        out.push("toolchain.ir_source".to_owned());
    }
    if cfg.audit.is_some() {
        out.push("audit.fail_on".to_owned());
        out.push("audit.taint_args".to_owned());
    }
    if !cfg.test.is_empty() {
        out.push("test.dir".to_owned());
        out.push("test.output_dir".to_owned());
        out.push("test.chain".to_owned());
        out.push("test.coverage_min".to_owned());
        out.push("test.privacy_audit".to_owned());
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
                default_wallet: Some("alice".to_owned()),
                cache_unlock_in_keychain: None,
                default_unlock_ttl: None,
            }),
            ..Config::default()
        };
        assert_eq!(
            read_via_lookup(&cfg, "wallet.default_wallet"),
            Some("alice".to_owned())
        );
        assert!(read_via_lookup(&cfg, "wallet.unknown").is_none());
    }
}
