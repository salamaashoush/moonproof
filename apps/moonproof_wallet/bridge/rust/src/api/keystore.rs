//! Keystore + mnemonic surface of the Moonproof Flutter SDK.
//!
//! Thin facade over `moonproof-keystore` (on-disk envelope + KDF +
//! AES-GCM) and `moonproof-wallet` (seed → addresses derivation). All
//! mnemonic / seed / address logic stays in the core crates; the
//! bridge composes existing primitives so CLI and SDK never duplicate.

use std::path::{Path, PathBuf};

use flutter_rust_bridge::frb;
use moonproof_keystore::{format as ks_format, seed as ks_seed};
use moonproof_wallet::abstractions::NetworkId;

/// Generate a fresh BIP39 mnemonic phrase. `words` must be one of
/// 12 / 15 / 18 / 21 / 24.
#[frb]
pub fn generate_mnemonic(words: u8) -> anyhow::Result<String> {
    let mut rng = rand::rngs::OsRng;
    let (phrase, _seed) =
        ks_seed::generate(&mut rng, usize::from(words)).map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(phrase)
}

/// Validate a BIP39 phrase against the English wordlist + checksum.
#[frb(sync)]
pub fn validate_mnemonic(phrase: String) -> bool {
    ks_seed::seed_from_mnemonic(&phrase).is_ok()
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

// ===========================================================================
// Keystore CRUD
// ===========================================================================

/// Host-friendly summary of a keystore. Mirrors the data callers need
/// for list / show flows without exposing the encrypted blob, KDF
/// params, or any raw bytes. Built from
/// [`moonproof_keystore::format::KeystoreFile`].
#[derive(Debug, Clone)]
pub struct KeystoreSummary {
    pub name: String,
    pub created_at_iso: String,
    /// `"encrypted_seed"` or `"hardware_ref"`.
    pub kind: String,
    pub network: Option<String>,
    pub night_address: Option<String>,
    pub shielded_address: Option<String>,
    pub dust_address: Option<String>,
    pub coin_pk_hex: Option<String>,
    pub enc_pk_hex: Option<String>,
    /// Absolute path of the on-disk file.
    pub path: String,
}

/// Create a new encrypted-seed keystore. Generates the BIP39 seed
/// from `mnemonic`, derives addresses for `network`, seals the seed
/// under `password` (Argon2id + AES-256-GCM), and writes it to
/// `<data_dir>/<name>.json` atomically.
///
/// `data_dir` is created if missing. Pass `None` to use the platform
/// default (`<config-dir>/moonproof/keystores`).
///
/// Returns the same summary `keystore_list` would return for the
/// freshly written file.
#[frb]
pub fn keystore_create(
    name: String,
    password: String,
    mnemonic: String,
    network: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    // Take ownership of the FFI copy so it's wiped on return.
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_data_dir(data_dir)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| anyhow::anyhow!("creating keystore dir {}: {e}", dir.display()))?;

    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    if path.exists() {
        anyhow::bail!(
            "keystore `{name}` already exists at {}; pick a different name or delete first",
            path.display()
        );
    }

    let net = NetworkId::from_label(&network);
    let seed_secret = ks_seed::seed_from_mnemonic(&mnemonic)
        .map_err(|e| anyhow::anyhow!("parsing mnemonic: {e}"))?;
    let addresses = seed_secret.expose(|b| moonproof_wallet::derive_addresses(&b.0, &net))?;

    let mut rng = rand::rngs::OsRng;
    let created_at = chrono::Utc::now();
    let file = ks_format::build_encrypted_seed(
        &mut rng,
        password.as_bytes(),
        &name,
        created_at,
        &seed_secret,
        Some(addresses),
    )
    .map_err(|e| anyhow::anyhow!("sealing keystore: {e}"))?;

    ks_format::write_atomic(&path, &file)
        .map_err(|e| anyhow::anyhow!("writing {}: {e}", path.display()))?;

    Ok(summary_from_file(&file, &path))
}

