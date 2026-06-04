//! Process-wide override for the wallet's on-disk root.
//!
//! Mobile (Android, iOS) doesn't expose a useful `dirs::config_dir()`
//! — apps must use platform-specific sandboxed paths
//! (`/data/data/<pkg>/files` on Android, the app's
//! `Application Support` directory on iOS). Flutter resolves these
//! via `path_provider` and hands the resolved path here once at
//! boot; every Rust-side default-path resolver in this crate
//! consults [`get_default_data_dir`] first before falling back to
//! `dirs::config_dir()/moonproof/keystores`.
//!
//! Set once. Stable for the process lifetime. Calling
//! [`set_default_data_dir`] more than once overwrites; useful for
//! tests, but production callers should set it from `main.dart`
//! before any keystore op.
//!
//! Layout under the override dir mirrors the desktop layout so a
//! single resolver covers both:
//!
//! ```text
//! <data_dir>/
//!   <name>.json              # encrypted-seed keystores
//!   custom-networks.json
//!   address-book.json
//!   proving-backend.json
//!   dapp-permissions.json
//!   ui-prefs.json
//!   wallet.redb              # disk-backed sub-wallet snapshots
//! ```

use std::path::PathBuf;
use std::sync::RwLock;

use flutter_rust_bridge::frb;

static OVERRIDE: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Install a process-wide root for every default-resolved on-disk
/// path. Idempotent — replaces any previously-installed override.
///
/// Called from `main.dart` after `path_provider`'s
/// `getApplicationSupportDirectory()` resolves; on desktop the
/// caller can omit this and the resolver falls back to
/// `dirs::config_dir()/moonproof/keystores`.
#[frb]
pub fn set_default_data_dir(dir: String) {
    let mut guard = OVERRIDE.write().expect("override poisoned");
    *guard = Some(PathBuf::from(dir));
}

/// Read the installed override, if any. Internal — every resolver
/// in this crate calls this before reaching for the platform
/// default.
#[must_use]
pub(crate) fn get_default_data_dir() -> Option<PathBuf> {
    OVERRIDE.read().ok().and_then(|g| g.clone())
}

/// Resolve the effective data ROOT given the caller's
/// `data_dir: Option<String>` parameter. Caller-supplied value always
/// wins; falls back to the global override; finally the XDG
/// `dirs::config_dir()/moonproof` (`~/.config/moonproof`) — the same
/// per-user root `config.toml` and the CLI wallets live under.
/// Metadata files (address-book, proving-backend, ui-prefs,
/// custom-networks, dapp-permissions) live directly in this root;
/// wallets go in the `wallets/` subdir ([`keystores_dir`]).
pub(crate) fn resolve(data_dir: Option<String>) -> Option<PathBuf> {
    if let Some(s) = data_dir {
        return Some(PathBuf::from(s));
    }
    if let Some(p) = get_default_data_dir() {
        return Some(p);
    }
    dirs::config_dir().map(|p| p.join("moonproof"))
}

/// The wallets subdir under the resolved root — `<root>/wallets`.
/// Matches the CLI's `dirs::config_dir()/moonproof/wallets`, so the
/// CLI and the desktop app share one set of wallets. Older releases
/// used `<root>/keystores`; it is renamed in place on first access so
/// existing wallets keep working.
pub(crate) fn keystores_dir(data_dir: Option<String>) -> Option<PathBuf> {
    let root = resolve(data_dir)?;
    let dir = root.join("wallets");
    let legacy = root.join("keystores");
    // One-time merge of legacy `keystores/` files into `wallets/`
    // (which also holds snapshot redb stores). Non-destructive: skip
    // name conflicts; remove the legacy dir once emptied.
    if legacy.is_dir() {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(entries) = std::fs::read_dir(&legacy) {
            for entry in entries.flatten() {
                let from = entry.path();
                if let Some(name) = from.file_name() {
                    let to = dir.join(name);
                    if !to.exists() {
                        let _ = std::fs::rename(&from, &to);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir(&legacy);
    }
    Some(dir)
}

/// Echo back the currently-active default for diagnostics. Returns
/// `null` only when neither override nor `dirs::config_dir()` is
/// available (extremely rare).
#[frb(sync)]
#[must_use]
pub fn current_default_data_dir() -> Option<String> {
    resolve(None).map(|p| p.display().to_string())
}
