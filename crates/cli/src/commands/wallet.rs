//! `moonproof wallet` subcommand handlers.

use anyhow::{Context, Result};
use moonproof_keystore::format::{self as ks_format, KeystoreBody, KeystoreFile};
use moonproof_keystore::keychain::{self, KeychainBridge};
use moonproof_keystore::{kdf, migrate, seed};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::{format_dust, format_night};
use rand::rngs::OsRng;

use crate::cli::{
    HardwareDevice, ImportSource, PubkeyFormat, Scope, ScopeQuery, SignEncoding, TableJson,
    WalletAccountAddArgs, WalletAccountArgs, WalletAccountCommand, WalletAccountListArgs,
    WalletAccountRemoveArgs, WalletAccountShowArgs, WalletAddressArgs, WalletArgs,
    WalletBalanceArgs, WalletCoinsArgs, WalletCommand, WalletDeleteArgs, WalletDeregisterDustArgs,
    WalletExportPubkeysArgs, WalletExportSeedArgs, WalletHistoryArgs, WalletImportArgs,
    WalletListArgs, WalletLockArgs, WalletNameArgs, WalletNewArgs, WalletPendingArgs,
    WalletRegisterDustArgs, WalletRenameArgs, WalletRole, WalletRotatePasswordArgs, WalletShowArgs,
    WalletSignArgs, WalletSyncArgs, WalletTransferArgs, WalletUnlockArgs, WalletUseArgs,
    WalletVerifyArgs,
};
use crate::config::{edit as config_edit, paths as config_paths, resolver};
use crate::wallet::{paths, prompt};

pub fn run(args: WalletArgs, no_keychain: bool) -> Result<()> {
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
        WalletCommand::Balance(a) => run_async(balance(a, no_keychain)),
        WalletCommand::Transfer(a) => run_async(transfer(a, no_keychain)),
        WalletCommand::RegisterDust(a) => run_async(register_dust(a, no_keychain)),
        WalletCommand::Coins(a) => run_async(coins(a, no_keychain)),
        WalletCommand::Account(a) => account(a),
        WalletCommand::Sync(a) => run_async(sync_wallet_cmd(a, no_keychain)),
        WalletCommand::Pending(a) => run_async(pending_cmd(a, no_keychain)),
        WalletCommand::History(a) => run_async(history_cmd(a, no_keychain)),
        WalletCommand::RotatePassword(a) => rotate_password(&a),
        WalletCommand::ExportSeed(a) => export_seed(&a),
        WalletCommand::Sign(a) => sign_message(&a, no_keychain),
        WalletCommand::Verify(a) => verify_message(&a),
        WalletCommand::DeregisterDust(a) => run_async(deregister_dust(a, no_keychain)),
        WalletCommand::Use(a) => use_wallet(&a),
        WalletCommand::Migrate(a) => migrate_kdf(&a),
        WalletCommand::VerifyFile(a) => verify_file(&a),
        WalletCommand::Path(a) => wallet_path(&a),
        WalletCommand::Serve(a) => run_async(serve(a, no_keychain)),
    }
}

async fn serve(args: crate::cli::WalletServeArgs, no_keychain: bool) -> Result<()> {
    use crate::config::resolver::resolve;
    use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};
    use moonproof_wallet_server::{HostPersistence, ServerConfig};

    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };

    let private_state_cfg = cfg.merged.private_state.clone();
    let persistence = if private_state_cfg
        .as_ref()
        .and_then(|c| c.disabled)
        .unwrap_or(false)
    {
        None
    } else {
        let account_id = private_state_cfg
            .as_ref()
            .and_then(|c| c.account_id.clone())
            .unwrap_or_else(|| wallet_private_state::default_account_id(&session));
        let db_path = wallet_private_state::resolve_wallet_disk_path(
            &project_root,
            private_state_cfg.as_ref(),
            &account_id,
        );
        let password = wallet_private_state::session_password(&session)?;
        Some(HostPersistence {
            db_path,
            account_id,
            password,
        })
    };

    let token = args
        .token
        .or_else(|| std::env::var("MOONPROOF_WALLET_SERVER_TOKEN").ok());

    eprintln!(
        "wallet host: {} on {} (wallet `{}`)",
        session.network.name, args.bind, unlocked.file.name
    );
    moonproof_wallet_server::run_server(
        ServerConfig {
            addr: args.bind,
            sync_interval: args.sync_interval,
            auth_token: token,
            persistence,
        },
        session,
    )
    .await
}

// ---------------------------------------------------------------- file-level ops

fn migrate_kdf(args: &WalletNameArgs) -> Result<()> {
    let (_scope, path, file) = locate_keystore(&args.name)?;
    let pw = prompt::read_password(&format!("Password for '{}'", args.name))?;
    let mut rng = OsRng;
    let new_params = kdf::Params::default_v1(&mut rng);
    let migrated = migrate::migrate_kdf(&mut rng, &file, &pw, new_params)
        .map_err(|e| anyhow::anyhow!("migrating KDF parameters: {e}"))?;
    ks_format::write_atomic(&path, &migrated)
        .map_err(|e| anyhow::anyhow!("writing wallet: {e}"))?;
    println!(
        "migrated {} to current default KDF parameters ({})",
        args.name,
        path.display()
    );
    Ok(())
}

fn verify_file(args: &WalletNameArgs) -> Result<()> {
    let (_scope, path, file) = locate_keystore(&args.name)?;
    ks_format::verify_format(&file).map_err(|e| anyhow::anyhow!("verify failed: {e}"))?;
    if crate::output::is_json(false) {
        let payload = match &file.body {
            KeystoreBody::EncryptedSeed(b) => serde_json::json!({
                "ok": true,
                "name": args.name,
                "kind": "encrypted_seed",
                "path": path.display().to_string(),
                "kdf": {
                    "algorithm": b.kdf.algorithm,
                    "m_kib": b.kdf.params.m_kib,
                    "t": b.kdf.params.t,
                    "p": b.kdf.params.p,
                },
                "cipher": b.cipher,
            }),
            KeystoreBody::HardwareRef(_) => serde_json::json!({
                "ok": true,
                "name": args.name,
                "kind": "hardware_ref",
                "path": path.display().to_string(),
            }),
        };
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
    if let KeystoreBody::EncryptedSeed(b) = &file.body {
        println!(
            "wallet {} ok: kdf={} cipher={} m_kib={} t={} p={}",
            args.name,
            b.kdf.algorithm,
            b.cipher,
            b.kdf.params.m_kib,
            b.kdf.params.t,
            b.kdf.params.p
        );
    } else {
        println!("wallet {} ok (hardware_ref)", args.name);
    }
    println!("path:    {}", path.display());
    Ok(())
}

fn wallet_path(args: &WalletNameArgs) -> Result<()> {
    // Don't read the file — `wallet path` should work even when the
    // on-disk file is corrupted. Locate by walking the two scope paths.
    for scope in [Scope::Project, Scope::User] {
        let Ok(p) = paths::keystore_path(scope, &args.name) else {
            continue;
        };
        if p.exists() {
            if crate::output::is_json(false) {
                let scope_label = match scope {
                    Scope::Project => "project",
                    Scope::User => "user",
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "name": args.name,
                        "scope": scope_label,
                        "path": p.display().to_string(),
                    }))?
                );
            } else {
                println!("{}", p.display());
            }
            return Ok(());
        }
    }
    anyhow::bail!("no wallet named {} in project or user scope", args.name)
}

