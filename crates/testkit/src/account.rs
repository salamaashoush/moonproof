use std::sync::Arc;

use moonproof_runtime::types::CoinPublicKey;
use moonproof_wallet::{NetworkId, Wallet};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// A named party: the public identity a call is made as.
///
/// A name the project declares under `[dev.accounts.<name>]` uses that
/// account's mnemonic, so `alice` in a test is the same `alice` the CLI
/// funds and deploys with. Any other name derives its keys from the name
/// itself, so it is stable across runs and distinct from every other.
/// External wallets (such as a browser dApp connector) construct an
/// account from their public keys alone via [`Self::from_public`].
#[derive(Clone)]
pub struct Account {
    name: Arc<str>,
    address: Arc<str>,
    user_address: [u8; 32],
    coin_public_key: CoinPublicKey,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("name", &self.name)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Account {
    fn eq(&self, other: &Self) -> bool {
        self.coin_public_key == other.coin_public_key
    }
}

impl Account {
    /// The account `name` resolves to under `config`.
    ///
    /// # Errors
    ///
    /// When the project's mnemonic for `name` is invalid or its
    /// environment variable is unset.
    pub fn named(config: Option<&moonproof_config::Config>, name: &str) -> Result<Self> {
        let declared = config
            .and_then(|c| c.dev.as_ref())
            .and_then(|dev| dev.accounts.get(name));
        let phrase = match declared {
            Some(section) => match (&section.mnemonic, &section.mnemonic_env) {
                (Some(phrase), _) => Some(phrase.clone()),
                (None, Some(var)) => Some(std::env::var(var).map_err(|_| Error::Account {
                    name: name.to_owned(),
                    message: format!("environment variable `{var}` is not set"),
                })?),
                (None, None) => None,
            },
            None => None,
        };
        let wallet =
            match phrase {
                Some(phrase) => {
                    let seed = moonproof_keystore::seed::seed_from_mnemonic(phrase.trim())
                        .map_err(|e| Error::Account {
                            name: name.to_owned(),
                            message: e.to_string(),
                        })?;
                    seed.expose(|s| Wallet::from_seed(&s.0, NetworkId::Undeployed))
                }
                None => Wallet::from_seed(
                    &Sha256::digest(format!("moonproof testkit account {name}")),
                    NetworkId::Undeployed,
                ),
            }
            .map_err(|e| Error::Account {
                name: name.to_owned(),
                message: e.to_string(),
            })?;
        Ok(Self::from_wallet(name, wallet))
    }

    /// The account `name` signing with `wallet`: on a network, a wallet
    /// the host has already unlocked.
    #[must_use]
    pub fn from_wallet(name: &str, wallet: Wallet) -> Self {
        let user_address = wallet.user_address.0 .0;
        let coin_public_key = CoinPublicKey(wallet.zswap_secret_keys().coin_public_key().0 .0);
        Self {
            name: Arc::from(name),
            address: Arc::from(wallet.bech32_address),
            user_address,
            coin_public_key,
        }
    }

    /// An account backed by an external signer (such as a browser dApp
    /// connector) that exposes only its public addresses and keys.
    #[must_use]
    pub fn from_public(
        name: &str,
        address: impl Into<String>,
        user_address: [u8; 32],
        coin_public_key: CoinPublicKey,
    ) -> Self {
        Self {
            name: Arc::from(name),
            address: Arc::from(address.into()),
            user_address,
            coin_public_key,
        }
    }

    /// The account's 32-byte unshielded user address: what a contract
    /// pays with `right(address)` and what holds its balances.
    #[must_use]
    pub fn user_address(&self) -> [u8; 32] {
        self.user_address
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The key a circuit's `ownPublicKey()` returns for this account.
    #[must_use]
    pub fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_public_key
    }

    /// The account's unshielded address, bech32m-encoded.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_derives_the_same_keys_every_time_and_distinct_ones_per_name() {
        let alice = Account::named(None, "alice").unwrap();
        assert_eq!(alice, Account::named(None, "alice").unwrap());
        assert_ne!(alice, Account::named(None, "bob").unwrap());
    }

    #[test]
    fn a_declared_account_uses_the_projects_mnemonic() {
        let mut config = moonproof_config::Config::default();
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        config
            .dev
            .get_or_insert_with(Default::default)
            .accounts
            .insert(
                "alice".into(),
                moonproof_config::AccountSection {
                    mnemonic: Some(phrase.into()),
                    ..Default::default()
                },
            );
        let declared = Account::named(Some(&config), "alice").unwrap();
        let seed = moonproof_keystore::seed::seed_from_mnemonic(phrase).unwrap();
        let wallet = seed
            .expose(|s| Wallet::from_seed(&s.0, NetworkId::Undeployed))
            .unwrap();
        assert_eq!(declared.address(), wallet.bech32_address);
        assert_ne!(declared, Account::named(None, "alice").unwrap());
    }
}
