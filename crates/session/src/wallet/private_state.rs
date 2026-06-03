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

use anyhow::Result;
use moonproof_contracts::providers::wallet_disk;
use moonproof_contracts::providers::{
    DiskPrivateStateConfig, DiskPrivateStateProvider, InMemoryPrivateStateProvider,
    PrivateStateProvider, PrivateStoragePassword,
};

use moonproof_config::schema::PrivateStateSection;

use crate::wallet::chain::WalletSession;

const DEFAULT_CONTRACT_FILENAME: &str = "private-state.redb";
const DEFAULT_WALLET_FILENAME: &str = wallet_disk::WALLET_DB_FILENAME;
const DEFAULT_SUBDIR: &str = ".moonproof";
/// Directory holding the per-(wallet, network) redb files.
const WALLET_SUBDIR: &str = "wallets";

/// Make an `account_id` (`hex(owner):network`) safe as a filename by
/// replacing every char outside `[A-Za-z0-9_-]` (notably the `:`
/// separator) with `_`. Distinct account ids never collide: the owner
/// hex is unique and contains no `_`.
fn sanitize_account_id(account_id: &str) -> String {
    account_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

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
    let password = wallet_disk::derive_session_password(session)?;
    let provider = DiskPrivateStateProvider::open(DiskPrivateStateConfig {
        db_path: path,
        account_id,
        password,
    })
    .map_err(|e| anyhow::anyhow!("open disk private-state provider: {e}"))?;
    Ok(Arc::new(provider))
}

/// Default `account_id` for an unlocked session. Re-exported from
/// [`wallet_disk::default_session_account_id`] so the CLI keeps its
/// historical name for callers; both surfaces compute the same
/// `<owner_hex>:<network_id>` pair.
#[must_use]
pub fn default_account_id(session: &WalletSession) -> String {
    wallet_disk::default_session_account_id(session)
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

/// Resolve the on-disk redb path for the **wallet** store. Defaults to a
/// per-(wallet, network) file `~/.moonproof/wallets/<account_id>.redb` —
/// NOT cwd-relative and NOT one shared file. redb takes an exclusive
/// cross-process lock on open, so a single shared file would make any two
/// concurrent `moonproof` invocations contend (the loser falls back to a
/// full non-persisted sync). One file per `account_id` (`hex(owner)`:
/// `network`) means distinct wallets/networks never contend; only two
/// concurrent ops on the *same* wallet do, which is a genuine conflict.
/// An explicit `[private_state] path = "…"` override still wins (absolute
/// or project-relative), in which case isolation is the caller's choice.
///
/// Kept distinct from the contract-state file so dApp churn (deploys,
/// circuit calls, contract teardowns) can never corrupt the wallet's
/// own balance / history rows. Mirrors the layer split `midnight-js`
/// (contract state) + `midnight-wallet` (host owns wallet state) ship
/// upstream.
pub fn resolve_wallet_disk_path(
    project_root: &std::path::Path,
    cfg: Option<&PrivateStateSection>,
    account_id: &str,
) -> PathBuf {
    // An explicit path override is honored exactly like the contract
    // store (absolute, or relative to the project root).
    if cfg.and_then(|c| c.path.as_deref()).is_some() {
        return resolve_path(project_root, cfg, DEFAULT_WALLET_FILENAME);
    }
    // Default: per-(wallet, network) file under the stable per-user home,
    // independent of cwd.
    let file = format!("{}.redb", sanitize_account_id(account_id));
    crate::wallet::paths::user_base_dir()
        .map(|d| d.join(WALLET_SUBDIR).join(&file))
        .unwrap_or_else(|_| {
            project_root
                .join(DEFAULT_SUBDIR)
                .join(WALLET_SUBDIR)
                .join(&file)
        })
}

/// Build the wallet-derived password source for a given session. Thin
/// pass-through to [`wallet_disk::derive_session_password`] kept under
/// its CLI-historical name for the existing call sites.
pub fn session_password(session: &WalletSession) -> Result<Arc<dyn PrivateStoragePassword>> {
    wallet_disk::derive_session_password(session)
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
    fn resolve_wallet_path_defaults_to_per_account_file_in_user_home() {
        // Default is a per-(wallet, network) file under the per-user
        // `~/.moonproof/wallets/` home — never under the (cwd-derived)
        // project root — so resume works regardless of cwd and distinct
        // wallets never contend on redb's exclusive file lock.
        let account_id = "abc123:undeployed";
        let p = resolve_wallet_disk_path(Path::new("/tmp/proj"), None, account_id);
        let expected = crate::wallet::paths::user_base_dir()
            .unwrap()
            .join("wallets")
            .join("abc123_undeployed.redb");
        assert_eq!(p, expected);
        assert!(!p.starts_with("/tmp/proj"));
    }

    #[test]
    fn sanitize_account_id_replaces_separator() {
        assert_eq!(sanitize_account_id("deadbeef:testnet"), "deadbeef_testnet");
        assert_eq!(sanitize_account_id("ab-cd_12"), "ab-cd_12");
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
        let wallet = resolve_wallet_disk_path(Path::new("/tmp/proj"), Some(&cfg), "acct:net");
        assert_eq!(
            contract,
            PathBuf::from("/tmp/proj/custom-dir/private-state.redb")
        );
        // An explicit override wins and is shared (per-account isolation
        // becomes the caller's responsibility).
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