// ---------------------------------------------------------------- use

fn use_wallet(args: &WalletUseArgs) -> Result<()> {
    // Validate keystore exists at either scope before writing config.
    // Refuse to silently set a default to a missing keystore.
    // Project-scope lookup is soft: if no project moonproof.toml is
    // around, the user may still have a user-scope keystore.
    let project_path = paths::keystore_path(Scope::Project, &args.name).ok();
    let user_path = paths::keystore_path(Scope::User, &args.name)?;
    let project_present = project_path.as_ref().is_some_and(|p| p.exists());
    let user_present = user_path.exists();
    if !project_present && !user_present {
        let project_hint = project_path
            .as_ref()
            .map_or_default(|p| format!(" or {}", p.display()));
        anyhow::bail!(
            "no wallet named {} on disk (looked for {}{}); \
             run `moonproof wallet new {}` first or pick a different name",
            args.name,
            user_path.display(),
            project_hint,
            args.name,
        );
    }

    let target = match args.scope {
        Scope::User => config_paths::user_path()?,
        Scope::Project => config_paths::project_path()?.ok_or_else(|| {
            anyhow::anyhow!(
                "no project moonproof.toml found in current dir or any ancestor; \
                 run `moonproof wallet use --scope user {}` to set a user-scope default",
                args.name
            )
        })?,
    };
    config_edit::set(&target, "wallet.default_wallet", &args.name)
        .with_context(|| format!("writing wallet.default_wallet in {}", target.display()))?;
    if crate::output::is_json(false) {
        crate::output::print_json(&serde_json::json!({
            "default_wallet": args.name,
            "path": target.display().to_string(),
        }))?;
    } else {
        crate::output::success(&format!(
            "default wallet set to {} {}",
            crate::output::style::bold(&args.name),
            crate::output::style::dim(&format!("({})", target.display()))
        ));
    }
    Ok(())
}

fn run_async<F: std::future::Future<Output = Result<()>>>(fut: F) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(fut)
}

// ---------------------------------------------------------------- new

fn new(args: &WalletNewArgs) -> Result<()> {
    let path = paths::keystore_path(args.scope, &args.name)?;
    if path.exists() {
        anyhow::bail!(
            "wallet {} already exists at {}; pick a different name or delete the existing one",
            args.name,
            path.display()
        );
    }

    let mut rng = OsRng;
    let words = usize::try_from(args.words)
        .map_err(|_| anyhow::anyhow!("invalid word count {}", args.words))?;
    let (mnemonic, seed_secret) = seed::generate(&mut rng, words)
        .with_context(|| format!("generating BIP39 mnemonic ({words} words)"))?;

    let password = prompt::read_new_password(&format!("Password for wallet '{}'", args.name))?;
    let network = crate::wallet::chain::resolve_network(args.network.as_deref())?;
    let addresses =
        seed_secret.expose(|b| moonproof_wallet::derive_addresses(&b.0, &network.network_id))?;
    let created_at = chrono::Utc::now();

    let file = ks_format::build_encrypted_seed(
        &mut rng,
        &password,
        &args.name,
        created_at,
        &seed_secret,
        Some(addresses.clone()),
    )
    .map_err(|e| anyhow::anyhow!("sealing wallet: {e}"))?;

    ks_format::write_atomic(&path, &file).map_err(|e| anyhow::anyhow!("writing wallet: {e}"))?;

    crate::output::success(&format!(
        "created wallet {} {}",
        crate::output::style::bold(&args.name),
        crate::output::style::dim(&format!("({})", path.display()))
    ));
    let mut kv = crate::output::Kv::new().indent(2);
    if let Some(addr) = &addresses.night_bech32 {
        kv.row("night address", crate::output::style::hash(addr));
    }
    if let Some(addr) = &addresses.shielded_bech32 {
        kv.row("shielded address", crate::output::style::hash(addr));
    }
    kv.row(
        "coin pk (hex)",
        crate::output::style::dim(&addresses.coin_pk_hex),
    );
    kv.row(
        "enc pk (hex)",
        crate::output::style::dim(&addresses.enc_pk_hex),
    );
    kv.print();
    if args.show_mnemonic {
        println!();
        crate::output::section("BIP39 Mnemonic — write this down; not shown again");
        println!("  {}", crate::output::style::bold_yellow(&mnemonic));
    } else {
        println!();
        crate::output::hint(
            "mnemonic was not displayed; pass --show-mnemonic at create time to view it once (the keystore stores only the derived 64-byte seed)",
        );
    }
    if args.cache_in_keychain {
        let bridge = open_bridge();
        let dyn_ref = bridge.as_deref();
        cache_unlock_to_bridge(&args.name, &path, &file, &password, None, dyn_ref)?;
        crate::output::success("unlock cached in OS keychain");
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
                // Non-keystore `.json` files share this dir (the desktop
                // app keeps address-book / proving-backend / ui-prefs
                // here too). They aren't keystores — skip quietly; `-v`
                // surfaces the parse error for genuinely corrupt files.
                Err(e) => {
                    tracing::debug!(path = %path.display(), "skipping non-keystore file: {e}");
                }
            }
        }
    }

    if crate::output::is_json(matches!(args.format, TableJson::Json)) {
        let payload = serde_json::json!(entries
            .iter()
            .map(|(scope, name, file)| serde_json::json!({
                "scope": format!("{scope:?}"),
                "name": name,
                "kind": kind_label(&file.body),
                "created_at": file.created_at,
            }))
            .collect::<Vec<_>>());
        crate::output::print_json(&payload)?;
    } else {
        if entries.is_empty() {
            crate::output::hint("(no wallets)");
            return Ok(());
        }
        let mut table = crate::output::Table::new(&["scope", "name", "kind", "created"]);
        for (scope, name, file) in entries {
            table.row([
                crate::output::style::dim(&format!("{scope:?}")),
                crate::output::style::bold(&name),
                kind_label(&file.body).to_owned(),
                crate::output::style::dim(&file.created_at.to_string()),
            ]);
        }
        table.print();
    }
    Ok(())
}

// ---------------------------------------------------------------- show

