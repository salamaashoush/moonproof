//! `moonproof keystore` subcommand handlers.
//!
//! Format-specific operations on existing keystores: change-password,
//! migrate KDF parameters, export raw seed / BIP39 mnemonic, verify
//! on-disk integrity, print the file path. All operations require
//! the keystore to already exist locally; high-level wallet flows
//! (create, import, send) live under `moonproof wallet`.

use anyhow::Result;
use moonproof_keystore::format::{self as ks_format, KeystoreBody};
use moonproof_keystore::{kdf, migrate};
use rand::rngs::OsRng;

use crate::cli::{KeystoreArgs, KeystoreCommand, KeystoreConfirmArgs, KeystoreNameArgs};
use crate::wallet::{paths as wallet_paths, prompt};

pub fn run(args: KeystoreArgs) -> Result<()> {
    match args.command {
        KeystoreCommand::ChangePassword(a) => change_password(&a),
        KeystoreCommand::Migrate(a) => migrate_kdf(&a),
        KeystoreCommand::ExportSeed(a) => export_seed(&a),
        KeystoreCommand::Verify(a) => verify(&a),
        KeystoreCommand::Path(a) => path(&a),
    }
}

fn change_password(args: &KeystoreNameArgs) -> Result<()> {
    let (_scope, path, file) =
        crate::commands::wallet::locate_keystore_for_keystore_cmd(&args.name)?;
    let old_pw = prompt::read_password(&format!("Current password for '{}'", args.name))?;
    let new_pw = prompt::read_new_password(&format!("New password for '{}'", args.name))?;
    let mut rng = OsRng;
    let new_file = migrate::change_password(&mut rng, &file, &old_pw, &new_pw)
        .map_err(|e| anyhow::anyhow!("re-encrypting under new password: {e}"))?;
    ks_format::write_atomic(&path, &new_file)
        .map_err(|e| anyhow::anyhow!("writing keystore: {e}"))?;
    println!("password updated for {} ({})", args.name, path.display());
    Ok(())
}

fn migrate_kdf(args: &KeystoreNameArgs) -> Result<()> {
    let (_scope, path, file) =
        crate::commands::wallet::locate_keystore_for_keystore_cmd(&args.name)?;
    let pw = prompt::read_password(&format!("Password for '{}'", args.name))?;
    let mut rng = OsRng;
    let new_params = kdf::Params::default_v1(&mut rng);
    let migrated = migrate::migrate_kdf(&mut rng, &file, &pw, new_params)
        .map_err(|e| anyhow::anyhow!("migrating KDF parameters: {e}"))?;
    ks_format::write_atomic(&path, &migrated)
        .map_err(|e| anyhow::anyhow!("writing keystore: {e}"))?;
    println!(
        "migrated {} to current default KDF parameters ({})",
        args.name,
        path.display()
    );
    Ok(())
}

fn export_seed(args: &KeystoreConfirmArgs) -> Result<()> {
    if !args.confirm {
        anyhow::bail!(
            "exporting raw seed bytes is irreversible disclosure; re-run with --confirm \
             only when you understand the implications"
        );
    }
    let (_scope, _path, file) =
        crate::commands::wallet::locate_keystore_for_keystore_cmd(&args.name)?;
    let pw = prompt::read_password(&format!("Password for '{}'", args.name))?;
    let seed = ks_format::unlock_encrypted_seed(&file, &pw)
        .map_err(|e| anyhow::anyhow!("unlocking keystore: {e}"))?;
    let hex_value = seed.expose(|b| hex::encode(b.0));
    println!("{hex_value}");
    Ok(())
}

fn verify(args: &KeystoreNameArgs) -> Result<()> {
    let (_scope, path, file) =
        crate::commands::wallet::locate_keystore_for_keystore_cmd(&args.name)?;
    ks_format::verify_format(&file).map_err(|e| anyhow::anyhow!("verify failed: {e}"))?;
    if let KeystoreBody::EncryptedSeed(b) = &file.body {
        println!(
            "keystore {} ok: kdf={} cipher={} m_kib={} t={} p={}",
            args.name,
            b.kdf.algorithm,
            b.cipher,
            b.kdf.params.m_kib,
            b.kdf.params.t,
            b.kdf.params.p
        );
    } else {
        println!("keystore {} ok (hardware_ref)", args.name);
    }
    println!("path:    {}", path.display());
    Ok(())
}

fn path(args: &KeystoreNameArgs) -> Result<()> {
    // Don't try to read the file — `keystore path` should work even
    // when the on-disk file is corrupted. Locate by walking the two
    // scope paths.
    for scope in [crate::cli::Scope::Project, crate::cli::Scope::User] {
        let Ok(p) = wallet_paths::keystore_path(scope, &args.name) else {
            continue;
        };
        if p.exists() {
            println!("{}", p.display());
            return Ok(());
        }
    }
    anyhow::bail!("keystore {} not found in project or user scope", args.name)
}

// Re-export the locator from commands::wallet so this handler shares
// the same precedence rules. Keeps the keystore commands as a thin
// surface over the wallet locator without introducing duplication.
//
// (Function lives at `crate::commands::wallet::locate_keystore_for_keystore_cmd`
// because Rust visibility requires us to reach it explicitly.)
