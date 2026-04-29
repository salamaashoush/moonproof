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
use moonproof_keystore::seed;
use moonproof_wallet::abstractions::NetworkId;
use rand::rngs::OsRng;

use crate::cli::{
    PubkeyFormat, Scope, ScopeQuery, TableJson, WalletAccountArgs, WalletAddressArgs, WalletArgs,
    WalletBalanceArgs, WalletCommand, WalletDeleteArgs, WalletExportPubkeysArgs, WalletImportArgs,
    WalletListArgs, WalletLockArgs, WalletNewArgs, WalletRegisterDustArgs, WalletRenameArgs,
    WalletShowArgs, WalletTransferArgs, WalletUnlockArgs,
};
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
            "Mnemonic was not displayed. Re-run with --show-mnemonic, or use \
             `moonproof keystore export-mnemonic {}` later (after typed-confirmation prompt).",
            args.name
        );
    }
    if args.cache_in_keychain {
        eprintln!(
            "warning: --cache-in-keychain is not yet wired in this build; the keystore was \
             written but no OS keychain entry was created"
        );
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

// ---------------------------------------------------------------- not-yet-wired stubs

fn import(_args: &WalletImportArgs) -> Result<()> {
    bail_not_wired("wallet import")
}

fn rename(_args: &WalletRenameArgs) -> Result<()> {
    bail_not_wired("wallet rename")
}

fn delete(_args: &WalletDeleteArgs) -> Result<()> {
    bail_not_wired("wallet delete")
}

fn unlock(_args: &WalletUnlockArgs) -> Result<()> {
    bail_not_wired("wallet unlock")
}

fn lock(_args: &WalletLockArgs) -> Result<()> {
    bail_not_wired("wallet lock")
}

fn address(_args: &WalletAddressArgs) -> Result<()> {
    bail_not_wired("wallet address")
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

fn account(_args: WalletAccountArgs) -> Result<()> {
    bail_not_wired("wallet account")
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

/// Locate a keystore by name, preferring project scope over user.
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