fn show(args: &WalletShowArgs) -> Result<()> {
    let (scope, path, file) = locate_keystore(&args.name)?;

    if crate::output::is_json(matches!(args.format, TableJson::Json)) {
        let payload = serde_json::json!({
            "scope": format!("{scope:?}"),
            "name": file.name,
            "kind": kind_label(&file.body),
            "created_at": file.created_at,
            "path": path.display().to_string(),
            "addresses": addresses_for_show(&file.body),
        });
        crate::output::print_json(&payload)?;
    } else {
        let mut kv = crate::output::Kv::new();
        kv.row("scope", format!("{scope:?}"));
        kv.row("name", crate::output::style::bold(&file.name));
        kv.row("kind", kind_label(&file.body));
        kv.row("created_at", file.created_at.to_string());
        kv.row("path", path.display().to_string());
        kv.print();
        if let KeystoreBody::EncryptedSeed(body) = &file.body {
            if let Some(a) = &body.addresses {
                println!();
                let mut addr_kv = crate::output::Kv::new();
                addr_kv.row("network", &a.network);
                if let Some(v) = &a.night_bech32 {
                    addr_kv.row("night", v);
                }
                if let Some(v) = &a.dust_bech32 {
                    addr_kv.row("dust", v);
                }
                if let Some(v) = &a.shielded_bech32 {
                    addr_kv.row("shielded", v);
                }
                addr_kv.row("coin pk", &a.coin_pk_hex);
                addr_kv.row("enc pk", &a.enc_pk_hex);
                addr_kv.print();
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
                "wallet {} is a hardware_ref; export-pubkeys is not yet wired for that kind",
                args.name
            );
        }
    };
    let addresses = body.addresses.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "wallet {} pre-dates embedded address storage; rotate via `moonproof wallet migrate` to populate",
            args.name
        )
    })?;

    if crate::output::is_json(matches!(args.format, PubkeyFormat::Json)) {
        crate::output::print_json(&addresses)?;
        return Ok(());
    }
    match args.format {
        PubkeyFormat::Bech32 | PubkeyFormat::Json => {
            let mut kv = crate::output::Kv::new();
            if let Some(v) = &addresses.night_bech32 {
                kv.row("night", v);
            }
            if let Some(v) = &addresses.dust_bech32 {
                kv.row("dust", v);
            }
            if let Some(v) = &addresses.shielded_bech32 {
                kv.row("shielded", v);
            }
            kv.print();
        }
        PubkeyFormat::Hex => {
            let mut kv = crate::output::Kv::new();
            kv.row("coin_pk", &addresses.coin_pk_hex);
            kv.row("enc_pk", &addresses.enc_pk_hex);
            kv.print();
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

const MNEMONIC_ENV: &str = "MOONPROOF_MNEMONIC";

fn import_mnemonic(args: &WalletImportArgs) -> Result<()> {
    let phrase = match std::env::var(MNEMONIC_ENV) {
        Ok(s) if !s.is_empty() => s,
        _ => rpassword::prompt_password(format!("BIP39 mnemonic for wallet '{}': ", args.name))
            .context("reading mnemonic")?,
    };
    let seed_secret =
        seed::seed_from_mnemonic(phrase.trim()).map_err(|e| anyhow::anyhow!("{e}"))?;
    seal_imported_seed(&args.name, args.scope, args.cache_in_keychain, &seed_secret)
}

fn import_seed_hex(args: &WalletImportArgs) -> Result<()> {
    let raw = rpassword::prompt_password(format!(
        "Hex seed for wallet '{}' (with or without 0x prefix): ",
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
    seal_imported_seed(&args.name, args.scope, args.cache_in_keychain, &seed_secret)
}

fn seal_imported_seed(
    name: &str,
    scope: Scope,
    cache_in_keychain: bool,
    seed_secret: &moonproof_keystore::seed::Seed,
) -> Result<()> {
    let path = paths::keystore_path(scope, name)?;
    if path.exists() {
        anyhow::bail!(
            "wallet {name} already exists at {}; pick a different name or delete first",
            path.display()
        );
    }
    let mut rng = OsRng;
    let password = prompt::read_new_password(&format!("Password for wallet '{name}'"))?;
    let addresses =
        seed_secret.expose(|b| moonproof_wallet::derive_addresses(&b.0, &NetworkId::Undeployed))?;
    let created_at = chrono::Utc::now();
    let file = ks_format::build_encrypted_seed(
        &mut rng,
        &password,
        name,
        created_at,
        seed_secret,
        Some(addresses.clone()),
    )
    .map_err(|e| anyhow::anyhow!("sealing wallet: {e}"))?;
    ks_format::write_atomic(&path, &file).map_err(|e| anyhow::anyhow!("writing wallet: {e}"))?;
    println!("imported wallet {name} at {}", path.display());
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
            "wallet {} already exists at {}; rename target must be free",
            args.new,
            new_path.display()
        );
    }
    let password = prompt::read_password(&format!("Password for wallet '{}'", args.old))?;
    let mut rng = OsRng;
    let renamed = migrate::rename(&mut rng, &file, &password, &args.new)
        .map_err(|e| anyhow::anyhow!("renaming wallet: {e}"))?;
    ks_format::write_atomic(&new_path, &renamed)
        .map_err(|e| anyhow::anyhow!("writing renamed wallet: {e}"))?;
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
        anyhow::bail!("deleting a wallet is irreversible; re-run with --confirm to proceed");
    }
    let (scope, path, _file) = locate_keystore(&args.name)?;
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    if let Ok(bridge) = bridge_for_scope(scope) {
        let project = active_project_root_hash();
        let _ = bridge.delete(&project, &args.name);
    }
    println!("deleted wallet {} ({})", args.name, path.display());
    Ok(())
}

// ---------------------------------------------------------------- unlock

fn unlock(args: &WalletUnlockArgs) -> Result<()> {
    let (scope, path, file) = locate_keystore(&args.name)?;
    let password = prompt::read_password(&format!("Password for wallet '{}'", args.name))?;
    let _seed = ks_format::unlock_encrypted_seed(&file, &password)
        .map_err(|e| anyhow::anyhow!("unlocking wallet: {e}"))?;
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
        .or_else(default_wallet_from_config)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no wallet selected; pass --wallet <name> or set [wallet] default_wallet in moonproof.toml"
            )
        })?;
    let (_scope, _path, file) = locate_keystore(&name)?;
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => {
            anyhow::bail!("wallet {name} is a hardware_ref; address derivation deferred")
        }
    };
    let addr = body.addresses.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "wallet {name} pre-dates embedded addresses; rotate via `moonproof wallet migrate`"
        )
    })?;
    if crate::output::is_json(false) {
        let payload = match args.role {
            WalletRole::Night => serde_json::json!({
                "wallet": name,
                "role": "night",
                "address": addr.night_bech32,
                "night": addr.night_bech32,
            }),
            WalletRole::Dust => serde_json::json!({
                "wallet": name,
                "role": "dust",
                "address": addr.dust_bech32,
                "dust": addr.dust_bech32,
            }),
            WalletRole::Shielded => serde_json::json!({
                "wallet": name,
                "role": "shielded",
                "address": addr.shielded_bech32,
                "shielded": addr.shielded_bech32,
            }),
            WalletRole::All => serde_json::json!({
                "wallet": name,
                "role": "all",
                "night": addr.night_bech32,
                "dust": addr.dust_bech32,
                "shielded": addr.shielded_bech32,
            }),
        };
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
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
        None => println!("{label:<10} (not derived for this wallet yet)"),
    }
}

fn default_wallet_from_config() -> Option<String> {
    let resolved = resolver::resolve().ok()?;
    resolved.merged.wallet?.default_wallet
}

async fn balance(args: WalletBalanceArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;

    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    print_balance(&unlocked, &session, &synced, crate::output::is_json(false));
    Ok(())
}

fn print_balance(
    unlocked: &crate::wallet::unlock::UnlockedKeystore,
    session: &crate::wallet::chain::WalletSession,
    synced: &crate::wallet::chain::FacadeState,
    json: bool,
) {
    if json {
        print_balance_json(unlocked, session, synced);
    } else {
        print_balance_text(unlocked, session, synced);
    }
}

