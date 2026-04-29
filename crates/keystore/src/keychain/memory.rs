//! In-memory keychain bridge for unit tests and `--no-keychain`
//! callers. Behaves like a real backend (TTL expiry + AAD-fingerprint
//! invalidation) but never touches an OS secret store.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;

use super::{account_name, deserialize_envelope, serialize_envelope, CachedUnlock, KeychainBridge};
use crate::Result;

#[derive(Default)]
pub struct MemoryBridge {
    inner: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemoryBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Test-only inspection: number of entries currently stored.
    pub fn len(&self) -> usize {
        self.inner.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().is_empty()
    }
}

impl KeychainBridge for MemoryBridge {
    fn store(&self, project_hash: &str, name: &str, unlock: &CachedUnlock) -> Result<()> {
        let key = account_name(project_hash, name);
        let bytes = serialize_envelope(unlock)?;
        self.inner.lock().insert(key, bytes);
        Ok(())
    }

    fn retrieve(
        &self,
        project_hash: &str,
        name: &str,
        aad_fingerprint_hex: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<CachedUnlock>> {
        let key = account_name(project_hash, name);
        let Some(bytes) = self.inner.lock().get(&key).cloned() else {
            return Ok(None);
        };
        let unlock = deserialize_envelope(&bytes)?;
        if unlock.is_expired(now) {
            self.inner.lock().remove(&key);
            return Ok(None);
        }
        if !unlock.matches_fingerprint(aad_fingerprint_hex) {
            self.inner.lock().remove(&key);
            return Ok(None);
        }
        Ok(Some(unlock))
    }

    fn delete(&self, project_hash: &str, name: &str) -> Result<()> {
        let key = account_name(project_hash, name);
        self.inner.lock().remove(&key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::fingerprint_aad;
    use chrono::Duration;

    fn fixture(now: DateTime<Utc>, ttl: u64, fp: &str) -> CachedUnlock {
        CachedUnlock {
            secret: vec![0x42; 64],
            created_at: now,
            ttl_seconds: ttl,
            aad_fingerprint_hex: fingerprint_aad(fp),
        }
    }

    #[test]
    fn store_then_retrieve_round_trips_secret() {
        let bridge = MemoryBridge::new();
        let now = Utc::now();
        let u = fixture(now, 3600, "aad1");
        bridge.store("proj", "dev", &u).unwrap();
        let got = bridge
            .retrieve("proj", "dev", &fingerprint_aad("aad1"), now)
            .unwrap();
        assert!(got.is_some());
        assert_eq!(got.unwrap().secret, u.secret);
    }

    #[test]
    fn retrieve_unknown_returns_none() {
        let bridge = MemoryBridge::new();
        let got = bridge
            .retrieve("proj", "missing", &fingerprint_aad("x"), Utc::now())
            .unwrap();
        assert!(got.is_none());
    }

    #[test]
    fn expired_entries_are_evicted_and_not_returned() {
        let bridge = MemoryBridge::new();
        let now = Utc::now();
        bridge
            .store("proj", "dev", &fixture(now, 60, "aad1"))
            .unwrap();
        let later = now + Duration::seconds(120);
        let got = bridge
            .retrieve("proj", "dev", &fingerprint_aad("aad1"), later)
            .unwrap();
        assert!(got.is_none());
        // Side effect: the expired entry was deleted.
        assert!(bridge.is_empty());
    }

    #[test]
    fn fingerprint_mismatch_evicts_entry() {
        let bridge = MemoryBridge::new();
        let now = Utc::now();
        bridge
            .store("proj", "dev", &fixture(now, 3600, "aad1"))
            .unwrap();
        let got = bridge
            .retrieve("proj", "dev", &fingerprint_aad("different"), now)
            .unwrap();
        assert!(got.is_none());
        assert!(bridge.is_empty());
    }

    #[test]
    fn delete_is_idempotent() {
        let bridge = MemoryBridge::new();
        bridge.delete("proj", "missing").unwrap();
        let now = Utc::now();
        bridge
            .store("proj", "dev", &fixture(now, 60, "aad1"))
            .unwrap();
        bridge.delete("proj", "dev").unwrap();
        bridge.delete("proj", "dev").unwrap();
        assert!(bridge.is_empty());
    }

    #[test]
    fn project_hash_isolates_same_keystore_name() {
        let bridge = MemoryBridge::new();
        let now = Utc::now();
        let a = fixture(now, 60, "aad-a");
        let b = fixture(now, 60, "aad-b");
        bridge.store("projA", "dev", &a).unwrap();
        bridge.store("projB", "dev", &b).unwrap();
        let from_a = bridge
            .retrieve("projA", "dev", &fingerprint_aad("aad-a"), now)
            .unwrap()
            .unwrap();
        let from_b = bridge
            .retrieve("projB", "dev", &fingerprint_aad("aad-b"), now)
            .unwrap()
            .unwrap();
        assert_eq!(from_a.secret, a.secret);
        assert_eq!(from_b.secret, b.secret);
    }
}
