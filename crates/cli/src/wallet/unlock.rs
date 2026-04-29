//! Resolve a keystore name to its 64-byte BIP39 seed.
//!
//! The CLI's day-to-day handlers all share the same unlock dance:
//! locate the keystore on disk (project then user scope), try the OS
//! keychain for a cached unlock that matches the on-disk envelope's
//! AAD fingerprint, and fall back to a password prompt. This module
//! centralises that flow so every handler routes through one path.

use std::path::PathBuf;

use anyhow::{anyhow, Result};
use chrono::Utc;
use moonproof_keystore::format::{self as ks_format, KeystoreBody, KeystoreFile};
use moonproof_keystore::keychain::{self, KeychainBridge};
use moonproof_keystore::seed::{Seed, SeedBuf};
use moonproof_keystore::Secret;

use crate::cli::Scope;
use crate::config::paths as config_paths;
use crate::wallet::{paths, prompt};

/// Outcome of [`unlock_keystore`] — the decrypted seed plus the path
/// it came from (for diagnostics).
pub struct UnlockedKeystore {
    pub seed: Seed,
    pub scope: Scope,
    pub path: PathBuf,
    pub file: KeystoreFile,
    pub from_keychain: bool,
}

/// Locate the keystore named `name` and return its decrypted seed.
///
/// Resolution order:
///   1. Try the OS keychain (unless `no_keychain` is set). A hit
///      with a matching AAD fingerprint is used directly.
///   2. Prompt for the password and decrypt.
pub fn unlock_keystore(name: &str, no_keychain: bool) -> Result<UnlockedKeystore> {
    let (scope, path, file) = locate(name)?;

    if !no_keychain {
        if let Some(seed) = try_keychain(name, &file)? {
            return Ok(UnlockedKeystore {
                seed,
                scope,
                path,
                file,
                from_keychain: true,
            });
        }
    }

    let password = prompt::read_password(&format!("Password for keystore '{name}'"))?;
    let seed = ks_format::unlock_encrypted_seed(&file, &password)
        .map_err(|e| anyhow!("unlocking keystore {name}: {e}"))?;
    Ok(UnlockedKeystore {
        seed,
        scope,
        path,
        file,
        from_keychain: false,
    })
}

/// Walk project + user scopes for a keystore matching `name`.
pub fn locate(name: &str) -> Result<(Scope, PathBuf, KeystoreFile)> {
    for scope in [Scope::Project, Scope::User] {
        let Ok(path) = paths::keystore_path(scope, name) else {
            continue;
        };
        if path.exists() {
            let file = ks_format::read(&path)
                .map_err(|e| anyhow!("reading keystore {}: {e}", path.display()))?;
            return Ok((scope, path, file));
        }
    }
    Err(anyhow!(
        "keystore {name} not found in project or user scope"
    ))
}

/// Attempt to retrieve a cached unlock from the OS keychain. Returns
/// `Ok(Some(_))` only on a fingerprint-matched, unexpired entry.
fn try_keychain(name: &str, file: &KeystoreFile) -> Result<Option<Seed>> {
    let bridge = match keychain::OsBridge::new() {
        Ok(b) => b,
        Err(e) => {
            tracing::debug!(error = %e, "OS keychain not available; falling back to prompt");
            return Ok(None);
        }
    };
    let body = match &file.body {
        KeystoreBody::EncryptedSeed(b) => b,
        KeystoreBody::HardwareRef(_) => return Ok(None),
    };
    let fingerprint = keychain::fingerprint_aad(&body.aad_hex);
    let project = active_project_root_hash();
    let cached = bridge
        .retrieve(&project, name, &fingerprint, Utc::now())
        .map_err(|e| anyhow!("reading OS keychain: {e}"))?;
    let Some(unlock) = cached else {
        return Ok(None);
    };
    let bytes: [u8; 64] =
        unlock.secret.as_slice().try_into().map_err(|_| {
            anyhow!("cached unlock for {name} is the wrong length (expected 64 bytes)")
        })?;
    Ok(Some(Secret::new(SeedBuf(bytes))))
}

/// Scope-aware project-root hash used as the keychain account
/// namespace; matches what `wallet new` / `unlock` write.
pub fn active_project_root_hash() -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let root = config_paths::walk_project_root(&cwd)
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("_"));
    keychain::project_hash(&root)
}

/// Borrowed view over a [`UnlockedKeystore`]'s seed bytes. Avoids
/// re-deriving the wallet (which the caller's session does anyway)
/// while still offering a clean closure interface.
pub fn with_seed_bytes<R>(unlocked: &UnlockedKeystore, f: impl FnOnce(&[u8]) -> R) -> R {
    unlocked.seed.expose(|s| f(&s.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_errors_when_name_is_unknown() {
        let r = locate("definitely-not-a-real-keystore-name-x9z9");
        assert!(r.is_err());
    }
}