fn print_balance_json(
    unlocked: &crate::wallet::unlock::UnlockedKeystore,
    session: &crate::wallet::chain::WalletSession,
    synced: &crate::wallet::chain::FacadeState,
) {
    let native = moonproof_wallet::TokenType::new("native");
    let unshielded_summary = synced.unshielded.balance_for(&native);
    let dust_balance = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    let shielded_balance = moonproof_wallet::shielded::wallet_balance(
        &synced.shielded,
        &session.wallet.zswap_secret_keys(),
    );
    let progress = synced.progress();

    let unlock = if unlocked.from_keychain {
        "OS keychain"
    } else {
        "password prompt"
    };
    let mut shielded = serde_json::Map::new();
    for (token, summary) in &shielded_balance {
        let key = if token.0 .0 == [0u8; 32] {
            "NIGHT".to_owned()
        } else {
            hex::encode(token.0 .0)
        };
        shielded.insert(
            key,
            serde_json::json!({
                "available": summary.available.to_string(),
                "pending": summary.pending.to_string(),
            }),
        );
    }
    let mut obj = serde_json::json!({
        "wallet": unlocked.file.name,
        "scope": format!("{:?}", unlocked.scope),
        "path": unlocked.path.display().to_string(),
        "unlock": unlock,
        "network": session.network.name,
        "chain_kind": session.network.chain_kind,
        "prover": "local",
        "address": session.wallet.bech32_address,
        "synced": {
            "applied": progress.min_applied_index(),
            "highest": progress.max_highest_index(),
            "connected": progress.is_connected(),
        },
        "night": {
            "available": unshielded_summary.available.to_string(),
            "pending": unshielded_summary.pending.to_string(),
        },
        "dust": { "available": dust_balance.to_string() },
        "shielded": shielded,
    });
    if let Some(url) = &session.network.proof_server_url {
        obj["proof_server_url"] = serde_json::Value::String(url.clone());
    }
    let _ = crate::output::print_json(&obj);
}

fn print_balance_text(
    unlocked: &crate::wallet::unlock::UnlockedKeystore,
    session: &crate::wallet::chain::WalletSession,
    synced: &crate::wallet::chain::FacadeState,
) {
    use crate::output::{self, style};

    let native = moonproof_wallet::TokenType::new("native");
    let unshielded_summary = synced.unshielded.balance_for(&native);
    let dust_balance = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    let shielded_balance = moonproof_wallet::shielded::wallet_balance(
        &synced.shielded,
        &session.wallet.zswap_secret_keys(),
    );
    let progress = synced.progress();

    output::banner(
        &format!("Wallet: {}", unlocked.file.name),
        Some(&format!(
            "{} ({})",
            session.network.name, session.network.chain_kind
        )),
    );
    let mut meta = output::Kv::new().indent(2);
    meta.row(
        "keystore",
        style::path(&unlocked.path.display().to_string()),
    );
    meta.row(
        "unlock",
        if unlocked.from_keychain {
            style::green("OS keychain")
        } else {
            style::dim("password prompt")
        },
    );
    meta.row(
        "prover",
        match &session.network.proof_server_url {
            Some(prover) => format!("local {}", style::dim(&format!("(remote: {prover})"))),
            None => "local".to_owned(),
        },
    );
    meta.row("address", style::hash(&session.wallet.bech32_address));
    let sync_state = if progress.is_connected() {
        style::green("connected")
    } else {
        style::yellow("disconnected")
    };
    meta.row(
        "synced",
        format!(
            "applied={} highest={} ({sync_state})",
            progress.min_applied_index(),
            progress.max_highest_index()
        ),
    );
    meta.print();

    println!();
    output::section("Balances");
    let mut bal = output::Kv::new().indent(2);
    bal.row(
        "NIGHT",
        format!(
            "{}  {}",
            style::amount(&format!(
                "{} available",
                format_night(unshielded_summary.available)
            )),
            style::dim(&format!(
                "({} pending)",
                format_night(unshielded_summary.pending)
            ))
        ),
    );
    bal.row(
        "DUST",
        style::bold_cyan(&format!("{} available", format_dust(dust_balance))),
    );
    if shielded_balance.is_empty() {
        bal.row("Shielded", style::dim("(no coins)"));
    } else {
        for (token, summary) in &shielded_balance {
            if token.0 .0 == [0u8; 32] {
                bal.row(
                    "Shielded NIGHT",
                    format!(
                        "{}  {}",
                        style::amount(&format!("{} available", format_night(summary.available))),
                        style::dim(&format!("({} pending)", format_night(summary.pending)))
                    ),
                );
            } else {
                let hex_tok = hex::encode(token.0 .0);
                bal.row(
                    format!("Shielded {}…", &hex_tok[..12]),
                    format!(
                        "{}  {}",
                        style::amount(&format!("{} available", summary.available)),
                        style::dim(&format!("({} pending)", summary.pending))
                    ),
                );
            }
        }
    }
    bal.print();
}

async fn transfer(args: WalletTransferArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};
    use moonproof_wallet::{build_facade_transfer_recipe, TransferOptions, TransferSigningKeys};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(None)?;

    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        &format!(
            "transfer {} {} to {}",
            args.amount, args.token, args.address
        ),
    )?;

    let outputs =
        moonproof_wallet::build_combined_outputs(&args.address, args.amount, &args.token)?;

    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let zswap_keys = session.wallet.zswap_secret_keys();
    let dust_sk = session.wallet.dust_secret_key();
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &session.wallet.signing_key,
        night_verifying_key: &session.wallet.verifying_key,
        sender_owner: session.wallet.owner_bytes(),
    };

    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let options = TransferOptions {
        ttl,
        current_time: block_ts,
        pay_fees: true,
    };

    if let Some(memo) = &args.memo {
        // ledger-8 unshielded transfers carry no chain-visible memo
        // channel; refusing prevents silent data loss.
        anyhow::bail!(
            "wallet transfer --memo is not supported on this protocol version (memo={memo:?})"
        );
    }

    let mut rng = rand::rngs::OsRng;
    let (recipe, post_spend) =
        build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)
            .map_err(|e| anyhow::anyhow!("build_facade_transfer_recipe: {e}"))?;

    let stage = match args.wait {
        Some(crate::cli::WaitMode::Submitted) => moonproof_node_client::SubmissionStage::Submitted,
        Some(crate::cli::WaitMode::InBlock) => moonproof_node_client::SubmissionStage::InBlock,
        Some(crate::cli::WaitMode::Finalized) => moonproof_node_client::SubmissionStage::Finalized,
        None => moonproof_wallet::session::default_submission_stage(&session.network),
    };
    // Hard ceiling so a stalled finality stream can't hang the
    // command forever; the tx may still land after we give up, so
    // point the user at `wallet pending`.
    let submit_budget =
        std::time::Duration::from_secs(moonproof_wallet::session::TRANSACTION_TTL_SECS);
    let event = match tokio::time::timeout(
        submit_budget,
        chain::submit_signed_recipe(&session, recipe, stage),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => anyhow::bail!(
            "transaction submitted but did not reach the `{}` stage within {}s; it may \
             still land — check `moonproof wallet pending` or the indexer before retrying",
            match stage {
                moonproof_node_client::SubmissionStage::Submitted => "submitted",
                moonproof_node_client::SubmissionStage::InBlock => "in-block",
                moonproof_node_client::SubmissionStage::Finalized => "finalized",
            },
            submit_budget.as_secs()
        ),
    };

    // Persist the post-spend facade so the pending markers survive
    // this process; otherwise a second transfer issued before the
    // next sync re-selects the same UTXOs and the node rejects it.
    chain::persist_wallet_state(&session, &post_spend).await;

    print_submission_event(&event);
    Ok(())
}

