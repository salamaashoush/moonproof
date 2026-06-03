//! Read-only diagnostics surface — Settings → Diagnostics.
//!
//! No secrets. Returns paths + sizes + version strings the user can
//! show to a support channel without leaking key material.

use std::path::PathBuf;

use flutter_rust_bridge::frb;
use moonproof_contracts::providers::wallet_disk;

/// Snapshot of useful state for the Diagnostics screen. All fields
/// are non-secret — paths, sizes, and version strings.
#[derive(Debug, Clone)]
pub struct Diagnostics {
    /// `CARGO_PKG_VERSION` of the bridge crate. Tracks the SDK
    /// release.
    pub sdk_version: String,
    /// Best-effort git commit short hash baked at build time, when
    /// the build picked one up via `MOONPROOF_GIT_COMMIT`. Empty
    /// otherwise.
    pub git_commit: String,
    /// Build profile: `"debug"` | `"release"`.
    pub build_profile: String,
    /// Resolved keystore directory (`<data_dir>` argument or the
    /// platform default).
    pub keystore_dir: String,
    /// `<keystore_dir>/wallet.redb`. Returns the path even when the
    /// file doesn't exist yet so the UI can render it consistently.
    pub wallet_redb_path: String,
    /// Size of `wallet.redb` in bytes, or `None` when missing /
    /// inaccessible. UI renders as `0` for missing.
    pub wallet_redb_bytes: Option<i64>,
    /// `<keystore_dir>/custom-networks.json`.
    pub custom_networks_path: String,
    pub custom_networks_bytes: Option<i64>,
    /// `<keystore_dir>/address-book.json`.
    pub address_book_path: String,
    pub address_book_bytes: Option<i64>,
    /// `<keystore_dir>/proving-backend.json`.
    pub proving_backend_path: String,
    pub proving_backend_bytes: Option<i64>,
    /// Midnight SRS data dir — where `MidnightDataProvider` caches
    /// downloaded SRS / built-in keys.
    pub midnight_data_dir: String,
    /// Total size of every `*.prover` / `*.verifier` / `*.bzkir`
    /// file under `midnight_data_dir`, when the dir exists.
    pub midnight_data_bytes: Option<i64>,
}

#[frb]
pub fn read_diagnostics(data_dir: Option<String>) -> anyhow::Result<Diagnostics> {
    let dir = crate::api::data_dir::resolve(data_dir.clone())
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default config dir"))?;
    let kdir = crate::api::data_dir::keystores_dir(data_dir)
        .ok_or_else(|| anyhow::anyhow!("could not resolve the keystores dir"))?;

    // Keystores + the sub-wallet snapshot db live in `<root>/keystores`;
    // metadata json lives directly in `<root>`.
    let wallet_redb = kdir.join(wallet_disk::WALLET_DB_FILENAME);
    let custom_networks = dir.join("custom-networks.json");
    let address_book = dir.join("address-book.json");
    let proving_backend = dir.join("proving-backend.json");

    let midnight_dir = std::env::var("MIDNIGHT_DATA_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".midnight")))
        .unwrap_or_else(|| PathBuf::from(".midnight"));

    Ok(Diagnostics {
        sdk_version: env!("CARGO_PKG_VERSION").to_owned(),
        git_commit: option_env!("MOONPROOF_GIT_COMMIT").unwrap_or("").to_owned(),
        build_profile: if cfg!(debug_assertions) { "debug" } else { "release" }.to_owned(),
        keystore_dir: kdir.display().to_string(),
        wallet_redb_bytes: file_size(&wallet_redb),
        wallet_redb_path: wallet_redb.display().to_string(),
        custom_networks_bytes: file_size(&custom_networks),
        custom_networks_path: custom_networks.display().to_string(),
        address_book_bytes: file_size(&address_book),
        address_book_path: address_book.display().to_string(),
        proving_backend_bytes: file_size(&proving_backend),
        proving_backend_path: proving_backend.display().to_string(),
        midnight_data_bytes: dir_size(&midnight_dir),
        midnight_data_dir: midnight_dir.display().to_string(),
    })
}

fn file_size(p: &std::path::Path) -> Option<i64> {
    std::fs::metadata(p).ok().map(|m| m.len() as i64)
}

/// Sum of file sizes under `root`, capped to two recursion levels so
/// we don't burn time walking the entire SRS tree (each k value sits
/// under its own subdir).
fn dir_size(root: &std::path::Path) -> Option<i64> {
    if !root.exists() {
        return None;
    }
    let mut total: i64 = 0;
    walk(root, 0, 3, &mut total).ok()?;
    Some(total)
}

fn walk(p: &std::path::Path, depth: u8, max_depth: u8, total: &mut i64) -> std::io::Result<()> {
    if depth > max_depth {
        return Ok(());
    }
    let meta = std::fs::metadata(p)?;
    if meta.is_file() {
        *total += meta.len() as i64;
        return Ok(());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(p)? {
        let entry = entry?;
        walk(&entry.path(), depth + 1, max_depth, total)?;
    }
    Ok(())
}
