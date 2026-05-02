//! Helpers that build a [`PrivateStateProvider`] for the CLI commands
//! (`deploy`, `contract read`, …) from the resolved
//! `[private_state]` config block plus the unlocked wallet session.
//!
//! Two outcomes:
//!
//! - Section absent or `disabled = true` → in-memory provider. No disk
//!   I/O, no persistence; matches the legacy default for one-shot
//!   scripts and CI.
//! - Section present (or default disk-on path) → redb-backed
//!   [`DiskPrivateStateProvider`] under
//!   `<project>/.moonproof/private-state.redb` with the wallet's
//!   `owner_bytes` hex as the account id.
//!
//! The encryption key is derived from the wallet's signing-key bytes,
//! not from the user's password. Rationale: by the time we open the
//! disk store the keystore has already been unlocked, so the secret
//! material is in memory anyway. Tying the encryption key to the
//! signing key gives us a per-wallet password "for free" — copy the
//! redb file off the machine and you still need the wallet to read it.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Result};
use midnight_serialize::Serializable;
use moonproof_runtime::providers::{
    DiskPrivateStateConfig, DiskPrivateStateProvider, InMemoryPrivateStateProvider,
    PrivateStateProvider, PrivateStoragePassword,
};
use sha2::{Digest, Sha256};

use crate::config::schema::PrivateStateSection;
use crate::wallet::chain::WalletSession;

const DEFAULT_CONTRACT_FILENAME: &str = "private-state.redb";
const DEFAULT_WALLET_FILENAME: &str = "wallet.redb";
const DEFAULT_SUBDIR: &str = ".moonproof";

/// Build a [`PrivateStateProvider`] for `session` according to `cfg`.
/// Returns the provider as `Arc<dyn PrivateStateProvider>` so call
/// sites can shove it directly into [`moonproof_runtime::ErasedProviders`].
pub fn build(
    project_root: &std::path::Path,
    cfg: Option<&PrivateStateSection>,
    session: &WalletSession,
) -> Result<Arc<dyn PrivateStateProvider>> {
    if cfg.and_then(|c| c.disabled).unwrap_or(false) {
        return Ok(Arc::new(InMemoryPrivateStateProvider::new()));
    }
    let path = resolve_contract_disk_path(project_root, cfg);
    let account_id = cfg
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| default_account_id(session));
    let password = derive_password_from_session(session)?;
    let provider = DiskPrivateStateProvider::open(DiskPrivateStateConfig {
        db_path: path,
        account_id,
        password: Arc::new(password),
    })
    .map_err(|e| anyhow::anyhow!("open disk private-state provider: {e}"))?;
    Ok(Arc::new(provider))
}

/// Default `account_id` for an unlocked session. Combines the
/// network-independent `owner_bytes` (BIP44-derived ed25519
/// verifying key, identical across every network the same seed
/// targets) with the active network's id label, so wallet snapshot,
/// tx history, and pending-tx rows live in distinct redb keyspaces
/// per network — no cross-network state bleed when the user
/// switches between testnet and preprod.
///
/// Matches the Lace-style "one wallet, per-network state" pattern.
#[must_use]
pub fn default_account_id(session: &WalletSession) -> String {
    format!(
        "{}:{}",
        hex::encode(session.wallet.owner_bytes()),
        session.network.network_id,
    )
}

/// Resolve the on-disk redb path for the **contract** private-state
/// provider — `<project>/.moonproof/private-state.redb` by default,
/// or the absolute / project-relative override from
/// `[private_state] path = "..."`.
///
/// Holds **only** `private_states` + `signing_keys` — contract-layer
/// state matching `@midnight-ntwrk/midnight-js-level-private-state-provider`.
/// Wallet-layer artefacts (snapshot, tx history, pending tx) live in
/// the sibling file produced by [`resolve_wallet_disk_path`].
pub fn resolve_contract_disk_path(
    project_root: &std::path::Path,
    cfg: Option<&PrivateStateSection>,
) -> PathBuf {
    resolve_path(project_root, cfg, DEFAULT_CONTRACT_FILENAME)
}

/// Resolve the on-disk redb path for the **wallet** store —
/// `<project>/.moonproof/wallet.redb` by default. Holds
/// `wallet_snapshots`, `pending_tx`, and `tx_history`.
///
/// Kept distinct from the contract-state file so dApp churn (deploys,
/// circuit calls, contract teardowns) can never corrupt the wallet's
/// own balance / history rows. Mirrors the layer split `midnight-js`
/// (contract state) + `midnight-wallet` (host owns wallet state) ship
/// upstream.
pub fn resolve_wallet_disk_path(
    project_root: &std::path::Path,
    cfg: Option<&PrivateStateSection>,
) -> PathBuf {
    resolve_path(project_root, cfg, DEFAULT_WALLET_FILENAME)
}