fn print_submission_event(event: &moonproof_node_client::SubmissionEvent) {
    use crate::output::{self, style};
    use moonproof_node_client::SubmissionEvent;
    match event {
        SubmissionEvent::Submitted { tx_hash, .. } => {
            output::success(&format!(
                "submitted {} tx {}",
                output::badge::arrow(),
                style::hash(tx_hash)
            ));
        }
        SubmissionEvent::InBlock {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => {
            output::success(&format!(
                "in-block {} tx {} {}",
                output::badge::arrow(),
                style::hash(tx_hash),
                style::dim(&format!("(height {block_height}, block {block_hash})"))
            ));
        }
        SubmissionEvent::Finalized {
            tx_hash,
            block_hash,
            block_height,
            ..
        } => {
            output::success(&format!(
                "finalized {} tx {} {}",
                output::badge::arrow(),
                style::hash(tx_hash),
                style::dim(&format!("(height {block_height}, block {block_hash})"))
            ));
        }
    }
}

async fn register_dust(args: WalletRegisterDustArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(None)?;

    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "register NIGHT UTxOs for DUST generation on mainnet",
    )?;

    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let stage = moonproof_wallet::session::default_submission_stage(&session.network);
    let event = match chain::register_unregistered_night(&session, synced, stage).await? {
        chain::DustRegistration::Registered { event, utxos } => {
            crate::output::success(&format!(
                "registered {} UTXO(s) for DUST generation",
                crate::output::style::bold(&utxos.to_string())
            ));
            event
        }
        chain::DustRegistration::NothingToRegister => {
            crate::output::hint(
                "nothing to register: every available NIGHT UTXO is already generating DUST",
            );
            return Ok(());
        }
    };
    print_submission_event(&event);

    // Poll until the indexer indexes any non-zero DUST accrual for the
    // newly-registered UTxOs. Without this, a follow-up `wallet
    // balance` shows zero DUST until the indexer catches up — confusing
    // when the registration tx was already in-block. Skipped when the
    // user passed `--no-wait` (`args.no_wait` mirrors faucet/transfer).
    if !args.no_wait {
        crate::output::edim("waiting for DUST to begin accruing (indexer-lag)...");
        match moonproof_wallet::session::wait_for_dust_balance(&session, 1).await {
            Ok(_) => crate::output::esuccess("DUST accrual confirmed"),
            Err(e) => crate::output::warn(&format!("DUST accrual not yet observed: {e}")),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- deregister-dust

async fn deregister_dust(args: WalletDeregisterDustArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};
    use moonproof_wallet::{build_deregistration_recipe, RegistrationParams};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(None)?;

    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "deregister NIGHT UTxOs from DUST generation on mainnet",
    )?;

    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let registered: Vec<_> = synced
        .unshielded
        .available()
        .filter(|u| u.meta.registered_for_dust_generation)
        .cloned()
        .collect();
    if registered.is_empty() {
        println!("nothing to deregister: no registered NIGHT UTXOs found");
        return Ok(());
    }

    let dust_sk = session.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let params = RegistrationParams {
        night_signing_key: &session.wallet.signing_key,
        night_verifying_key: &session.wallet.verifying_key,
        dust_secret_key: Some(&dust_sk),
        ttl,
        current_time: block_ts,
    };

    let mut rng = rand::rngs::OsRng;
    let (signed, _) = build_deregistration_recipe(&mut rng, synced.clone(), &registered, &params)
        .map_err(|e| anyhow::anyhow!("build_deregistration_recipe: {e}"))?;

    let stage = moonproof_wallet::session::default_submission_stage(&session.network);
    let event = chain::submit_signed_recipe(&session, signed.recipe, stage).await?;

    println!("deregistered {} UTXO(s)", registered.len());
    print_submission_event(&event);

    // Confirm by re-syncing and checking that no UTxOs are still
    // flagged `registered_for_dust_generation`. Indexer lag means this
    // can take a few seconds even after `Finalized`. Skip with
    // `--no-wait` for scripted flows.
    if !args.no_wait {
        eprintln!("waiting for deregistration to reflect in indexer state...");
        let timeout = moonproof_wallet::session::resolve_indexer_sync_timeout(&session.network);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let resynced = chain::sync_wallet(&session).await?;
            let still_registered = resynced
                .unshielded
                .available()
                .filter(|u| u.meta.registered_for_dust_generation)
                .count();
            if still_registered == 0 {
                eprintln!("deregistration confirmed; no registered UTxOs remain.");
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                eprintln!(
                    "note: deregistration submitted but {still_registered} UTxO(s) still \
                     appear registered after {}s of indexer polling; the chain may need \
                     more time to index the deregistration event.",
                    timeout.as_secs()
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- rotate-password

fn rotate_password(args: &WalletRotatePasswordArgs) -> Result<()> {
    let (scope, path, file) = locate_keystore(&args.name)?;
    let old = prompt::read_password(&format!("Current password for wallet '{}'", args.name))?;
    let new = prompt::read_new_password(&format!("New password for wallet '{}'", args.name))?;
    let mut rng = OsRng;
    let rotated = migrate::change_password(&mut rng, &file, &old, &new)
        .map_err(|e| anyhow::anyhow!("rotating wallet password: {e}"))?;
    ks_format::write_atomic(&path, &rotated)
        .map_err(|e| anyhow::anyhow!("writing rotated wallet: {e}"))?;
    // Any cached unlock under the old password is now stale — purge it.
    if let Ok(bridge) = bridge_for_scope(scope) {
        let project = active_project_root_hash();
        let _ = bridge.delete(&project, &args.name);
    }
    println!("rotated password for {}", args.name);
    println!("note: cached keychain unlock (if any) was purged; re-unlock with `wallet unlock`");
    Ok(())
}

// ---------------------------------------------------------------- export-seed

fn export_seed(args: &WalletExportSeedArgs) -> Result<()> {
    if !args.confirm {
        anyhow::bail!(
            "exporting the seed prints irrecoverable secret material; re-run with --confirm to proceed"
        );
    }
    let (_scope, _path, file) = locate_keystore(&args.name)?;
    let password = prompt::read_password(&format!("Password for wallet '{}'", args.name))?;
    let seed = ks_format::unlock_encrypted_seed(&file, &password)
        .map_err(|e| anyhow::anyhow!("unlocking wallet: {e}"))?;
    let seed_hex = seed.expose(|b| Ok::<_, std::convert::Infallible>(hex::encode(b.0)))?;
    if crate::output::is_json(false) {
        println!(
            "{}",
            serde_json::json!({
                "name": args.name,
                "seed_hex": seed_hex,
            })
        );
    } else {
        println!("seed_hex={seed_hex}");
        println!("note: wallet stores raw seed bytes only; the original BIP39 mnemonic is not recoverable from a stored wallet.");
    }
    Ok(())
}

// ---------------------------------------------------------------- sign

fn sign_message(args: &WalletSignArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::unlock as ks_unlock;
    use moonproof_wallet::signing::{sign_data, signing_key_from_seed};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;

    let payload = decode_sign_payload(&args.message, args.encoding)?;
    let output = ks_unlock::with_seed_bytes(&unlocked, |seed| {
        let sk = signing_key_from_seed(seed, 0, 0)
            .map_err(|e| anyhow::anyhow!("derive signing key: {e}"))?;
        sign_data(&sk, &payload).map_err(|e| anyhow::anyhow!("sign_data: {e}"))
    })?;

    if crate::output::is_json(false) {
        println!(
            "{}",
            serde_json::json!({
                "data_hex": output.data_hex,
                "signature_hex": output.signature_hex,
                "verifying_key_hex": output.verifying_key_hex,
                "scheme": output.scheme,
            })
        );
    } else {
        println!("data_hex          {}", output.data_hex);
        println!("signature_hex     {}", output.signature_hex);
        println!("verifying_key_hex {}", output.verifying_key_hex);
        println!("scheme            {}", output.scheme);
    }
    Ok(())
}

fn verify_message(args: &WalletVerifyArgs) -> Result<()> {
    use moonproof_wallet::signing::verify_data;
    let payload = decode_sign_payload(&args.message, args.encoding)?;
    let ok = verify_data(
        &args.verifying_key,
        &payload,
        &args.signature,
        args.scheme.as_deref(),
    )
    .map_err(|e| anyhow::anyhow!("verify_data: {e}"))?;
    if ok {
        if crate::output::is_json(false) {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "bytes": payload.len(),
                    "verifying_key": args.verifying_key,
                    "scheme": args.scheme.as_deref().unwrap_or("schnorr_bip340"),
                }))?
            );
        } else {
            println!("ok: signature verifies for {} bytes", payload.len());
        }
        Ok(())
    } else {
        anyhow::bail!("signature does NOT verify");
    }
}

fn decode_sign_payload(message: &str, encoding: SignEncoding) -> Result<Vec<u8>> {
    use moonproof_wallet::signing::DataEncoding;
    match encoding {
        SignEncoding::Text => Ok(message.as_bytes().to_vec()),
        SignEncoding::Hex => DataEncoding::Hex
            .decode(message)
            .map_err(|e| anyhow::anyhow!("hex decode: {e}")),
        SignEncoding::Base64 => DataEncoding::Base64
            .decode(message)
            .map_err(|e| anyhow::anyhow!("base64 decode: {e}")),
        SignEncoding::File => {
            std::fs::read(message).with_context(|| format!("read message file {message}"))
        }
    }
}

#[derive(serde::Serialize)]
struct CoinRow<'a> {
    index: usize,
    nullifier: String,
    nonce: String,
    color: String,
    value: u128,
    mt_index: u64,
    status: &'a str,
}

