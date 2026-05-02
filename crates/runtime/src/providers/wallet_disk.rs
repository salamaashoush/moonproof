//! Shared helpers for opening the wallet's per-account redb stores
//! ([`super::DiskPendingTransactionsStorage`],
//! [`super::DiskTransactionHistoryStorage`],
//! [`super::wallet_store::WalletStore`]) from an unlocked
//! [`moonproof_wallet::session::WalletSession`].
//!
//! Both the CLI and the Flutter SDK need the same recipe: derive a
//! stable per-wallet password from the signing key, compute a
//! per-(owner, network) account_id, and open the disk artefacts under
//! that scope. Centralising the recipe here keeps the two surfaces
//! byte-compatible — same redb file written by either binary opens
//! cleanly under the other.

use std::sync::Arc;

use anyhow::{bail, Result};
use midnight_serialize::Serializable;
use moonproof_wallet::session::{NetworkConfig, WalletSession};
use moonproof_wallet::testing::FundedTestWallet;
use sha2::{Digest, Sha256};

use super::disk_private_state::PrivateStoragePassword;

/// File name of the per-wallet redb database. Holds wallet snapshot,
/// pending tx, and tx history rows scoped per-account.
pub const WALLET_DB_FILENAME: &str = "wallet.redb";

/// Account id for wallet-side disk stores. Combines the
/// network-independent `owner_bytes` (BIP44-derived ed25519
/// verifying key) with the active network id label so wallet
/// snapshot, tx history, and pending-tx rows live in distinct redb
/// keyspaces per network.
#[must_use]
pub fn default_account_id_for(wallet: &FundedTestWallet, network: &NetworkConfig) -> String {
    format!(
        "{}:{}",
        hex::encode(wallet.owner_bytes()),
        network.network_id,
    )
}

/// Convenience wrapper for callers that already hold a
/// [`WalletSession`]. Equivalent to
/// [`default_account_id_for`]`(&session.wallet, &session.network)`.
#[must_use]
pub fn default_session_account_id(session: &WalletSession) -> String {
    default_account_id_for(&session.wallet, &session.network)
}

/// Derive a stable per-wallet disk password from `wallet`'s signing
/// key. Two unlocks of the same keystore produce the same password —
/// the property the disk store depends on for round-tripping.
///
/// The password tied to the signing key (rather than the user's
/// password) means anyone who steals the redb file still needs the
/// unlocked wallet to read it.
pub fn derive_password_for(wallet: &FundedTestWallet) -> Result<Arc<dyn PrivateStoragePassword>> {
    let mut signing_key_bytes = Vec::new();
    Serializable::serialize(&wallet.signing_key, &mut signing_key_bytes)
        .map_err(|e| anyhow::anyhow!("serialize signing key: {e}"))?;
    if signing_key_bytes.is_empty() {
        bail!("wallet signing key is empty — cannot derive disk-store password");
    }
    let mut hasher = Sha256::new();
    hasher.update(b"moonproof:disk-private-state-v1");
    hasher.update(&signing_key_bytes);
    hasher.update(wallet.owner_bytes());
    let pw = hex::encode(hasher.finalize());
    if pw.len() < 16 {
        bail!("derived disk password has unexpected length");
    }
    Ok(Arc::new(WalletDerivedPassword(pw)))
}

/// Convenience wrapper for callers that already hold a
/// [`WalletSession`]. Equivalent to
/// [`derive_password_for`]`(&session.wallet)`.
pub fn derive_session_password(session: &WalletSession) -> Result<Arc<dyn PrivateStoragePassword>> {
    derive_password_for(&session.wallet)
}

#[derive(Debug, Clone)]
struct WalletDerivedPassword(String);

impl PrivateStoragePassword for WalletDerivedPassword {
    fn password(&self) -> crate::Result<String> {
        Ok(self.0.clone())
    }
}