/// Build the wallet-derived password source for a given session. Same
/// derivation as the one used by [`build`], exposed so non-`build`
/// callers (wallet save/load, future GUI integration) get the same
/// stable per-wallet password.
pub fn session_password(
    session: &WalletSession,
) -> Result<Arc<dyn PrivateStoragePassword>> {
    let pw = derive_password_from_session(session)?;
    Ok(Arc::new(pw))
}

fn resolve_path(
    project_root: &std::path::Path,
    cfg: Option<&PrivateStateSection>,
    default_filename: &str,
) -> PathBuf {
    if let Some(path) = cfg.and_then(|c| c.path.as_deref()) {
        let raw = PathBuf::from(path);
        if raw.is_absolute() {
            // If the override points at a directory, append the
            // default filename so wallet vs contract paths still
            // diverge under `[private_state] path = "..."`.
            if raw.extension().is_none() {
                return raw.join(default_filename);
            }
            return raw;
        }
        let joined = project_root.join(&raw);
        if raw.extension().is_none() {
            return joined.join(default_filename);
        }
        return joined;
    }
    project_root.join(DEFAULT_SUBDIR).join(default_filename)
}

/// Wallet-derived password source. Stable across runs as long as the
/// wallet's signing-key material is stable, so a freshly-restored
/// wallet (same seed, same network) produces the same password and
/// can re-open an existing redb file.
#[derive(Debug, Clone)]
struct WalletDerivedPassword(String);

impl PrivateStoragePassword for WalletDerivedPassword {
    fn password(&self) -> moonproof_runtime::Result<String> {
        Ok(self.0.clone())
    }
}

fn derive_password_from_session(session: &WalletSession) -> Result<WalletDerivedPassword> {
    let mut signing_key_bytes = Vec::new();
    Serializable::serialize(&session.wallet.signing_key, &mut signing_key_bytes)
        .map_err(|e| anyhow::anyhow!("serialize signing key: {e}"))?;
    if signing_key_bytes.is_empty() {
        bail!("session signing key is empty — cannot derive disk-store password");
    }
    let mut hasher = Sha256::new();
    hasher.update(b"moonproof:disk-private-state-v1");
    hasher.update(&signing_key_bytes);
    let owner = session.wallet.owner_bytes();
    hasher.update(owner);
    let digest = hasher.finalize();
    let pw = hex::encode(digest);
    if pw.len() < 16 {
        bail!("derived disk password has unexpected length");
    }
    Ok(WalletDerivedPassword(pw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn resolve_contract_path_uses_default_when_section_absent() {
        let p = resolve_contract_disk_path(Path::new("/tmp/proj"), None);
        assert_eq!(p, PathBuf::from("/tmp/proj/.moonproof/private-state.redb"));
    }

    #[test]
    fn resolve_wallet_path_uses_default_when_section_absent() {
        let p = resolve_wallet_disk_path(Path::new("/tmp/proj"), None);
        assert_eq!(p, PathBuf::from("/tmp/proj/.moonproof/wallet.redb"));
    }

    #[test]
    fn resolve_contract_path_respects_relative_override() {
        let cfg = PrivateStateSection {
            path: Some("foo/bar.redb".to_owned()),
            disabled: None,
            account_id: None,
        };
        let p = resolve_contract_disk_path(Path::new("/tmp/proj"), Some(&cfg));
        assert_eq!(p, PathBuf::from("/tmp/proj/foo/bar.redb"));
    }

    #[test]
    fn resolve_wallet_path_uses_dir_override_with_default_filename() {
        // When `[private_state] path` points at a *directory* (no
        // extension), the wallet + contract paths still diverge by
        // appending their respective default filenames.
        let cfg = PrivateStateSection {
            path: Some("custom-dir".to_owned()),
            disabled: None,
            account_id: None,
        };
        let contract = resolve_contract_disk_path(Path::new("/tmp/proj"), Some(&cfg));
        let wallet = resolve_wallet_disk_path(Path::new("/tmp/proj"), Some(&cfg));
        assert_eq!(contract, PathBuf::from("/tmp/proj/custom-dir/private-state.redb"));
        assert_eq!(wallet, PathBuf::from("/tmp/proj/custom-dir/wallet.redb"));
    }

    #[test]
    fn resolve_contract_path_respects_absolute_override() {
        let cfg = PrivateStateSection {
            path: Some("/var/data/store.redb".to_owned()),
            disabled: None,
            account_id: None,
        };
        let p = resolve_contract_disk_path(Path::new("/tmp/proj"), Some(&cfg));
        assert_eq!(p, PathBuf::from("/var/data/store.redb"));
    }
}