async fn coins(args: WalletCoinsArgs, no_keychain: bool) -> Result<()> {
    use crate::wallet::{chain, unlock as ks_unlock};

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;

    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;

    let token_filter = parse_token_filter(&args.token)?;
    let secret_keys = session.wallet.zswap_secret_keys();

    let mut rows: Vec<CoinRow<'_>> = Vec::new();
    for (i, (nullifier, qcoin)) in synced.shielded.local().coins.iter().enumerate() {
        let pending_spent = synced.shielded.is_pending_spend(&nullifier);
        if pending_spent && !args.include_spent {
            continue;
        }
        let color_hex = hex::encode(qcoin.type_.0 .0);
        if let Some(filter) = &token_filter {
            if &color_hex != filter {
                continue;
            }
        }
        rows.push(CoinRow {
            index: i,
            nullifier: hex::encode(nullifier.0 .0),
            nonce: hex::encode(qcoin.nonce.0 .0),
            color: color_hex,
            value: qcoin.value,
            mt_index: qcoin.mt_index,
            status: if pending_spent {
                "pending-spend"
            } else {
                "live"
            },
        });
    }
    let _ = secret_keys; // reserved for future spent-via-nullifier check

    if crate::output::is_json(false) {
        crate::output::print_json(&rows)?;
    } else if rows.is_empty() {
        crate::output::hint(&format!(
            "no shielded coins (network: {})",
            session.network.name
        ));
    } else {
        let mut table =
            crate::output::Table::new(&["idx", "color", "nonce", "value", "mt_index", "status"])
                .align_right(&[0, 3, 4])
                .with_rule();
        for r in &rows {
            let color_short = if r.color.len() > 12 {
                format!("{}…", &r.color[..11])
            } else {
                r.color.clone()
            };
            let nonce_short = if r.nonce.len() > 20 {
                format!("{}…{}", &r.nonce[..10], &r.nonce[r.nonce.len() - 6..])
            } else {
                r.nonce.clone()
            };
            let styled_status = if r.status == "live" {
                crate::output::style::green(r.status)
            } else {
                crate::output::style::yellow(r.status)
            };
            table.row([
                crate::output::style::dim(&r.index.to_string()),
                crate::output::style::cyan(&color_short),
                crate::output::style::hash(&nonce_short),
                crate::output::style::amount(&r.value.to_string()),
                r.mt_index.to_string(),
                styled_status,
            ]);
        }
        table.print();
    }
    Ok(())
}

/// Translate a CLI `--token` filter into a hex-encoded
/// `ShieldedTokenType`.  `all` returns `None` (unfiltered); `NIGHT`
/// means the wallet's native shielded NIGHT type.
fn parse_token_filter(token: &str) -> Result<Option<String>> {
    let trimmed = token.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    if trimmed.eq_ignore_ascii_case("night") {
        // Shielded-NIGHT token type is the all-zero hash: ledger's
        // canonical "native" sentinel.
        return Ok(Some("00".repeat(32)));
    }
    let stripped = trimmed.trim_start_matches("0x");
    let bytes =
        hex::decode(stripped).with_context(|| format!("--token `{token}` is not valid hex"))?;
    if bytes.len() != 32 {
        anyhow::bail!(
            "--token must be 32 bytes (got {}); pass `NIGHT`, `all`, or a 64-char hex string",
            bytes.len()
        );
    }
    Ok(Some(hex::encode(bytes)))
}

fn resolve_keystore_name(arg: Option<&str>) -> Result<String> {
    if let Some(n) = arg {
        return Ok(n.to_owned());
    }
    default_wallet_from_config().ok_or_else(|| {
        anyhow::anyhow!(
            "no wallet selected; pass --wallet <name> or set [wallet] default_wallet in moonproof.toml"
        )
    })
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
        config_edit::set(&path, &format!("accounts.{}.mnemonic", args.name), m)?;
    } else if let Some(env) = &args.mnemonic_env {
        config_edit::set(&path, &format!("accounts.{}.mnemonic_env", args.name), env)?;
    } else if let Some(ks) = &args.keystore {
        config_edit::set(&path, &format!("accounts.{}.wallet", args.name), ks)?;
    } else {
        anyhow::bail!(
            "clap should have enforced exactly one of --mnemonic / --mnemonic-env / --wallet"
        );
    }
    crate::output::esuccess(&format!(
        "added account {} to {}",
        crate::output::err_style::bold(&args.name),
        crate::output::err_style::path(&path.display().to_string())
    ));
    Ok(())
}