/// List every keystore present in `data_dir`. Files that fail to
/// parse are skipped silently — callers who need stricter handling
/// should walk the directory themselves.
///
/// Pass `None` for `data_dir` to use the platform default.
#[frb]
pub fn keystore_list(data_dir: Option<String>) -> anyhow::Result<Vec<KeystoreSummary>> {
    let dir = resolve_data_dir(data_dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in
        std::fs::read_dir(&dir).map_err(|e| anyhow::anyhow!("reading {}: {e}", dir.display()))?
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        match ks_format::read(&path) {
            Ok(file) => out.push(summary_from_file(&file, &path)),
            Err(_) => continue,
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Read a single keystore by name. Useful for refreshing UI after
/// `keystore_create` / `keystore_change_password`.
#[frb]
pub fn keystore_read(name: String, data_dir: Option<String>) -> anyhow::Result<KeystoreSummary> {
    let dir = resolve_data_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    Ok(summary_from_file(&file, &path))
}

/// Verify `password` decrypts the keystore. Returns `true` on
/// success. Used by lock screens that don't need the seed itself —
/// session-mounting that hands out a usable signing handle is a
/// separate API (added when the wallet session bridge lands).
#[frb]
pub fn keystore_verify_password(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<bool> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_data_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    match ks_format::unlock_encrypted_seed(&file, password.as_bytes()) {
        Ok(_) => Ok(true),
        Err(moonproof_keystore::Error::Decrypt) => Ok(false),
        Err(e) => Err(anyhow::anyhow!("{e}")),
    }
}

/// Re-encrypt an existing keystore under a new password. Atomically
/// replaces the on-disk file via the same temp-rename dance
/// `keystore_create` uses.
#[frb]
pub fn keystore_change_password(
    name: String,
    old_password: String,
    new_password: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    let old_password = zeroize::Zeroizing::new(old_password);
    let new_password = zeroize::Zeroizing::new(new_password);
    let dir = resolve_data_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;

    let seed = ks_format::unlock_encrypted_seed(&file, old_password.as_bytes())
        .map_err(|e| anyhow::anyhow!("unlocking: {e}"))?;

    let addresses = match &file.body {
        ks_format::KeystoreBody::EncryptedSeed(b) => b.addresses.clone(),
        ks_format::KeystoreBody::HardwareRef(_) => {
            anyhow::bail!("change_password not applicable to hardware-ref keystores");
        }
    };

    let mut rng = rand::rngs::OsRng;
    let new_file = ks_format::build_encrypted_seed(
        &mut rng,
        new_password.as_bytes(),
        &file.name,
        file.created_at,
        &seed,
        addresses,
    )
    .map_err(|e| anyhow::anyhow!("re-sealing: {e}"))?;

    ks_format::write_atomic(&path, &new_file)
        .map_err(|e| anyhow::anyhow!("writing {}: {e}", path.display()))?;
    Ok(summary_from_file(&new_file, &path))
}

/// Decrypt the keystore and return the raw 64-byte BIP39 seed as a
/// hex string. **Disclosure path**: anyone holding this hex value
/// can reconstruct every derived key, so the UI must gate it behind
/// a fresh password prompt + a "tap to reveal" gesture.
///
/// Note: keystores store the *seed* (the PBKDF2 output of the
/// mnemonic) rather than the mnemonic phrase itself — the
/// derivation is one-way, so the original 24-word phrase cannot be
/// recovered from a created keystore. Hex seed is the recovery
/// primitive available post-creation; users who want a recoverable
/// phrase must capture it at create time.
#[frb]
pub fn keystore_export_seed_hex(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<String> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_data_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let seed = ks_format::unlock_encrypted_seed(&file, password.as_bytes())
        .map_err(|e| anyhow::anyhow!("unlocking: {e}"))?;
    Ok(seed.expose(|b| hex::encode(b.0)))
}

/// Delete a keystore from disk. The file is unlinked; the encrypted
/// blob is not separately wiped (rely on FS-level encryption / disk
/// shred for that).
#[frb]
pub fn keystore_delete(name: String, data_dir: Option<String>) -> anyhow::Result<()> {
    let dir = resolve_data_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::remove_file(&path).map_err(|e| anyhow::anyhow!("removing {}: {e}", path.display()))?;
    Ok(())
}

/// Default data directory for keystores when the host doesn't pass
/// one explicitly: `<config-dir>/moonproof/keystores`.
#[frb(sync)]
pub fn default_keystore_dir() -> Option<String> {
    platform_default_keystore_dir().map(|p| p.display().to_string())
}

// ---------------------------------------------------------------------------
// internals — not exposed to Dart
// ---------------------------------------------------------------------------

fn resolve_data_dir(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    crate::api::data_dir::keystores_dir(data_dir)
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default keystore dir on this OS"))
}

fn platform_default_keystore_dir() -> Option<PathBuf> {
    crate::api::data_dir::keystores_dir(None)
}

fn summary_from_file(file: &ks_format::KeystoreFile, path: &Path) -> KeystoreSummary {
    let (kind, addresses, network) = match &file.body {
        ks_format::KeystoreBody::EncryptedSeed(b) => (
            "encrypted_seed",
            b.addresses.as_ref(),
            b.addresses.as_ref().map(|a| a.network.clone()),
        ),
        ks_format::KeystoreBody::HardwareRef(_) => ("hardware_ref", None, None),
    };

    KeystoreSummary {
        name: file.name.clone(),
        created_at_iso: file.created_at.to_rfc3339(),
        kind: kind.to_owned(),
        network,
        night_address: addresses.and_then(|a| a.night_bech32.clone()),
        shielded_address: addresses.and_then(|a| a.shielded_bech32.clone()),
        dust_address: addresses.and_then(|a| a.dust_bech32.clone()),
        coin_pk_hex: addresses.map(|a| a.coin_pk_hex.clone()),
        enc_pk_hex: addresses.map(|a| a.enc_pk_hex.clone()),
        path: path.display().to_string(),
    }
}
