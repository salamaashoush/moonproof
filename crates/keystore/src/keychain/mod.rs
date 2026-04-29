//! OS keychain bridge for cached keystore unlocks.
//!
//! After the user unlocks a keystore (decrypts the AES-256-GCM
//! envelope under the password-derived Argon2id key), the resulting
//! 64-byte seed can optionally be cached in the user's OS secret
//! store so subsequent commands don't re-prompt within a TTL window.
//!
//! Cached items carry metadata (`created_at`, `ttl_seconds`,
//! `aad_fingerprint_hex`) inside a versioned JSON envelope. The AAD
//! fingerprint is a SHA-256 of the source keystore's metadata; if
//! the on-disk keystore changes (e.g. password rotated, KDF migrated,
//! file renamed), the cached unlock is invalidated automatically by a
//! mismatch on next read.
//!
//! Backends are selected at compile time via target-cfg deps and
//! installed as `keyring-core`'s default store on first use:
//! - macOS:   `apple-native-keyring-store`   (Security.framework)
//! - Linux:   `dbus-secret-service-keyring-store` (D-Bus Secret Service)
//! - Windows: `windows-native-keyring-store` (Credential Store)
//!
//! A [`MemoryBridge`] is also provided unconditionally for unit tests
//! and `--no-keychain` callers.

mod memory;
mod os;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

pub use memory::MemoryBridge;
pub use os::OsBridge;

/// Service identifier passed to every backend.
pub const SERVICE_NAME: &str = "org.moonproof.cli";

/// Bytes stored in the keychain item plus the metadata that
/// invalidates them when the underlying keystore changes.
#[derive(Debug, Clone)]
pub struct CachedUnlock {
    pub secret: Vec<u8>,
    pub created_at: DateTime<Utc>,
    pub ttl_seconds: u64,
    pub aad_fingerprint_hex: String,
}

impl CachedUnlock {
    /// Returns true when the item has passed its TTL window.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        let elapsed = (now - self.created_at).num_seconds();
        if elapsed < 0 {
            return false;
        }
        let elapsed_u: u64 = u64::try_from(elapsed).unwrap_or(u64::MAX);
        elapsed_u >= self.ttl_seconds
    }

    /// Returns true when the supplied AAD fingerprint matches what
    /// was stored — i.e. the keystore on disk is the same one this
    /// cache entry was made for.
    pub fn matches_fingerprint(&self, aad_fingerprint_hex: &str) -> bool {
        // Lower-case lexicographic compare; both sides are produced by
        // hex::encode() which is already lowercase.
        self.aad_fingerprint_hex == aad_fingerprint_hex
    }
}

/// Compute the AAD fingerprint stored alongside a cached unlock. The
/// caller passes the keystore envelope's `aad_hex` field (already a
/// hex-encoded SHA-256). We hash it again so the cached entry doesn't
/// expose the AAD itself to a casual keychain inspector.
pub fn fingerprint_aad(aad_hex: &str) -> String {
    let mut h = Sha256::new();
    h.update(aad_hex.as_bytes());
    hex::encode(h.finalize())
}

/// Keychain backend interface. Implementations forward to the OS
/// secret store. Methods are synchronous — every supported backend
/// blocks the calling thread.
pub trait KeychainBridge: Send + Sync {
    /// Store `unlock` for the keystore identified by
    /// `(project_hash, name)`. Overwrites any previous entry for the
    /// same target.
    fn store(&self, project_hash: &str, name: &str, unlock: &CachedUnlock) -> Result<()>;

    /// Retrieve the cached unlock for `(project_hash, name)` if one
    /// is present and has not expired and matches `aad_fingerprint_hex`.
    /// Stale or expired entries are deleted as a side effect so the
    /// next call doesn't see them again.
    fn retrieve(
        &self,
        project_hash: &str,
        name: &str,
        aad_fingerprint_hex: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<CachedUnlock>>;

    /// Delete the cached unlock for `(project_hash, name)` if present.
    /// Idempotent — returns `Ok(())` whether or not the entry existed.
    fn delete(&self, project_hash: &str, name: &str) -> Result<()>;
}

/// Versioned JSON envelope used as the actual keychain payload. Keeps
/// the on-wire format stable across CLI releases.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEnvelope {
    version: u8,
    secret_hex: String,
    created_at: DateTime<Utc>,
    ttl_seconds: u64,
    aad_fingerprint_hex: String,
}

const STORED_ENVELOPE_VERSION: u8 = 1;