fn account_list(args: &WalletAccountListArgs) -> Result<()> {
    let resolved = resolver::resolve()?;
    let mut table = if args.show_resolution {
        crate::output::Table::new(&["account", "source", "scope"]).with_rule()
    } else {
        crate::output::Table::new(&["account", "source"]).with_rule()
    };
    let mut count = 0usize;
    for (scope, layer) in scopes_for_listing(args.scope, &resolved) {
        for (name, acct) in &layer.accounts {
            let kind = if acct.mnemonic.is_some() {
                "mnemonic"
            } else if acct.mnemonic_env.is_some() {
                "mnemonic_env"
            } else if acct.wallet.is_some() {
                "wallet"
            } else {
                "(empty)"
            };
            if args.show_resolution {
                table.row([
                    crate::output::style::bold(name),
                    crate::output::style::cyan(kind),
                    crate::output::style::dim(scope),
                ]);
            } else {
                table.row([
                    crate::output::style::bold(name),
                    crate::output::style::cyan(kind),
                ]);
            }
            count += 1;
        }
    }
    if count == 0 {
        crate::output::hint("no accounts configured");
    } else {
        table.print();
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
            if let Some(acct) = layer.accounts.get(&args.name) {
                let mut kv = crate::output::Kv::new().indent(2);
                kv.row("name", crate::output::style::bold(&args.name));
                kv.row("scope", crate::output::style::cyan(scope));
                if let Some(m) = &acct.mnemonic {
                    kv.row("source", "inline mnemonic");
                    kv.row("words", format!("{} word(s)", m.split_whitespace().count()));
                } else if let Some(env) = &acct.mnemonic_env {
                    kv.row(
                        "source",
                        format!("env var {}", crate::output::style::cyan(env)),
                    );
                } else if let Some(ks) = &acct.wallet {
                    kv.row(
                        "source",
                        format!("wallet reference {}", crate::output::style::bold(ks)),
                    );
                } else {
                    kv.row("source", crate::output::style::dim("(empty record)"));
                }
                kv.print();
                return Ok(());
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
    config_edit::unset(&path, &format!("accounts.{}", args.name))?;
    crate::output::esuccess(&format!(
        "removed account {} from {}",
        crate::output::err_style::bold(&args.name),
        crate::output::err_style::path(&path.display().to_string())
    ));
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

fn scopes_for_listing(
    scope: ScopeQuery,
    resolved: &resolver::ResolvedConfig,
) -> Vec<(&'static str, &crate::config::schema::Config)> {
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

fn locate_keystore(name: &str) -> Result<(Scope, std::path::PathBuf, KeystoreFile)> {
    for scope in [Scope::Project, Scope::User] {
        // Project scope errors when no project root exists; skip the
        // error and fall through to user scope.
        let Ok(path) = paths::keystore_path(scope, name) else {
            continue;
        };
        if path.exists() {
            let file =
                ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading wallet: {e}"))?;
            return Ok((scope, path, file));
        }
    }
    Err(anyhow::anyhow!(
        "wallet {name} not found in project or user scope"
    ))
}

// Snapshot persistence is wired into chain::sync_wallet so every
// command that already syncs (balance, transfer, deploy, contract
// call, …) automatically loads the prior snapshot at startup and
// writes back a fresh one after sync. Dedicated `wallet save` /
// `wallet load` subcommands would just re-run the same sync + a
// no-op print, so we don't ship them. Drop the snapshot via
// `rm <project>/.moonproof/private-state.redb` (deletes the whole
// store) or the future `wallet reset` command.

// ===================================================================
// Wallet sync — drain indexer + persist a snapshot
// ===================================================================

async fn sync_wallet_cmd(args: WalletSyncArgs, no_keychain: bool) -> Result<()> {
    use crate::config::resolver::resolve;
    use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};
    use moonproof_contracts::providers::{WalletStore, WalletStoreConfig};
    use moonproof_wallet::WalletSnapshot;

    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network,
        wallet,
        node,
    };

    let private_state_cfg = cfg.merged.private_state.clone();
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| wallet_private_state::default_account_id(&session));
    let db_path = wallet_private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
        &account_id,
    );
    let password = wallet_private_state::session_password(&session)?;
    let store = WalletStore::open(WalletStoreConfig {
        db_path: db_path.clone(),
        account_id: account_id.clone(),
        password,
    })
    .map_err(|e| anyhow::anyhow!("open WalletStore: {e}"))?;

    let prior = store
        .load()
        .await
        .map_err(|e| anyhow::anyhow!("load prior snapshot: {e}"))?;
    let had_prior_snapshot = prior.is_some();

    // Restore the prior facade so every iteration resumes from the
    // checkpoint instead of replaying from genesis; `--watch` then
    // carries the freshly-synced facade across ticks, so each tick
    // folds only new events.
    let mut carried = restore_prior_facade(&session, prior).await;

    let mut first_iteration = true;
    loop {
        let synced = match chain::sync_wallet_resumable(&session, carried.clone()).await {
            Ok(s) => s,
            Err(e) if carried.is_some() => {
                eprintln!("note: resumable sync failed ({e}); replaying from genesis");
                chain::sync_wallet_resumable(&session, None).await?
            }
            Err(e) => return Err(e),
        };
        carried = Some(synced.clone());
        let snapshot =
            WalletSnapshot::capture(&synced).with_context(|| "capturing wallet snapshot")?;
        let written = store
            .save(&snapshot)
            .await
            .map_err(|e| anyhow::anyhow!("save snapshot: {e}"))?;

        let report_prior = had_prior_snapshot || !first_iteration;
        first_iteration = false;
        let json = crate::output::is_json(false);
        print_sync_report(
            json,
            &session,
            &unlocked.file.name,
            &db_path,
            written,
            report_prior,
            &synced,
        );
        if !args.watch {
            break;
        }
        if !json {
            println!(
                "--- next sync in {}s (Ctrl-C to stop) ---",
                args.interval.as_secs()
            );
        }
        tokio::time::sleep(args.interval).await;
    }
    Ok(())
}

async fn restore_prior_facade(
    session: &crate::wallet::chain::WalletSession,
    prior: Option<moonproof_wallet::WalletSnapshot>,
) -> Option<crate::wallet::chain::FacadeState> {
    match prior {
        Some(snap) => {
            let zswap = session.wallet.zswap_secret_keys();
            let dust_sk = session.wallet.dust_secret_key();
            match moonproof_wallet::fetch_chain_parameters(&session.network.indexer_http).await {
                Ok(params) => match snap.restore(&zswap, &dust_sk, params.ledger_parameters.dust) {
                    Ok(facade) => Some(facade),
                    Err(e) => {
                        eprintln!("note: prior snapshot unusable ({e}); syncing from genesis");
                        None
                    }
                },
                Err(e) => {
                    eprintln!(
                        "note: chain parameters unavailable for snapshot restore ({e}); \
                         syncing from genesis"
                    );
                    None
                }
            }
        }
        None => None,
    }
}

