//! Encrypted keystore CRUD + BIP39 mnemonic helpers shared by the
//! reusable Flutter SDK and the Moonproof reference wallet bridge.

use std::path::{Path, PathBuf};

use flutter_rust_bridge::frb;
use moonproof_keystore::{format as ks_format, seed as ks_seed};
use moonproof_wallet::abstractions::NetworkId;

/// Host-friendly public metadata summary of an on-disk encrypted keystore.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub path: String,
}

/// Generate a fresh BIP39 mnemonic phrase (`words`: 12, 15, 18, 21, or 24).
#[frb]
pub fn generate_mnemonic(words: u8) -> anyhow::Result<String> {
    let mut rng = rand::rngs::OsRng;
    let (phrase, _seed) =
        ks_seed::generate(&mut rng, usize::from(words)).map_err(|err| anyhow::anyhow!("{err}"))?;
    Ok(phrase)
}

/// Validate a BIP39 mnemonic phrase against the English wordlist + checksum.
#[frb(sync)]
pub fn validate_mnemonic(phrase: String) -> bool {
    ks_seed::seed_from_mnemonic(&phrase).is_ok()
}

/// Default platform directory for keystores (`<config-dir>/moonproof/keystores`).
#[frb(sync)]
pub fn default_keystore_dir() -> Option<String> {
    default_keystore_path().map(|p| p.display().to_string())
}

fn default_keystore_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("moonproof").join("keystores"))
}

fn resolve_dir(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    if let Some(dir) = data_dir.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    default_keystore_path()
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default keystore dir on this OS"))
}

/// Create a new encrypted-seed keystore sealed with Argon2id + AES-256-GCM.
#[frb]
pub fn keystore_create(
    name: String,
    password: String,
    mnemonic: String,
    network: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_dir(data_dir)?;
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

/// List every valid keystore in `data_dir` (sorted by name).
#[frb]
pub fn keystore_list(data_dir: Option<String>) -> anyhow::Result<Vec<KeystoreSummary>> {
    let dir = resolve_dir(data_dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in
        std::fs::read_dir(&dir).map_err(|e| anyhow::anyhow!("reading {}: {e}", dir.display()))?
    {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(file) = ks_format::read(&path) {
            out.push(summary_from_file(&file, &path));
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Read public metadata for a single keystore by name.
#[frb]
pub fn keystore_read(name: String, data_dir: Option<String>) -> anyhow::Result<KeystoreSummary> {
    let dir = resolve_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    Ok(summary_from_file(&file, &path))
}

/// Verify `password` decrypts the keystore.
#[frb]
pub fn keystore_verify_password(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<bool> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    match ks_format::unlock_encrypted_seed(&file, password.as_bytes()) {
        Ok(_) => Ok(true),
        Err(moonproof_keystore::Error::Decrypt) => Ok(false),
        Err(e) => Err(anyhow::anyhow!("{e}")),
    }
}

/// Re-encrypt an existing keystore under a new password atomically.
#[frb]
pub fn keystore_change_password(
    name: String,
    old_password: String,
    new_password: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    let old_password = zeroize::Zeroizing::new(old_password);
    let new_password = zeroize::Zeroizing::new(new_password);
    let dir = resolve_dir(data_dir)?;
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

/// Decrypt the keystore and return the raw 64-byte BIP39 seed as hex.
#[frb]
pub fn keystore_export_seed_hex(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<String> {
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let seed = ks_format::unlock_encrypted_seed(&file, password.as_bytes())
        .map_err(|e| anyhow::anyhow!("unlocking: {e}"))?;
    Ok(seed.expose(|b| hex::encode(b.0)))
}

/// Delete a keystore file from disk.
#[frb]
pub fn keystore_delete(name: String, data_dir: Option<String>) -> anyhow::Result<()> {
    let dir = resolve_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &name).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::remove_file(&path).map_err(|e| anyhow::anyhow!("removing {}: {e}", path.display()))?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystore_crud_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dir_str = dir.path().display().to_string();

        let mnemonic = generate_mnemonic(12).expect("generate mnemonic");
        assert!(validate_mnemonic(mnemonic.clone()));
        assert!(!validate_mnemonic("not a valid mnemonic phrase".to_owned()));

        let created = keystore_create(
            "alice".to_owned(),
            "secret-pw-1".to_owned(),
            mnemonic,
            "undeployed".to_owned(),
            Some(dir_str.clone()),
        )
        .expect("create keystore");
        assert_eq!(created.name, "alice");
        assert_eq!(created.kind, "encrypted_seed");
        assert!(created.night_address.is_some());

        let listed = keystore_list(Some(dir_str.clone())).expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "alice");

        assert!(keystore_verify_password(
            "alice".to_owned(),
            "secret-pw-1".to_owned(),
            Some(dir_str.clone())
        )
        .unwrap());
        assert!(!keystore_verify_password(
            "alice".to_owned(),
            "wrong".to_owned(),
            Some(dir_str.clone())
        )
        .unwrap());

        keystore_change_password(
            "alice".to_owned(),
            "secret-pw-1".to_owned(),
            "secret-pw-2".to_owned(),
            Some(dir_str.clone()),
        )
        .expect("change password");
        assert!(keystore_verify_password(
            "alice".to_owned(),
            "secret-pw-2".to_owned(),
            Some(dir_str.clone())
        )
        .unwrap());

        let seed_hex = keystore_export_seed_hex(
            "alice".to_owned(),
            "secret-pw-2".to_owned(),
            Some(dir_str.clone()),
        )
        .expect("export seed");
        assert_eq!(seed_hex.len(), 128);

        keystore_delete("alice".to_owned(), Some(dir_str.clone())).expect("delete");
        assert_eq!(keystore_list(Some(dir_str)).unwrap().len(), 0);
    }
}
