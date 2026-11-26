//! Per-origin allow-lists persisted at `<data_dir>/dapp-permissions.json`.
//!
//! The schema is intentionally tiny: one entry per origin, recording
//! the network the dApp connected against and the read-only methods
//! the user has approved for that origin. Privileged methods
//! (transfer / sign / submit) NEVER persist — they always pop the
//! modal.
//!
//! The store is loaded into memory once at bridge boot and cached
//! behind a tokio Mutex; mutations write through to disk.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::rpc::Method;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginPermissions {
    pub connected_at: String,
    pub network_id: String,
    /// Method names the user has explicitly allowed for this origin.
    /// Stored as the camelCase wire string (`"getUnshieldedBalances"`)
    /// so the file is grep-able.
    #[serde(default)]
    pub allowed: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
struct Store {
    by_origin: BTreeMap<String, OriginPermissions>,
}

/// What [`PermissionStore::check`] returns. The bridge uses the
/// verdict to decide whether to short-circuit, prompt, or refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionVerdict {
    /// Origin has the method allow-listed; serve immediately.
    Allowed,
    /// Origin is connected but hasn't been asked for this method yet
    /// — bridge should prompt and persist the answer.
    NeedsConfirmation,
    /// Origin has not called `connect` yet. Bridge replies with
    /// `ORIGIN_NOT_CONNECTED`.
    NotConnected,
}

#[derive(Clone)]
pub struct PermissionStore {
    inner: Arc<Mutex<Store>>,
    path: PathBuf,
}

impl PermissionStore {
    /// Open or create the store at `path`. Returns the in-memory
    /// view; writes go through atomic-replace on disk.
    pub async fn open(path: PathBuf) -> std::io::Result<Self> {
        let store = match tokio::fs::read(&path).await {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Store::default(),
            Err(err) => return Err(err),
        };
        Ok(Self {
            inner: Arc::new(Mutex::new(store)),
            path,
        })
    }

    /// Verdict for `(origin, method)`. Public methods short-circuit
    /// to `Allowed`; per-call-approval methods short-circuit to
    /// `NeedsConfirmation` (bridge then routes to the approval
    /// queue).
    pub async fn check(&self, origin: &str, method: Method) -> PermissionVerdict {
        if method == Method::Connect {
            // Connect itself always prompts the user the first time.
            let store = self.inner.lock().await;
            return if store.by_origin.contains_key(origin) {
                PermissionVerdict::Allowed
            } else {
                PermissionVerdict::NeedsConfirmation
            };
        }
        if method.is_public() {
            return PermissionVerdict::Allowed;
        }
        if method.requires_per_call_approval() {
            return PermissionVerdict::NeedsConfirmation;
        }
        let store = self.inner.lock().await;
        let Some(entry) = store.by_origin.get(origin) else {
            return PermissionVerdict::NotConnected;
        };
        let key = serde_json::to_string(&method).unwrap_or_default();
        let key = key.trim_matches('"');
        if entry.allowed.contains(key) {
            PermissionVerdict::Allowed
        } else {
            PermissionVerdict::NeedsConfirmation
        }
    }

    /// Persist that the user approved `method` for `origin`. The
    /// origin's `connected_at` / `network_id` are upserted on
    /// `Method::Connect` to ensure the entry exists.
    pub async fn allow(
        &self,
        origin: &str,
        method: Method,
        network_id: &str,
    ) -> std::io::Result<()> {
        let mut store = self.inner.lock().await;
        let entry = store
            .by_origin
            .entry(origin.to_owned())
            .or_insert_with(|| OriginPermissions {
                connected_at: chrono::Utc::now().to_rfc3339(),
                network_id: network_id.to_owned(),
                allowed: BTreeSet::new(),
            });
        // Refresh the network if the user reconnects on a different
        // chain. `connected_at` stays the original — useful for
        // audit / "first seen".
        network_id.clone_into(&mut entry.network_id);
        if method != Method::Connect {
            let key = serde_json::to_string(&method).unwrap_or_default();
            let key = key.trim_matches('"').to_owned();
            entry.allowed.insert(key);
        }
        Self::write_through(&self.path, &store).await
    }

    /// The network `origin` last connected against, `None` when it never
    /// connected.
    pub async fn network_id(&self, origin: &str) -> Option<String> {
        self.inner
            .lock()
            .await
            .by_origin
            .get(origin)
            .map(|entry| entry.network_id.clone())
    }

    /// Drop every permission for `origin`. Used by the Settings
    /// "Connected dApps" tile's revoke button.
    pub async fn revoke_origin(&self, origin: &str) -> std::io::Result<()> {
        let mut store = self.inner.lock().await;
        store.by_origin.remove(origin);
        Self::write_through(&self.path, &store).await
    }

    pub async fn list(&self) -> BTreeMap<String, OriginPermissions> {
        self.inner.lock().await.by_origin.clone()
    }

    async fn write_through(path: &PathBuf, store: &Store) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let bytes = serde_json::to_vec_pretty(store)
            .map_err(std::io::Error::other)?;
        // Atomic replace: write to a tmp sibling, then rename.
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, &bytes).await?;
        tokio::fs::rename(&tmp, path).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path() -> PathBuf {
        let dir = std::env::temp_dir();
        dir.join(format!(
            "moonproof-dapp-perm-{}.json",
            uuid::Uuid::new_v4()
        ))
    }

    #[tokio::test]
    async fn allow_then_check() {
        let path = tmp_path();
        let store = PermissionStore::open(path.clone()).await.unwrap();

        assert_eq!(
            store
                .check("https://x.test", Method::GetUnshieldedAddress)
                .await,
            PermissionVerdict::NotConnected
        );

        store
            .allow("https://x.test", Method::Connect, "undeployed")
            .await
            .unwrap();
        assert_eq!(
            store.check("https://x.test", Method::Connect).await,
            PermissionVerdict::Allowed
        );

        // Read method should still need confirmation until allowed.
        assert_eq!(
            store
                .check("https://x.test", Method::GetUnshieldedAddress)
                .await,
            PermissionVerdict::NeedsConfirmation
        );
        store
            .allow("https://x.test", Method::GetUnshieldedAddress, "undeployed")
            .await
            .unwrap();
        assert_eq!(
            store
                .check("https://x.test", Method::GetUnshieldedAddress)
                .await,
            PermissionVerdict::Allowed
        );

        // Privileged methods always need confirmation.
        store
            .allow("https://x.test", Method::SignData, "undeployed")
            .await
            .unwrap();
        assert_eq!(
            store.check("https://x.test", Method::SignData).await,
            PermissionVerdict::NeedsConfirmation
        );

        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn revoke_clears_origin() {
        let path = tmp_path();
        let store = PermissionStore::open(path.clone()).await.unwrap();
        store
            .allow("https://x.test", Method::Connect, "undeployed")
            .await
            .unwrap();
        store.revoke_origin("https://x.test").await.unwrap();
        assert_eq!(
            store
                .check("https://x.test", Method::GetUnshieldedAddress)
                .await,
            PermissionVerdict::NotConnected
        );
        let _ = tokio::fs::remove_file(&path).await;
    }
}