fn print_sync_report(
    json: bool,
    session: &crate::wallet::chain::WalletSession,
    wallet_name: &str,
    db_path: &std::path::Path,
    written: usize,
    report_prior: bool,
    synced: &crate::wallet::chain::FacadeState,
) {
    let progress = synced.progress();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "network": session.network.name,
                "wallet": wallet_name,
                "snapshot_path": db_path.display().to_string(),
                "snapshot_size_bytes": written,
                "had_prior_snapshot": report_prior,
                "shielded": {
                    "applied_index": progress.shielded.applied_index,
                    "highest_index": progress.shielded.highest_index,
                    "is_connected": progress.shielded.is_connected,
                },
                "unshielded": {
                    "applied_index": progress.unshielded.applied_index,
                    "highest_index": progress.unshielded.highest_index,
                    "available": synced.unshielded.available_len(),
                    "pending": synced.unshielded.pending_len(),
                },
                "dust": {
                    "applied_index": progress.dust.applied_index,
                    "highest_index": progress.dust.highest_index,
                    "pending_len": synced.dust.pending_len(),
                },
                "is_synced": progress.is_strictly_complete(),
            })
        );
    } else {
        use crate::output::{self, style};
        output::banner(
            &format!("Wallet Sync: {wallet_name}"),
            Some(&session.network.name),
        );
        let mut kv = output::Kv::new().indent(2);
        kv.row(
            "snapshot",
            format!(
                "{} {}",
                style::path(&db_path.display().to_string()),
                style::dim(&format!(
                    "({written} bytes, prior={})",
                    if report_prior { "yes" } else { "no" }
                ))
            ),
        );
        kv.row(
            "shielded",
            format!(
                "applied={} highest={} ({})",
                progress.shielded.applied_index,
                progress.shielded.highest_index,
                if progress.shielded.is_connected {
                    style::green("connected")
                } else {
                    style::yellow("disconnected")
                }
            ),
        );
        kv.row(
            "unshielded",
            format!(
                "applied={} highest={} {}",
                progress.unshielded.applied_index,
                progress.unshielded.highest_index,
                style::dim(&format!(
                    "(available={} pending={})",
                    synced.unshielded.available_len(),
                    synced.unshielded.pending_len()
                ))
            ),
        );
        kv.row(
            "dust",
            format!(
                "applied={} highest={} {}",
                progress.dust.applied_index,
                progress.dust.highest_index,
                style::dim(&format!("(pending={})", synced.dust.pending_len()))
            ),
        );
        kv.row(
            "synced",
            if progress.is_strictly_complete() {
                style::tag_ok("YES")
            } else {
                style::tag_warn("GAPS")
            },
        );
        kv.print();
    }
}

// ===================================================================
// wallet pending / history — read-only inspection of the disk stores
// ===================================================================

async fn pending_cmd(args: WalletPendingArgs, no_keychain: bool) -> Result<()> {
    use crate::config::resolver::resolve;
    use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};
    use moonproof_contracts::providers::{
        DiskPendingTransactionsConfig, DiskPendingTransactionsStorage,
    };
    use moonproof_wallet::pending_tx::PendingTransactionsStorage;

    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let _ = unlocked; // silence unused if printing path/name

    // Reading the local disk store needs only wallet-derived identity
    // and password — no node connection.
    let private_state_cfg = cfg.merged.private_state.clone();
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| {
            moonproof_contracts::providers::wallet_disk::default_account_id_for(&wallet, &network)
        });
    let db_path = wallet_private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
        &account_id,
    );
    let password = moonproof_contracts::providers::wallet_disk::derive_password_for(&wallet)
        .map_err(|e| anyhow::anyhow!("derive disk-store password: {e}"))?;

    let store = DiskPendingTransactionsStorage::open(DiskPendingTransactionsConfig {
        db_path: db_path.clone(),
        account_id,
        password,
    })
    .map_err(|e| anyhow::anyhow!("open pending-tx store: {e}"))?;

    let entries = if args.only_pending {
        store
            .get_pending()
            .await
            .map_err(|e| anyhow::anyhow!("get_pending: {e}"))?
    } else {
        store
            .get_all()
            .await
            .map_err(|e| anyhow::anyhow!("get_all: {e}"))?
    };

    if crate::output::is_json(false) {
        crate::output::print_json(&entries)?;
        return Ok(());
    }
    if entries.is_empty() {
        crate::output::hint(&format!("no pending-tx entries at {}", db_path.display()));
        return Ok(());
    }
    let mut table = crate::output::Table::new(&["tx_hash", "status", "submitted_at_ms", "ttl"])
        .align_right(&[2, 3])
        .with_rule();
    for e in entries {
        let status = match e.result.as_ref().map(|r| r.status) {
            None => crate::output::style::tag_warn("PENDING"),
            Some(s) => crate::output::style::cyan(&format!("{s:?}")),
        };
        let ttl = e.ttl_secs.map_or_else(|| "-".to_owned(), |t| t.to_string());
        table.row([
            crate::output::style::hash(&e.hash),
            status,
            crate::output::style::dim(&e.creation_time_ms.to_string()),
            crate::output::style::dim(&ttl),
        ]);
    }
    table.print();
    Ok(())
}

async fn history_cmd(args: WalletHistoryArgs, no_keychain: bool) -> Result<()> {
    use crate::config::resolver::resolve;
    use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};
    use moonproof_contracts::providers::{
        DiskTransactionHistoryConfig, DiskTransactionHistoryStorage,
    };
    use moonproof_wallet::tx_history::TransactionHistoryStorage;

    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let name = resolve_keystore_name(args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&name, no_keychain)?;
    let network = chain::resolve_network(args.network.as_deref())?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let _ = unlocked;

    // Reading the local disk store needs only wallet-derived identity
    // and password — no node connection.
    let private_state_cfg = cfg.merged.private_state.clone();
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| {
            moonproof_contracts::providers::wallet_disk::default_account_id_for(&wallet, &network)
        });
    let db_path = wallet_private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
        &account_id,
    );
    let password = moonproof_contracts::providers::wallet_disk::derive_password_for(&wallet)
        .map_err(|e| anyhow::anyhow!("derive disk-store password: {e}"))?;

    let store = DiskTransactionHistoryStorage::open(DiskTransactionHistoryConfig {
        db_path: db_path.clone(),
        account_id,
        password,
    })
    .map_err(|e| anyhow::anyhow!("open tx-history store: {e}"))?;
    let entries = store
        .get_all()
        .await
        .map_err(|e| anyhow::anyhow!("get_all: {e}"))?;
    if crate::output::is_json(false) {
        crate::output::print_json(&entries)?;
        return Ok(());
    }
    if entries.is_empty() {
        crate::output::hint(&format!("no tx-history entries at {}", db_path.display()));
        return Ok(());
    }
    let mut table = crate::output::Table::new(&["tx_hash", "status", "timestamp_ms", "fees"])
        .align_right(&[2, 3])
        .with_rule();
    for e in entries {
        let ts = e
            .timestamp_ms
            .map_or_else(|| "-".to_owned(), |t| t.to_string());
        let fees = e.fees.map_or_else(|| "-".to_owned(), |f| f.to_string());
        let status_s = format!("{:?}", e.status);
        let styled_status = if status_s.to_ascii_lowercase().contains("fail") {
            crate::output::style::red(&status_s)
        } else {
            crate::output::style::green(&status_s)
        };
        table.row([
            crate::output::style::hash(&e.hash),
            styled_status,
            crate::output::style::dim(&ts),
            crate::output::style::amount(&fees),
        ]);
    }
    table.print();
    Ok(())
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
