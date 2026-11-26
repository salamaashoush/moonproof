//! OS-backed keychain bridge built on `keyring-core` 1.0 with a
//! per-target store crate selected at compile time:
//!
//! - macOS:   `apple-native-keyring-store`   (Security.framework)
//! - Linux:   `dbus-secret-service-keyring-store` (D-Bus Secret Service)
//! - Windows: `windows-native-keyring-store` (Credential Store)
//!
//! `OsBridge::new` installs the platform store as `keyring-core`'s
//! default store on first call, then every subsequent operation
//! routes through `keyring_core::Entry`.

use std::sync::Once;

use chrono::{DateTime, Utc};
use keyring_core::{Entry, Error as KeyringError};

use super::{
    account_name, deserialize_envelope, serialize_envelope, CachedUnlock, KeychainBridge,
    SERVICE_NAME,
};
use crate::{Error, Result};

/// Real OS keychain bridge. Constructed once and reused for the
/// lifetime of the CLI invocation.
pub struct OsBridge;

static INSTALL_DEFAULT_STORE: Once = Once::new();
// `Error` doesn't implement Clone (it carries upstream errors via
// `#[from]`), so the cached failure mode is a string we can clone
// across the second-and-later callers of `install_default_store`.
static INSTALL_RESULT: parking_lot::Mutex<Option<std::result::Result<(), String>>> =
    parking_lot::Mutex::new(None);

fn install_default_store() -> Result<()> {
    INSTALL_DEFAULT_STORE.call_once(|| {
        let result = install_platform_store().map_err(|e| e.to_string());
        *INSTALL_RESULT.lock() = Some(result);
    });
    let snapshot = INSTALL_RESULT.lock().clone();
    match snapshot {
        Some(Ok(())) => Ok(()),
        Some(Err(msg)) => Err(Error::Keychain(msg)),
        None => Err(Error::Keychain("default store init never ran".to_owned())),
    }
}

#[cfg(target_os = "macos")]
fn install_platform_store() -> Result<()> {
    use apple_native_keyring_store::keychain::Store;
    let cfg = std::collections::HashMap::<&str, &str>::new();
    let store = Store::new_with_configuration(&cfg).map_err(|e| map_keyring_err(&e))?;
    keyring_core::set_default_store(store);
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn install_platform_store() -> Result<()> {
    use dbus_secret_service_keyring_store::Store;
    let cfg = std::collections::HashMap::<&str, &str>::new();
    let store = Store::new_with_configuration(&cfg).map_err(|e| map_keyring_err(&e))?;
    keyring_core::set_default_store(store);
    Ok(())
}

#[cfg(target_os = "windows")]
fn install_platform_store() -> Result<()> {
    use windows_native_keyring_store::Store;
    let cfg = std::collections::HashMap::<&str, &str>::new();
    let store = Store::new_with_configuration(&cfg).map_err(|e| map_keyring_err(&e))?;
    keyring_core::set_default_store(store);
    Ok(())
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "windows",
)))]
fn install_platform_store() -> Result<()> {
    Err(Error::Keychain(
        "no OS keychain backend compiled in for this target".to_owned(),
    ))
}

fn map_keyring_err(e: &KeyringError) -> Error {
    Error::Keychain(e.to_string())
}

impl OsBridge {
    /// Create a new OS-backed bridge. Installs the platform-default
    /// `keyring-core` store on first call (idempotent).
    pub fn new() -> Result<Self> {
        install_default_store()?;
        Ok(Self)
    }

    fn entry(project_hash: &str, name: &str) -> Result<Entry> {
        let user = account_name(project_hash, name);
        Entry::new(SERVICE_NAME, &user).map_err(|e| map_keyring_err(&e))
    }
}

impl KeychainBridge for OsBridge {
    fn store(&self, project_hash: &str, name: &str, unlock: &CachedUnlock) -> Result<()> {
        let entry = Self::entry(project_hash, name)?;
        let bytes = serialize_envelope(unlock)?;
        entry.set_secret(&bytes).map_err(|e| map_keyring_err(&e))
    }

    fn retrieve(
        &self,
        project_hash: &str,
        name: &str,
        aad_fingerprint_hex: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<CachedUnlock>> {
        let entry = Self::entry(project_hash, name)?;
        let bytes = match entry.get_secret() {
            Ok(b) => b,
            Err(KeyringError::NoEntry) => return Ok(None),
            Err(e) => return Err(map_keyring_err(&e)),
        };
        let unlock = deserialize_envelope(&bytes)?;
        if unlock.is_expired(now) {
            // Best-effort cleanup — don't surface a failed delete; the
            // read still produced a valid (but stale) item, and the
            // next call will simply observe + delete it again.
            let _ = entry.delete_credential();
            return Ok(None);
        }
        if !unlock.matches_fingerprint(aad_fingerprint_hex) {
            let _ = entry.delete_credential();
            return Ok(None);
        }
        Ok(Some(unlock))
    }

    fn delete(&self, project_hash: &str, name: &str) -> Result<()> {
        let entry = Self::entry(project_hash, name)?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring_err(&e)),
        }
    }
}
