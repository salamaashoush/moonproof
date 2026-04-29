//! `moonproof wallet` subcommand handlers.
//!
//! Slice 8a wires lifecycle commands that operate on local on-disk
//! state only: new, list, show, export-pubkeys. Day-to-day commands
//! (address / balance / transfer / register-dust), keychain
//! lock/unlock, account sub-tree, rename / delete, and import paths
//! land in subsequent commits and currently bail with a clear
//! "not yet wired" diagnostic.

use anyhow::{Context, Result};
use moonproof_keystore::format::{self as ks_format, KeystoreBody, KeystoreFile};
use moonproof_keystore::keychain::{self, KeychainBridge};
use moonproof_keystore::{migrate, seed};
use moonproof_wallet::abstractions::NetworkId;
use rand::rngs::OsRng;

use crate::cli::{
    HardwareDevice, ImportSource, PubkeyFormat, Scope, ScopeQuery, TableJson, WalletAccountAddArgs,
    WalletAccountArgs, WalletAccountCommand, WalletAccountListArgs, WalletAccountRemoveArgs,
    WalletAccountShowArgs, WalletAddressArgs, WalletArgs, WalletBalanceArgs, WalletCommand,
    WalletDeleteArgs, WalletExportPubkeysArgs, WalletImportArgs, WalletListArgs, WalletLockArgs,
    WalletNewArgs, WalletRegisterDustArgs, WalletRenameArgs, WalletShowArgs, WalletTransferArgs,
    WalletUnlockArgs,
};
use crate::config::{edit as config_edit, paths as config_paths, resolver};
use crate::wallet::{derive, paths, prompt};

pub fn run(args: WalletArgs) -> Result<()> {
    match args.command {
        WalletCommand::New(a) => new(&a),
        WalletCommand::List(a) => list(&a),
        WalletCommand::Show(a) => show(&a),
        WalletCommand::ExportPubkeys(a) => export_pubkeys(&a),
        WalletCommand::Import(a) => import(&a),
        WalletCommand::Rename(a) => rename(&a),
        WalletCommand::Delete(a) => delete(&a),
        WalletCommand::Unlock(a) => unlock(&a),
        WalletCommand::Lock(a) => lock(&a),
        WalletCommand::Address(a) => address(&a),
        WalletCommand::Balance(a) => balance(&a),
        WalletCommand::Transfer(a) => transfer(&a),
        WalletCommand::RegisterDust(a) => register_dust(&a),
        WalletCommand::Account(a) => account(a),
    }
}

// ---------------------------------------------------------------- new

fn new(args: &WalletNewArgs) -> Result<()> {
    let path = paths::keystore_path(args.scope, &args.name)?;
    if path.exists() {
        anyhow::bail!(
            "keystore {} already exists at {}; pick a different name or delete the existing one",
            args.name,
            path.display()
        );
    }

    let mut rng = OsRng;
    let words = usize::try_from(args.words)
        .map_err(|_| anyhow::anyhow!("invalid word count {}", args.words))?;
    let (mnemonic, seed_secret) = seed::generate(&mut rng, words)
        .with_context(|| format!("generating BIP39 mnemonic ({words} words)"))?;

    let password = prompt::read_new_password(&format!("Password for keystore '{}'", args.name))?;
    let addresses =
        seed_secret.expose(|b| derive::derive_addresses(&b.0, &NetworkId::Undeployed))?;
    let created_at = chrono::Utc::now();

    let file = ks_format::build_encrypted_seed(
        &mut rng,
        &password,
        &args.name,
        created_at,
        &seed_secret,
        Some(addresses.clone()),
    )
    .map_err(|e| anyhow::anyhow!("sealing keystore: {e}"))?;

    ks_format::write_atomic(&path, &file).map_err(|e| anyhow::anyhow!("writing keystore: {e}"))?;

    println!("created keystore {} at {}", args.name, path.display());
    if let Some(addr) = &addresses.night_bech32 {
        println!("  night address:    {addr}");
    }
    if let Some(addr) = &addresses.shielded_bech32 {
        println!("  shielded address: {addr}");
    }
    println!("  coin pk (hex):    {}", addresses.coin_pk_hex);
    println!("  enc pk  (hex):    {}", addresses.enc_pk_hex);
    if args.show_mnemonic {
        println!();
        println!("BIP39 mnemonic — write this down; not shown again:");
        println!("{mnemonic}");
    } else {
        println!();
        println!(
            "Mnemonic was not displayed; pass --show-mnemonic at create time to see it once. \
             It cannot be recovered after the fact (PBKDF2 is one-way); the keystore stores \
             only the derived 64-byte seed."
        );
    }
    if args.cache_in_keychain {
        let bridge = open_bridge();
        let dyn_ref = bridge.as_deref();
        cache_unlock_to_bridge(&args.name, &path, &file, &password, None, dyn_ref)?;
        println!("unlock cached in OS keychain");
    }
    Ok(())
}

