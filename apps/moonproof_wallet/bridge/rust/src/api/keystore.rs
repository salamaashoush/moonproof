//! Keystore + mnemonic surface of the Moonproof reference wallet bridge.
//!
//! Layered on top of `moonproof_flutter_sdk::api::keystore` so the
//! reference wallet and public Flutter SDK share one canonical
//! implementation while preserving the wallet's data-dir overrides and
//! existing `flutter_rust_bridge` wire signatures.

use std::path::PathBuf;

use flutter_rust_bridge::frb;
use moonproof_flutter_sdk::api::keystore as sdk_ks;

/// Generate a fresh BIP39 mnemonic phrase. `words` must be one of
/// 12 / 15 / 18 / 21 / 24.
#[frb]
pub fn generate_mnemonic(words: u8) -> anyhow::Result<String> {
    sdk_ks::generate_mnemonic(words)
}

/// Validate a BIP39 phrase against the English wordlist + checksum.
#[frb(sync)]
pub fn validate_mnemonic(phrase: String) -> bool {
    sdk_ks::validate_mnemonic(phrase)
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
/// params, or any raw bytes.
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

impl From<sdk_ks::KeystoreSummary> for KeystoreSummary {
    fn from(s: sdk_ks::KeystoreSummary) -> Self {
        Self {
            name: s.name,
            created_at_iso: s.created_at_iso,
            kind: s.kind,
            network: s.network,
            night_address: s.night_address,
            shielded_address: s.shielded_address,
            dust_address: s.dust_address,
            coin_pk_hex: s.coin_pk_hex,
            enc_pk_hex: s.enc_pk_hex,
            path: s.path,
        }
    }
}

/// Create a new encrypted-seed keystore.
#[frb]
pub fn keystore_create(
    name: String,
    password: String,
    mnemonic: String,
    network: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_create(name, password, mnemonic, network, Some(dir)).map(Into::into)
}

/// List every keystore present in `data_dir`.
#[frb]
pub fn keystore_list(data_dir: Option<String>) -> anyhow::Result<Vec<KeystoreSummary>> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_list(Some(dir)).map(|v| v.into_iter().map(Into::into).collect())
}

/// Read a single keystore by name.
#[frb]
pub fn keystore_read(name: String, data_dir: Option<String>) -> anyhow::Result<KeystoreSummary> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_read(name, Some(dir)).map(Into::into)
}

/// Verify `password` decrypts the keystore.
#[frb]
pub fn keystore_verify_password(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<bool> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_verify_password(name, password, Some(dir))
}

/// Re-encrypt an existing keystore under a new password atomically.
#[frb]
pub fn keystore_change_password(
    name: String,
    old_password: String,
    new_password: String,
    data_dir: Option<String>,
) -> anyhow::Result<KeystoreSummary> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_change_password(name, old_password, new_password, Some(dir)).map(Into::into)
}

/// Decrypt the keystore and return the raw 64-byte BIP39 seed as hex.
#[frb]
pub fn keystore_export_seed_hex(
    name: String,
    password: String,
    data_dir: Option<String>,
) -> anyhow::Result<String> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_export_seed_hex(name, password, Some(dir))
}

/// Delete a keystore from disk.
#[frb]
pub fn keystore_delete(name: String, data_dir: Option<String>) -> anyhow::Result<()> {
    let dir = resolve_data_dir(data_dir)?.display().to_string();
    sdk_ks::keystore_delete(name, Some(dir))
}

/// Default data directory for keystores when the host doesn't pass one explicitly.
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
