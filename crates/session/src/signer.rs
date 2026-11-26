//! A wallet signing on a network, shared by every host in a process: the
//! console, test runners and language bindings.
//!
//! Two things are process-wide here. An unlocked keystore is kept per
//! network and wallet, so a wallet is unlocked once however many sessions
//! sign with it. And each signer takes turns: a transaction is built from
//! the coins its signer last synced, so two built at once spend the same
//! coins and one is rejected.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anyhow::{anyhow, Context as _, Result};
use moonproof_wallet::Wallet;

use crate::wallet::chain::{self, FacadeState, NetworkConfig, WalletSession};
use crate::wallet::unlock::{self, UnlockedKeystore};

/// A keystore unlocked in this process and the wallet derived from it.
pub type Unlocked = (Arc<UnlockedKeystore>, Wallet);

static UNLOCKED: LazyLock<tokio::sync::Mutex<HashMap<String, Unlocked>>> = LazyLock::new(Default::default);

static TURNS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);

/// Wallet `wallet_name` on `network`, unlocked once per process: a second
/// caller waits for the first unlock and shares it. The unlock may prompt
/// for the password.
///
/// # Errors
///
/// When the keystore is missing, the password is wrong, or the wallet
/// does not derive.
pub async fn unlock_once(network: &NetworkConfig, wallet_name: &str) -> Result<Unlocked> {
    let mut unlocked = UNLOCKED.lock().await;
    let key = format!("{}/{wallet_name}", network.name);
    if let Some(found) = unlocked.get(&key) {
        return Ok(found.clone());
    }
    // The unlock may prompt on the terminal, and both it and the key
    // derivation are CPU-bound, so neither runs on the event loop.
    let derive_net = network.clone();
    let name = wallet_name.to_owned();
    let fresh = tokio::task::spawn_blocking(move || -> Result<Unlocked> {
        let keystore = unlock::unlock_keystore(&name, false).with_context(|| format!("unlocking wallet `{name}`"))?;
        let wallet = unlock::with_seed_bytes(&keystore, |seed| chain::derive_wallet(seed, &derive_net))
            .context("deriving wallet from seed")?;
        Ok((Arc::new(keystore), wallet))
    })
    .await
    .context("keystore unlock task")??;
    unlocked.insert(key, fresh.clone());
    Ok(fresh)
}

async fn turn(signer: String) -> tokio::sync::OwnedMutexGuard<()> {
    let lock = Arc::clone(TURNS.lock().unwrap_or_else(PoisonError::into_inner).entry(signer).or_default());
    lock.lock_owned().await
}

/// Wallet `wallet_name`'s turn to build and submit a transaction on
/// `network`, held until the returned guard drops.
pub async fn signing_turn(network: &str, wallet_name: &str) -> tokio::sync::OwnedMutexGuard<()> {
    turn(format!("{network}/{wallet_name}")).await
}

/// The genesis wallet's turn on `network`, for a faucet transfer out of it.
pub async fn genesis_turn(network: &str) -> tokio::sync::OwnedMutexGuard<()> {
    turn(format!("{network}/genesis")).await
}

/// What a transaction is built against: the chain's time, the network,
/// and how to pay its fees in Dust.
#[derive(Clone)]
pub struct SubmitContext {
    pub current_time: moonproof_ledger::base_crypto::time::Timestamp,
    pub network_id: String,
    pub fee_balancing: moonproof_contracts::FeeBalancingConfig,
}

/// The context to build a transaction from `session`'s wallet as `synced`
/// last saw it.
#[must_use]
pub fn submit_context(session: &WalletSession, synced: &FacadeState) -> SubmitContext {
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    SubmitContext {
        current_time: block_ts,
        network_id: session.network.network_id.to_string(),
        fee_balancing: moonproof_contracts::FeeBalancingConfig::from_synced(
            synced,
            session.wallet.dust_secret_key(),
            ttl,
        ),
    }
}

/// A wallet signing on one network: the connected session and the sync
/// its next transaction is built from.
pub struct Signer {
    wallet_name: String,
    keystore: Arc<UnlockedKeystore>,
    session: Arc<WalletSession>,
    synced: tokio::sync::Mutex<Option<FacadeState>>,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer")
            .field("network", &self.session.network.name)
            .field("wallet", &self.wallet_name)
            .finish_non_exhaustive()
    }
}

impl Signer {
    /// Wallet `wallet_name` on `network`: unlocked (once per process) and
    /// connected to the network's node.
    ///
    /// # Errors
    ///
    /// When the wallet does not unlock or the node does not answer.
    pub async fn connect(network: NetworkConfig, wallet_name: &str) -> Result<Self> {
        let (keystore, wallet) = unlock_once(&network, wallet_name).await?;
        let node = chain::connect_node(&network).await.context("connecting to node")?;
        Ok(Self {
            wallet_name: wallet_name.to_owned(),
            keystore,
            session: Arc::new(WalletSession { network, wallet, node }),
            synced: tokio::sync::Mutex::new(None),
        })
    }

    #[must_use]
    pub fn wallet_name(&self) -> &str {
        &self.wallet_name
    }

    #[must_use]
    pub fn network(&self) -> &NetworkConfig {
        &self.session.network
    }

    #[must_use]
    pub fn session(&self) -> &Arc<WalletSession> {
        &self.session
    }

    #[must_use]
    pub fn keystore(&self) -> &Arc<UnlockedKeystore> {
        &self.keystore
    }

    /// The wallet as the indexer has it now.
    ///
    /// # Errors
    ///
    /// When the indexer does not answer.
    pub async fn sync(&self) -> Result<FacadeState> {
        let synced = chain::sync_wallet(&self.session).await.context("syncing wallet against indexer")?;
        *self.synced.lock().await = Some(synced.clone());
        Ok(synced)
    }

    /// The last sync, syncing first when there is none.
    ///
    /// # Errors
    ///
    /// When a sync is needed and the indexer does not answer.
    pub async fn synced(&self) -> Result<FacadeState> {
        if let Some(synced) = self.synced.lock().await.clone() {
            return Ok(synced);
        }
        self.sync().await
    }

    /// Drop the cached sync: a submission spent coins it still lists.
    pub async fn forget_sync(&self) {
        *self.synced.lock().await = None;
    }

    /// This wallet's turn to build and submit a transaction.
    pub async fn turn(&self) -> tokio::sync::OwnedMutexGuard<()> {
        signing_turn(&self.session.network.name, &self.wallet_name).await
    }

    /// The context for this wallet's next transaction, from a fresh sync.
    ///
    /// # Errors
    ///
    /// When the indexer does not answer.
    pub async fn submit_context(&self) -> Result<SubmitContext> {
        let synced = self.sync().await?;
        Ok(submit_context(&self.session, &synced))
    }

    /// The configured network `name`, or the project's default network.
    ///
    /// # Errors
    ///
    /// When no such network is configured.
    pub fn resolve_network(name: Option<&str>) -> Result<NetworkConfig> {
        chain::resolve_network(name).map_err(|e| anyhow!("resolving network: {e:#}"))
    }
}