impl StoredEnvelope {
    fn from_unlock(unlock: &CachedUnlock) -> Self {
        Self {
            version: STORED_ENVELOPE_VERSION,
            secret_hex: hex::encode(&unlock.secret),
            created_at: unlock.created_at,
            ttl_seconds: unlock.ttl_seconds,
            aad_fingerprint_hex: unlock.aad_fingerprint_hex.clone(),
        }
    }

    fn into_unlock(self) -> Result<CachedUnlock> {
        if self.version != STORED_ENVELOPE_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        let secret = hex::decode(&self.secret_hex)?;
        Ok(CachedUnlock {
            secret,
            created_at: self.created_at,
            ttl_seconds: self.ttl_seconds,
            aad_fingerprint_hex: self.aad_fingerprint_hex,
        })
    }
}

fn serialize_envelope(unlock: &CachedUnlock) -> Result<Vec<u8>> {
    let env = StoredEnvelope::from_unlock(unlock);
    Ok(serde_json::to_vec(&env)?)
}

fn deserialize_envelope(bytes: &[u8]) -> Result<CachedUnlock> {
    let env: StoredEnvelope = serde_json::from_slice(bytes)?;
    env.into_unlock()
}

/// Compute the project hash used in the keychain account name. Keeps
/// `dev` keystores from two different projects from colliding inside
/// the same OS secret store.
///
/// Uses the absolute project root path; first 8 hex chars of SHA-256
/// is enough to disambiguate any reasonable number of projects per
/// user without bloating the keychain entry's display name.
pub fn project_hash(project_root: &std::path::Path) -> String {
    let mut h = Sha256::new();
    h.update(project_root.as_os_str().as_encoded_bytes());
    let full = hex::encode(h.finalize());
    full[..8].to_owned()
}

/// Build the account name a backend stores under the service. The
/// format is `<project_hash>:<keystore_name>`; the same scheme works
/// across every supported OS keychain.
pub(crate) fn account_name(project_hash: &str, keystore_name: &str) -> String {
    format!("{project_hash}:{keystore_name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn fixture_unlock() -> CachedUnlock {
        CachedUnlock {
            secret: vec![0xAA; 64],
            created_at: Utc::now(),
            ttl_seconds: 3600,
            aad_fingerprint_hex: fingerprint_aad("00ff"),
        }
    }

    #[test]
    fn fingerprint_is_stable_under_repeat() {
        assert_eq!(fingerprint_aad("00ff"), fingerprint_aad("00ff"));
        assert_ne!(fingerprint_aad("00ff"), fingerprint_aad("01ff"));
    }

    #[test]
    fn cached_unlock_expires_after_ttl() {
        let u = fixture_unlock();
        let now = u.created_at + Duration::seconds(3601);
        assert!(u.is_expired(now));
        let still_warm = u.created_at + Duration::seconds(3599);
        assert!(!u.is_expired(still_warm));
    }

    #[test]
    fn cached_unlock_fingerprint_compare() {
        let u = fixture_unlock();
        assert!(u.matches_fingerprint(&fingerprint_aad("00ff")));
        assert!(!u.matches_fingerprint(&fingerprint_aad("01ff")));
    }

    #[test]
    fn envelope_round_trips() {
        let u = fixture_unlock();
        let bytes = serialize_envelope(&u).unwrap();
        let back = deserialize_envelope(&bytes).unwrap();
        assert_eq!(back.secret, u.secret);
        assert_eq!(back.created_at, u.created_at);
        assert_eq!(back.ttl_seconds, u.ttl_seconds);
        assert_eq!(back.aad_fingerprint_hex, u.aad_fingerprint_hex);
    }

    #[test]
    fn envelope_rejects_unsupported_version() {
        let bad = serde_json::json!({
            "version": 99,
            "secret_hex": "00",
            "created_at": Utc::now(),
            "ttl_seconds": 60,
            "aad_fingerprint_hex": "00",
        });
        let bytes = serde_json::to_vec(&bad).unwrap();
        let r = deserialize_envelope(&bytes);
        assert!(matches!(r, Err(Error::UnsupportedVersion(99))));
    }

    #[test]
    fn project_hash_is_deterministic_and_eight_chars() {
        let p = std::path::PathBuf::from("/home/u/projects/counter");
        let h1 = project_hash(&p);
        let h2 = project_hash(&p);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 8);
        let other = project_hash(&std::path::PathBuf::from("/home/u/projects/other"));
        assert_ne!(h1, other);
    }

    #[test]
    fn account_name_combines_hash_and_keystore_name() {
        assert_eq!(account_name("ab12cd34", "dev"), "ab12cd34:dev");
    }
}