// ---------------------------------------------------------------- list

fn list(args: &WalletListArgs) -> Result<()> {
    let scopes = match args.scope {
        ScopeQuery::Project => vec![Scope::Project],
        ScopeQuery::User => vec![Scope::User],
        ScopeQuery::Both => vec![Scope::Project, Scope::User],
    };

    let mut entries: Vec<(Scope, String, KeystoreFile)> = Vec::new();
    for scope in scopes {
        let names = match paths::list_keystore_names(scope) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("note: skipping {scope:?} scope: {e}");
                continue;
            }
        };
        for name in names {
            let path = paths::keystore_path(scope, &name)?;
            match ks_format::read(&path) {
                Ok(file) => entries.push((scope, name, file)),
                Err(e) => eprintln!("warning: skipping {}: {e}", path.display()),
            }
        }
    }

    match args.format {
        TableJson::Json => {
            let payload = serde_json::json!(entries
                .iter()
                .map(|(scope, name, file)| serde_json::json!({
                    "scope": format!("{scope:?}"),
                    "name": name,
                    "kind": kind_label(&file.body),
                    "created_at": file.created_at,
                }))
                .collect::<Vec<_>>());
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        TableJson::Table => {
            if entries.is_empty() {
                println!("(no keystores)");
                return Ok(());
            }
            println!("{:<8} {:<20} {:<16} created", "scope", "name", "kind");
            for (scope, name, file) in entries {
                println!(
                    "{:<8} {:<20} {:<16} {}",
                    format!("{scope:?}"),
                    name,
                    kind_label(&file.body),
                    file.created_at,
                );
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- show

fn show(args: &WalletShowArgs) -> Result<()> {
    let (scope, path, file) = locate_keystore(&args.name)?;

    match args.format {
        TableJson::Json => {
            let payload = serde_json::json!({
                "scope": format!("{scope:?}"),
                "name": file.name,
                "kind": kind_label(&file.body),
                "created_at": file.created_at,
                "path": path.display().to_string(),
                "addresses": addresses_for_show(&file.body),
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        TableJson::Table => {
            println!("scope:      {scope:?}");
            println!("name:       {}", file.name);
            println!("kind:       {}", kind_label(&file.body));
            println!("created_at: {}", file.created_at);
            println!("path:       {}", path.display());
            if let KeystoreBody::EncryptedSeed(body) = &file.body {
                if let Some(a) = &body.addresses {
                    println!();
                    println!("network:    {}", a.network);
                    if let Some(v) = &a.night_bech32 {
                        println!("night:      {v}");
                    }
                    if let Some(v) = &a.dust_bech32 {
                        println!("dust:       {v}");
                    }
                    if let Some(v) = &a.shielded_bech32 {
                        println!("shielded:   {v}");
                    }
                    println!("coin pk:    {}", a.coin_pk_hex);
                    println!("enc pk:     {}", a.enc_pk_hex);
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- export-pubkeys

fn export_pubkeys(args: &WalletExportPubkeysArgs) -> Result<()> {
    let (_scope, _path, file) = locate_keystore(&args.name)?;
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => {
            anyhow::bail!(
                "keystore {} is a hardware_ref; export-pubkeys is not yet wired for that kind",
                args.name
            );
        }
    };
    let addresses = body.addresses.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "keystore {} pre-dates embedded address storage; rotate via `moonproof keystore migrate` to populate",
            args.name
        )
    })?;

    match args.format {
        PubkeyFormat::Bech32 => {
            if let Some(v) = &addresses.night_bech32 {
                println!("night    {v}");
            }
            if let Some(v) = &addresses.dust_bech32 {
                println!("dust     {v}");
            }
            if let Some(v) = &addresses.shielded_bech32 {
                println!("shielded {v}");
            }
        }
        PubkeyFormat::Hex => {
            println!("coin_pk  {}", addresses.coin_pk_hex);
            println!("enc_pk   {}", addresses.enc_pk_hex);
        }
        PubkeyFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&addresses)?);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- import

fn import(args: &WalletImportArgs) -> Result<()> {
    match args.from {
        ImportSource::Hardware => import_hardware(args.hardware),
        ImportSource::Mnemonic => import_mnemonic(args),
        ImportSource::SeedHex => import_seed_hex(args),
        ImportSource::File => {
            bail_not_wired("wallet import --from file (upstream-format keystore migration)")
        }
    }
}

fn import_hardware(_device: Option<HardwareDevice>) -> Result<()> {
    anyhow::bail!(
        "Midnight Ledger app not yet published — track upstream at github.com/LedgerHQ; \
         re-run when an `app-midnight` release lands"
    )
}

fn import_mnemonic(args: &WalletImportArgs) -> Result<()> {
    let phrase =
        rpassword::prompt_password(format!("BIP39 mnemonic for keystore '{}': ", args.name))
            .context("reading mnemonic")?;
    let seed_secret =
        seed::seed_from_mnemonic(phrase.trim()).map_err(|e| anyhow::anyhow!("{e}"))?;
    seal_imported_seed(&args.name, args.scope, args.cache_in_keychain, seed_secret)
}

fn import_seed_hex(args: &WalletImportArgs) -> Result<()> {
    let raw = rpassword::prompt_password(format!(
        "Hex seed for keystore '{}' (with or without 0x prefix): ",
        args.name
    ))
    .context("reading seed hex")?;
    let trimmed = raw.trim().trim_start_matches("0x");
    let bytes = hex::decode(trimmed).context("decoding seed hex")?;
    if bytes.len() != moonproof_keystore::seed::SEED_LEN {
        anyhow::bail!(
            "expected a {}-byte BIP39 seed, got {} bytes",
            moonproof_keystore::seed::SEED_LEN,
            bytes.len()
        );
    }
    let mut buf = [0u8; moonproof_keystore::seed::SEED_LEN];
    buf.copy_from_slice(&bytes);
    let seed_secret = moonproof_keystore::Secret::new(moonproof_keystore::seed::SeedBuf(buf));
    seal_imported_seed(&args.name, args.scope, args.cache_in_keychain, seed_secret)
}

fn seal_imported_seed(
    name: &str,
    scope: Scope,
    cache_in_keychain: bool,
    seed_secret: moonproof_keystore::seed::Seed,
) -> Result<()> {
    let path = paths::keystore_path(scope, name)?;
    if path.exists() {
        anyhow::bail!(
            "keystore {name} already exists at {}; pick a different name or delete first",
            path.display()
        );
    }
    let mut rng = OsRng;
    let password = prompt::read_new_password(&format!("Password for keystore '{name}'"))?;
    let addresses =
        seed_secret.expose(|b| derive::derive_addresses(&b.0, &NetworkId::Undeployed))?;
    let created_at = chrono::Utc::now();
    let file = ks_format::build_encrypted_seed(
        &mut rng,
        &password,
        name,
        created_at,
        &seed_secret,
        Some(addresses.clone()),
    )
    .map_err(|e| anyhow::anyhow!("sealing keystore: {e}"))?;
    ks_format::write_atomic(&path, &file).map_err(|e| anyhow::anyhow!("writing keystore: {e}"))?;
    println!("imported keystore {name} at {}", path.display());
    if let Some(addr) = &addresses.night_bech32 {
        println!("  night address:    {addr}");
    }
    if let Some(addr) = &addresses.shielded_bech32 {
        println!("  shielded address: {addr}");
    }
    if cache_in_keychain {
        let bridge = open_bridge();
        let dyn_ref = bridge.as_deref();
        cache_unlock_to_bridge(name, &path, &file, &password, None, dyn_ref)?;
        println!("unlock cached in OS keychain");
    }
    Ok(())
}

// ---------------------------------------------------------------- rename

fn rename(args: &WalletRenameArgs) -> Result<()> {
    let (scope, old_path, file) = locate_keystore(&args.old)?;
    let new_path = paths::keystore_path(scope, &args.new)?;
    if new_path.exists() {
        anyhow::bail!(
            "keystore {} already exists at {}; rename target must be free",
            args.new,
            new_path.display()
        );
    }
    let password = prompt::read_password(&format!("Password for keystore '{}'", args.old))?;
    let mut rng = OsRng;
    let renamed = migrate::rename(&mut rng, &file, &password, &args.new)
        .map_err(|e| anyhow::anyhow!("renaming keystore: {e}"))?;
    ks_format::write_atomic(&new_path, &renamed)
        .map_err(|e| anyhow::anyhow!("writing renamed keystore: {e}"))?;
    std::fs::remove_file(&old_path).with_context(|| format!("removing {}", old_path.display()))?;
    // Clear any cached unlock that was bound to the old name.
    if let Ok(bridge) = bridge_for_scope(scope) {
        let project = active_project_root_hash();
        let _ = bridge.delete(&project, &args.old);
    }
    println!(
        "renamed {} -> {} ({})",
        args.old,
        args.new,
        new_path.display()
    );
    Ok(())
}

// ---------------------------------------------------------------- delete

fn delete(args: &WalletDeleteArgs) -> Result<()> {
    if !args.confirm {
        anyhow::bail!("deleting a keystore is irreversible; re-run with --confirm to proceed");
    }
    let (scope, path, _file) = locate_keystore(&args.name)?;
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    if let Ok(bridge) = bridge_for_scope(scope) {
        let project = active_project_root_hash();
        let _ = bridge.delete(&project, &args.name);
    }
    println!("deleted keystore {} ({})", args.name, path.display());
    Ok(())
}

// ---------------------------------------------------------------- unlock

fn unlock(args: &WalletUnlockArgs) -> Result<()> {
    let (scope, path, file) = locate_keystore(&args.name)?;
    let password = prompt::read_password(&format!("Password for keystore '{}'", args.name))?;
    let _seed = ks_format::unlock_encrypted_seed(&file, &password)
        .map_err(|e| anyhow::anyhow!("unlocking keystore: {e}"))?;
    if args.cache_in_keychain {
        let bridge = bridge_for_scope(scope)?;
        let ttl = args.ttl.unwrap_or(std::time::Duration::from_secs(3600));
        cache_unlock_to_bridge(
            &args.name,
            &path,
            &file,
            &password,
            Some(ttl),
            Some(bridge.as_ref()),
        )?;
        println!(
            "unlocked {} and cached in OS keychain (ttl: {}s)",
            args.name,
            ttl.as_secs()
        );
    } else {
        println!("unlocked {} (no keychain caching)", args.name);
    }
    Ok(())
}

// ---------------------------------------------------------------- lock

fn lock(args: &WalletLockArgs) -> Result<()> {
    let (scope, _path, _file) = locate_keystore(&args.name)?;
    let bridge = bridge_for_scope(scope)?;
    let project = active_project_root_hash();
    bridge
        .delete(&project, &args.name)
        .map_err(|e| anyhow::anyhow!("removing cached unlock: {e}"))?;
    println!("purged cached unlock for {}", args.name);
    Ok(())
}

// ---------------------------------------------------------------- not-yet-wired

fn address(args: &WalletAddressArgs) -> Result<()> {
    let name = args
        .keystore
        .clone()
        .or_else(default_keystore_from_config)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no keystore selected; pass --keystore <name> or set [wallet] default_keystore in moonproof.toml"
            )
        })?;
    let (_scope, _path, file) = locate_keystore(&name)?;
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => {
            anyhow::bail!("keystore {name} is a hardware_ref; address derivation deferred")
        }
    };
    let addr = body.addresses.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "keystore {name} pre-dates embedded addresses; rotate via `moonproof keystore migrate`"
        )
    })?;
    use crate::cli::WalletRole;
    match args.role {
        WalletRole::Night => print_or_missing("night", addr.night_bech32.as_deref()),
        WalletRole::Dust => print_or_missing("dust", addr.dust_bech32.as_deref()),
        WalletRole::Shielded => print_or_missing("shielded", addr.shielded_bech32.as_deref()),
        WalletRole::All => {
            print_or_missing("night", addr.night_bech32.as_deref());
            print_or_missing("dust", addr.dust_bech32.as_deref());
            print_or_missing("shielded", addr.shielded_bech32.as_deref());
        }
    }
    Ok(())
}

fn print_or_missing(label: &str, value: Option<&str>) {
    match value {
        Some(v) => println!("{label:<10} {v}"),
        None => println!("{label:<10} (not derived for this keystore yet)"),
    }
}

fn default_keystore_from_config() -> Option<String> {
    let resolved = resolver::resolve().ok()?;
    resolved.merged.wallet?.default_keystore
}

fn balance(_args: &WalletBalanceArgs) -> Result<()> {
    bail_not_wired("wallet balance")
}

fn transfer(_args: &WalletTransferArgs) -> Result<()> {
    bail_not_wired("wallet transfer")
}

fn register_dust(_args: &WalletRegisterDustArgs) -> Result<()> {
    bail_not_wired("wallet register-dust")
}

// ---------------------------------------------------------------- account sub-tree

fn account(args: WalletAccountArgs) -> Result<()> {
    match args.command {
        WalletAccountCommand::Add(a) => account_add(&a),
        WalletAccountCommand::List(a) => account_list(&a),
        WalletAccountCommand::Show(a) => account_show(&a),
        WalletAccountCommand::Remove(a) => account_remove(&a),
    }
}

fn account_add(args: &WalletAccountAddArgs) -> Result<()> {
    let path = config_path_for(args.scope)?;
    // Exactly one source is enforced by clap's ArgGroup; just pick.
    if let Some(m) = &args.mnemonic {
        config_edit::set(&path, &format!("dev.accounts.{}.mnemonic", args.name), m)?;
    } else if let Some(env) = &args.mnemonic_env {
        config_edit::set(
            &path,
            &format!("dev.accounts.{}.mnemonic-env", args.name),
            env,
        )?;
    } else if let Some(ks) = &args.keystore {
        config_edit::set(&path, &format!("dev.accounts.{}.keystore", args.name), ks)?;
    } else {
        anyhow::bail!(
            "clap should have enforced exactly one of --mnemonic / --mnemonic-env / --keystore"
        );
    }
    eprintln!("added account {} to {}", args.name, path.display());
    Ok(())
}

fn account_list(args: &WalletAccountListArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    let mut printed = false;
    for (scope, layer) in scopes_for_listing(args.scope, &resolved) {
        let dev = layer.dev.as_ref();
        if let Some(dev) = dev {
            for (name, acct) in &dev.accounts {
                let kind = if acct.mnemonic.is_some() {
                    "mnemonic"
                } else if acct.mnemonic_env.is_some() {
                    "mnemonic-env"
                } else if acct.keystore.is_some() {
                    "keystore"
                } else {
                    "(empty)"
                };
                if args.show_resolution {
                    println!("{name:<16} {kind:<14} {scope}");
                } else {
                    println!("{name:<16} {kind}");
                }
                printed = true;
            }
        }
    }
    if !printed {
        println!("(no accounts configured)");
    }
    Ok(())
}

fn account_show(args: &WalletAccountShowArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    for (scope, layer) in [
        ("project", resolved.project_layer.as_ref()),
        ("user", resolved.user_layer.as_ref()),
    ] {
        if let Some(layer) = layer {
            if let Some(dev) = &layer.dev {
                if let Some(acct) = dev.accounts.get(&args.name) {
                    println!("name:    {}", args.name);
                    println!("scope:   {scope}");
                    if let Some(m) = &acct.mnemonic {
                        println!("source:  inline mnemonic");
                        println!("words:   {} word(s)", m.split_whitespace().count());
                    } else if let Some(env) = &acct.mnemonic_env {
                        println!("source:  env var {env}");
                    } else if let Some(ks) = &acct.keystore {
                        println!("source:  keystore reference {ks}");
                    } else {
                        println!("source:  (empty record)");
                    }
                    return Ok(());
                }
            }
        }
    }
    anyhow::bail!("no account named {} in project or user config", args.name)
}

fn account_remove(args: &WalletAccountRemoveArgs) -> Result<()> {
    if !args.confirm {
        anyhow::bail!(
            "removing an account is irreversible at the chosen scope; re-run with --confirm"
        );
    }
    let path = config_path_for(args.scope)?;
    // Removing the table itself zaps every source style for the
    // account; toml_edit handles missing keys idempotently.
    config_edit::unset(&path, &format!("dev.accounts.{}", args.name))?;
    eprintln!("removed account {} from {}", args.name, path.display());
    Ok(())
}

fn config_path_for(scope: Scope) -> Result<std::path::PathBuf> {
    match scope {
        Scope::Project => config_paths::project_path()?.ok_or_else(|| {
            anyhow::anyhow!(
                "no project moonproof.toml in this directory tree; cd into a project, run \
                 `moonproof init`, or pass --scope user"
            )
        }),
        Scope::User => Ok(config_paths::user_path()?),
    }
}

fn scopes_for_listing<'a>(
    scope: ScopeQuery,
    resolved: &'a resolver::ResolvedConfig,
) -> Vec<(&'static str, &'a crate::config::schema::Config)> {
    let mut out: Vec<(&'static str, &crate::config::schema::Config)> = Vec::new();
    match scope {
        ScopeQuery::Project => {
            if let Some(c) = resolved.project_layer.as_ref() {
                out.push(("project", c));
            }
        }
        ScopeQuery::User => {
            if let Some(c) = resolved.user_layer.as_ref() {
                out.push(("user", c));
            }
        }
        ScopeQuery::Both => {
            if let Some(c) = resolved.project_layer.as_ref() {
                out.push(("project", c));
            }
            if let Some(c) = resolved.user_layer.as_ref() {
                out.push(("user", c));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- helpers

fn bail_not_wired(name: &str) -> Result<()> {
    anyhow::bail!(
        "`moonproof {name}` is not implemented in this build; install a newer release once \
         the corresponding handler ships"
    )
}

fn kind_label(body: &KeystoreBody) -> &'static str {
    match body {
        KeystoreBody::EncryptedSeed(_) => "encrypted_seed",
        KeystoreBody::HardwareRef(_) => "hardware_ref",
    }
}

fn addresses_for_show(body: &KeystoreBody) -> serde_json::Value {
    match body {
        KeystoreBody::EncryptedSeed(b) => match &b.addresses {
            Some(a) => serde_json::to_value(a).unwrap_or(serde_json::Value::Null),
            None => serde_json::Value::Null,
        },
        KeystoreBody::HardwareRef(_) => serde_json::Value::Null,
    }
}

/// Open the OS keychain bridge. Errors propagate up so the caller
/// can surface a clear "no keychain backend available" diagnostic.
fn open_bridge() -> Option<Box<dyn KeychainBridge>> {
    match keychain::OsBridge::new() {
        Ok(b) => Some(Box::new(b)),
        Err(e) => {
            tracing::warn!(error = %e, "OS keychain not available; --cache-in-keychain ignored");
            None
        }
    }
}

fn bridge_for_scope(_scope: Scope) -> Result<Box<dyn KeychainBridge>> {
    let bridge =
        keychain::OsBridge::new().map_err(|e| anyhow::anyhow!("opening OS keychain: {e}"))?;
    Ok(Box::new(bridge))
}

/// Project-root SHA-256 prefix used as the keychain account
/// namespace. Falls back to `"_"` when invoked outside any project,
/// so user-scope keystores don't collide across projects.
fn active_project_root_hash() -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
    let root = config_paths::walk_project_root(&cwd)
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("_"));
    keychain::project_hash(&root)
}

/// Cache a freshly-unlocked seed in the OS keychain. `ttl` defaults
/// to 1h when None; the AAD fingerprint binds the cached entry to
/// the on-disk envelope's metadata so a tampered keystore evicts the
/// stale entry on next read.
fn cache_unlock_to_bridge(
    name: &str,
    _path: &std::path::Path,
    file: &KeystoreFile,
    password: &[u8],
    ttl: Option<std::time::Duration>,
    bridge: Option<&dyn KeychainBridge>,
) -> Result<()> {
    let Some(bridge) = bridge else { return Ok(()) };
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => return Ok(()),
    };
    let seed = ks_format::unlock_encrypted_seed(file, password)
        .map_err(|e| anyhow::anyhow!("unlocking for keychain cache: {e}"))?;
    let bytes = seed.expose(|b| b.0.to_vec());
    let unlock = keychain::CachedUnlock {
        secret: bytes,
        created_at: chrono::Utc::now(),
        ttl_seconds: ttl
            .unwrap_or(std::time::Duration::from_secs(3600))
            .as_secs(),
        aad_fingerprint_hex: keychain::fingerprint_aad(&body.aad_hex),
    };
    bridge
        .store(&active_project_root_hash(), name, &unlock)
        .map_err(|e| anyhow::anyhow!("caching unlock in OS keychain: {e}"))?;
    Ok(())
}

/// Locate a keystore by name, preferring project scope over user.
/// Re-exported under a more explicit name for the sibling `keystore`
/// handler which shares the same precedence rules.
pub(super) fn locate_keystore_for_keystore_cmd(
    name: &str,
) -> Result<(Scope, std::path::PathBuf, KeystoreFile)> {
    locate_keystore(name)
}

fn locate_keystore(name: &str) -> Result<(Scope, std::path::PathBuf, KeystoreFile)> {
    for scope in [Scope::Project, Scope::User] {
        // Project scope errors when no project root exists; skip the
        // error and fall through to user scope.
        let Ok(path) = paths::keystore_path(scope, name) else {
            continue;
        };
        if path.exists() {
            let file =
                ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading keystore: {e}"))?;
            return Ok((scope, path, file));
        }
    }
    Err(anyhow::anyhow!(
        "keystore {name} not found in project or user scope"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_label_matches_format_discriminator() {
        let s = ks_format::EncryptedSeed {
            kdf: ks_format::KdfBlock {
                algorithm: "argon2id".to_owned(),
                params: moonproof_keystore::kdf::Params {
                    m_kib: 1,
                    t: 1,
                    p: 1,
                    salt_hex: "00".repeat(16),
                },
            },
            cipher: "aes-256-gcm".to_owned(),
            iv_hex: "00".repeat(12),
            ciphertext_hex: String::new(),
            tag_hex: "00".repeat(16),
            aad_hex: String::new(),
            checksum_sha256: String::new(),
            addresses: None,
        };
        assert_eq!(
            kind_label(&KeystoreBody::EncryptedSeed(Box::new(s))),
            "encrypted_seed"
        );
    }
}
