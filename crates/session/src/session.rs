//! A session on a network, as a script, the console or a language binding
//! drives it: the network chosen lazily, the wallet unlocked once and
//! signing through a shared [`Signer`], a randomness source a script can
//! seed, and the wallet and transaction operations every host offers.
//!
//! Results are plain `Serialize` values; a binding shows them through
//! `moonproof_runtime_ir::present::to_presented`, so a balance reads the
//! same in every language.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _, Result};
use rand::rngs::{OsRng, StdRng};
use rand::{RngCore, SeedableRng};
use serde::Serialize;

use crate::signer::{self, Signer};
use crate::wallet::chain::{self, NetworkConfig};

/// Where each transaction's randomness comes from.
enum RngMode {
    /// Fresh from the operating system each time.
    Entropy,
    /// Derived from one seed, so a script's transactions are reproducible.
    Seeded(Box<StdRng>),
}

/// A session on a network.
pub struct Session {
    network_name: Option<String>,
    wallet_name: Option<String>,
    state: Mutex<State>,
    /// Serialises connecting, which may prompt for the wallet's password.
    connecting: tokio::sync::Mutex<()>,
    rng: Mutex<RngMode>,
}

#[derive(Default)]
struct State {
    network: Option<NetworkConfig>,
    signer: Option<Arc<Signer>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("network", &self.network_name)
            .field("wallet", &self.wallet_name)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// A session on `network` signing with `wallet`, each resolved when
    /// first needed: the argument, then `MOONPROOF_NETWORK` /
    /// `MOONPROOF_WALLET`, then `[dev] default_network` /
    /// `[wallet] default_wallet`.
    #[must_use]
    pub fn new(network: Option<String>, wallet: Option<String>) -> Self {
        Self {
            network_name: network,
            wallet_name: wallet,
            state: Mutex::new(State::default()),
            connecting: tokio::sync::Mutex::new(()),
            rng: Mutex::new(RngMode::Entropy),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The network the session talks to, resolved once. Mainnet asks for
    /// confirmation first.
    ///
    /// # Errors
    ///
    /// When no network resolves, or mainnet is declined.
    pub fn network(&self) -> Result<NetworkConfig> {
        if let Some(found) = self.state().network.clone() {
            return Ok(found);
        }
        let name = self.network_name.clone().or_else(|| env("MOONPROOF_NETWORK"));
        let network = chain::resolve_network(name.as_deref()).context("resolving network preset")?;
        crate::wallet::confirm::confirm_irreversible_op(&network, "open a session on mainnet")?;
        self.state().network = Some(network.clone());
        Ok(network)
    }

    /// Switch to network `name`; the wallet reconnects on next use.
    ///
    /// # Errors
    ///
    /// When `name` is not configured, or mainnet is declined.
    pub fn use_network(&self, name: &str) -> Result<NetworkConfig> {
        let network = chain::resolve_network(Some(name)).context("resolving network preset")?;
        crate::wallet::confirm::confirm_irreversible_op(&network, "switch the session to mainnet")?;
        let mut state = self.state();
        state.network = Some(network.clone());
        state.signer = None;
        Ok(network)
    }

    /// The wallet the session signs with.
    ///
    /// # Errors
    ///
    /// When none is given, set in the environment, or configured.
    pub fn wallet_name(&self) -> Result<String> {
        self.wallet_name
            .clone()
            .or_else(|| env("MOONPROOF_WALLET"))
            .or_else(|| {
                moonproof_config::resolver::resolve()
                    .ok()
                    .and_then(|cfg| cfg.merged.wallet.and_then(|w| w.default_wallet))
            })
            .ok_or_else(|| {
                anyhow!("no wallet to sign with: pass one, set MOONPROOF_WALLET, or set [wallet] default_wallet")
            })
    }

    /// Unlock the session's wallet now, without connecting, so a later
    /// call needs no password prompt; `false` when no wallet is named or
    /// configured.
    ///
    /// # Errors
    ///
    /// When the keystore is missing or the password is wrong.
    pub async fn unlock(&self) -> Result<bool> {
        let Ok(name) = self.wallet_name() else {
            return Ok(false);
        };
        signer::unlock_keystore_once(&name).await?;
        Ok(true)
    }

    /// The wallet, unlocked (once per process) and connected.
    ///
    /// # Errors
    ///
    /// When the wallet does not unlock or the node does not answer.
    pub async fn signer(&self) -> Result<Arc<Signer>> {
        let _connecting = self.connecting.lock().await;
        if let Some(found) = self.state().signer.clone() {
            return Ok(found);
        }
        let signer = Arc::new(Signer::connect(self.network()?, &self.wallet_name()?).await?);
        self.state().signer = Some(Arc::clone(&signer));
        Ok(signer)
    }

    /// Randomness for one transaction.
    pub fn next_rng(&self) -> StdRng {
        match &mut *self.rng.lock().unwrap_or_else(PoisonError::into_inner) {
            RngMode::Entropy => StdRng::from_entropy(),
            RngMode::Seeded(rng) => StdRng::seed_from_u64(rng.next_u64()),
        }
    }

    /// Derive every transaction's randomness from `seed` from now on.
    pub fn seed_rng(&self, seed: u64) {
        *self.rng.lock().unwrap_or_else(PoisonError::into_inner) = RngMode::Seeded(Box::new(StdRng::seed_from_u64(seed)));
    }

    /// Draw randomness from the operating system again.
    pub fn reset_rng(&self) {
        *self.rng.lock().unwrap_or_else(PoisonError::into_inner) = RngMode::Entropy;
    }

    #[must_use]
    pub fn rng_seeded(&self) -> bool {
        matches!(*self.rng.lock().unwrap_or_else(PoisonError::into_inner), RngMode::Seeded(_))
    }

    /// `n` bytes from the session's randomness.
    #[must_use]
    pub fn rng_bytes(&self, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        match &mut *self.rng.lock().unwrap_or_else(PoisonError::into_inner) {
            RngMode::Entropy => OsRng.fill_bytes(&mut out),
            RngMode::Seeded(rng) => rng.fill_bytes(&mut out),
        }
        out
    }
}

fn env(var: &str) -> Option<String> {
    std::env::var(var).ok().filter(|v| !v.is_empty())
}

/// A network as a session shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    pub name: String,
    pub chain_kind: String,
    pub indexer_http: String,
    pub node_ws: String,
    pub proof_server_url: Option<String>,
}

impl From<&NetworkConfig> for NetworkView {
    fn from(network: &NetworkConfig) -> Self {
        Self {
            name: network.name.clone(),
            chain_kind: network.chain_kind.clone(),
            indexer_http: network.indexer_http.clone(),
            node_ws: network.node_ws.clone(),
            proof_server_url: network.proof_server_url.clone(),
        }
    }
}

/// Every configured network, by name.
///
/// # Errors
///
/// When the configuration does not load.
pub fn networks() -> Result<Vec<ConfiguredNetwork>> {
    let cfg = moonproof_config::resolver::resolve().context("loading config")?;
    Ok(cfg
        .merged
        .networks
        .iter()
        .map(|(name, net)| ConfiguredNetwork {
            name: name.clone(),
            indexer_http: net.indexer_http.clone(),
            node_ws: net.node_ws.clone(),
            proof_server_url: net.proof_server_url.clone(),
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfiguredNetwork {
    pub name: String,
    pub indexer_http: Option<String>,
    pub node_ws: Option<String>,
    pub proof_server_url: Option<String>,
}

/// The signing wallet as an account.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub name: String,
    /// The 32-byte unshielded address, hex-encoded.
    pub user_address: String,
    pub address: String,
    pub coin_public_key: String,
}

/// What a balance holds of one token.
#[derive(Debug, Clone, Serialize)]
pub struct TokenBalance {
    pub available: u128,
    pub pending: u128,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Balance {
    pub address: String,
    pub network: String,
    pub night_available: u128,
    pub night_pending: u128,
    pub dust_available: u128,
    /// Shielded balances by token type, hex-encoded.
    pub shielded: BTreeMap<String, TokenBalance>,
}

/// A shielded coin the wallet holds.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coin {
    pub color: String,
    pub value: u128,
    pub nonce: String,
    pub mt_index: u64,
}

/// Where a submitted transaction stands.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "stage", rename_all_fields = "camelCase")]
pub enum Submission {
    #[serde(rename = "submitted")]
    Submitted { tx_hash: String },
    #[serde(rename = "in-block")]
    InBlock {
        tx_hash: String,
        block_hash: String,
        block_height: u64,
    },
    #[serde(rename = "finalized")]
    Finalized {
        tx_hash: String,
        block_hash: String,
        block_height: u64,
    },
}

impl From<moonproof_node_client::SubmissionEvent> for Submission {
    fn from(event: moonproof_node_client::SubmissionEvent) -> Self {
        use moonproof_node_client::SubmissionEvent as E;
        match event {
            E::Submitted { tx_hash, .. } => Self::Submitted { tx_hash },
            E::InBlock {
                tx_hash,
                block_hash,
                block_height,
                ..
            } => Self::InBlock {
                tx_hash,
                block_hash,
                block_height,
            },
            E::Finalized {
                tx_hash,
                block_hash,
                block_height,
                ..
            } => Self::Finalized {
                tx_hash,
                block_hash,
                block_height,
            },
        }
    }
}

/// A signed message, in the dApp connector's shape.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signed {
    pub data_hex: String,
    pub signature_hex: String,
    pub verifying_key_hex: String,
    pub scheme: String,
}

/// One transaction in the wallet's history.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub hash: String,
    pub status: String,
    pub timestamp_ms: Option<u64>,
    pub fees: Option<u128>,
}

/// What `faucet` sends when no amount is given: 50 000 NIGHT.
pub const DEFAULT_FAUCET_AMOUNT: u128 = 50_000 * 1_000_000;

/// The bytes a message to sign or verify stands for: `text` (UTF-8, the
/// default), `hex`, `base64`, or `file` (a path to read).
///
/// # Errors
///
/// When the message does not decode, or the file does not read.
pub fn message_bytes(message: &str, encoding: Option<&str>) -> Result<Vec<u8>> {
    use moonproof_wallet::signing::DataEncoding;
    match encoding.unwrap_or("text") {
        "text" | "Text" | "utf8" => Ok(message.as_bytes().to_vec()),
        "hex" | "Hex" => DataEncoding::Hex.decode(message).map_err(|e| anyhow!("hex decode: {e}")),
        "base64" | "Base64" => DataEncoding::Base64.decode(message).map_err(|e| anyhow!("base64 decode: {e}")),
        "file" | "File" => std::fs::read(message).with_context(|| format!("reading message file {message}")),
        other => Err(anyhow!("unknown encoding `{other}` (expected text, hex, base64 or file)")),
    }
}

/// Whether `signature_hex` signs `payload` under `verifying_key_hex`.
///
/// # Errors
///
/// When the key or signature does not decode, or `scheme` is unknown.
pub fn verify(payload: &[u8], signature_hex: &str, verifying_key_hex: &str, scheme: Option<&str>) -> Result<bool> {
    moonproof_wallet::signing::verify_data(verifying_key_hex, payload, signature_hex, scheme)
        .map_err(|e| anyhow!("verify: {e}"))
}

impl Session {
    /// The wallet's unshielded address, bech32m-encoded.
    ///
    /// # Errors
    ///
    /// As [`Self::signer`].
    pub async fn address(&self) -> Result<String> {
        Ok(self.signer().await?.session().wallet.bech32_address.clone())
    }

    /// The signing wallet as an account.
    ///
    /// # Errors
    ///
    /// As [`Self::signer`].
    pub async fn account(&self) -> Result<AccountView> {
        let signer = self.signer().await?;
        let wallet = &signer.session().wallet;
        Ok(AccountView {
            name: signer.wallet_name().to_owned(),
            user_address: hex::encode(wallet.user_address.0.0),
            address: wallet.bech32_address.clone(),
            coin_public_key: hex::encode(wallet.zswap_secret_keys().coin_public_key().0.0),
        })
    }

    /// The wallet's balances, from its last sync.
    ///
    /// # Errors
    ///
    /// As [`Self::signer`], or when the indexer does not answer.
    pub async fn balance(&self) -> Result<Balance> {
        let signer = self.signer().await?;
        let synced = signer.synced().await?;
        let wallet = &signer.session().wallet;
        let night = synced.unshielded.balance_for(&moonproof_wallet::TokenType::new("native"));
        let dust = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
        let shielded = moonproof_wallet::shielded::wallet_balance(&synced.shielded, &wallet.zswap_secret_keys());
        Ok(Balance {
            address: wallet.bech32_address.clone(),
            network: signer.network().name.clone(),
            night_available: night.available,
            night_pending: night.pending,
            dust_available: dust,
            shielded: shielded
                .iter()
                .map(|(token, summary)| {
                    (
                        hex::encode(token.0.0),
                        TokenBalance {
                            available: summary.available,
                            pending: summary.pending,
                        },
                    )
                })
                .collect(),
        })
    }

    /// Sync the wallet with the indexer now.
    ///
    /// # Errors
    ///
    /// As [`Self::signer`], or when the indexer does not answer.
    pub async fn sync(&self) -> Result<()> {
        self.signer().await?.sync().await.map(drop)
    }

    /// The shielded coins the wallet holds.
    ///
    /// # Errors
    ///
    /// As [`Self::balance`].
    pub async fn coins(&self) -> Result<Vec<Coin>> {
        let synced = self.signer().await?.synced().await?;
        Ok(synced
            .shielded
            .local()
            .coins
            .iter()
            .map(|(_, coin)| Coin {
                color: hex::encode(coin.type_.0.0),
                value: coin.value,
                nonce: hex::encode(coin.nonce.0.0),
                mt_index: coin.mt_index,
            })
            .collect())
    }

    /// Send `amount` of `token` (`NIGHT` by default) to `address`.
    ///
    /// # Errors
    ///
    /// When the transfer does not build or is rejected.
    pub async fn transfer(&self, address: &str, amount: u128, token: Option<&str>) -> Result<Submission> {
        use moonproof_wallet::{build_combined_outputs, build_facade_transfer_recipe, TransferOptions, TransferSigningKeys};
        let signer = self.signer().await?;
        let _turn = signer.turn().await;
        let synced = signer.sync().await?;
        let s = signer.session();
        let zswap_keys = s.wallet.zswap_secret_keys();
        let dust_sk = s.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap_keys,
            dust_secret_key: &dust_sk,
            night_signing_key: &s.wallet.signing_key,
            night_verifying_key: &s.wallet.verifying_key,
            sender_owner: s.wallet.owner_bytes(),
        };
        let outputs = build_combined_outputs(address, amount, token.unwrap_or("NIGHT"))?;
        let block_ts = synced.chain_tip_ts();
        let options = TransferOptions {
            ttl: chain::ttl_from(block_ts),
            current_time: block_ts,
            pay_fees: true,
        };
        let (recipe, _) = build_facade_transfer_recipe(&mut self.next_rng(), synced, &outputs, &keys, &options)
            .map_err(|e| anyhow!("building the transfer: {e}"))?;
        let event = chain::submit_signed_recipe(s, recipe, moonproof_node_client::SubmissionStage::InBlock).await;
        signer.forget_sync().await;
        Ok(event?.into())
    }

    /// Send `amount` NIGHT (50 000 by default) from the local chain's
    /// genesis wallet to this one.
    ///
    /// # Errors
    ///
    /// Off a local chain, or when the transfer is rejected.
    pub async fn faucet(&self, amount: Option<u128>) -> Result<Submission> {
        use moonproof_wallet::{
            build_facade_transfer_recipe, CombinedTokenTransfer, TransferOptions, TransferSigningKeys,
            UnshieldedTokenTransfer, GENESIS_MINT_WALLET_SEED_HEX,
        };
        let signer = self.signer().await?;
        let network = signer.network().clone();
        let _turn = signer::genesis_turn(&network.name).await;
        let recipient = signer.session().wallet.owner_bytes();
        let seed = hex::decode(GENESIS_MINT_WALLET_SEED_HEX).context("decoding the genesis seed")?;
        let sender = chain::WalletSession {
            wallet: chain::derive_wallet(&seed, &network)?,
            node: chain::connect_node(&network).await?,
            network,
        };
        let synced = chain::sync_wallet(&sender).await?;
        let zswap_keys = sender.wallet.zswap_secret_keys();
        let dust_sk = sender.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap_keys,
            dust_secret_key: &dust_sk,
            night_signing_key: &sender.wallet.signing_key,
            night_verifying_key: &sender.wallet.verifying_key,
            sender_owner: sender.wallet.owner_bytes(),
        };
        let outputs = vec![CombinedTokenTransfer::Unshielded(vec![UnshieldedTokenTransfer {
            token_type: moonproof_wallet::TokenType::new("native"),
            recipient,
            amount: amount.unwrap_or(DEFAULT_FAUCET_AMOUNT),
        }])];
        let block_ts = synced.chain_tip_ts();
        let options = TransferOptions {
            ttl: chain::ttl_from(block_ts),
            current_time: block_ts,
            pay_fees: true,
        };
        let (recipe, _) = build_facade_transfer_recipe(&mut self.next_rng(), synced, &outputs, &keys, &options)
            .map_err(|e| anyhow!("building the faucet transfer: {e}"))?;
        let event = chain::submit_signed_recipe(&sender, recipe, moonproof_node_client::SubmissionStage::InBlock).await;
        signer.forget_sync().await;
        Ok(event?.into())
    }

    /// Register the wallet's NIGHT to generate DUST, resolving once it has
    /// generated some, so the next deploy or call can pay its fee.
    ///
    /// # Errors
    ///
    /// When every NIGHT UTXO already generates DUST, or the registration
    /// is rejected.
    pub async fn register_dust(&self) -> Result<Submission> {
        let signer = self.signer().await?;
        let _turn = signer.turn().await;
        let synced = signer.sync().await?;
        let registration = chain::register_unregistered_night(
            signer.session(),
            synced,
            moonproof_node_client::SubmissionStage::InBlock,
        )
        .await;
        signer.forget_sync().await;
        match registration? {
            chain::DustRegistration::Registered { event, .. } => {
                chain::wait_for_dust_balance(signer.session(), 1).await?;
                Ok(event.into())
            },
            chain::DustRegistration::NothingToRegister => {
                Err(anyhow!("nothing to register: every available NIGHT UTXO already generates DUST"))
            },
        }
    }

    /// Sign `payload` with the wallet's signing key.
    ///
    /// # Errors
    ///
    /// As [`Self::signer`], or when the key does not derive.
    pub async fn sign(&self, payload: &[u8]) -> Result<Signed> {
        use moonproof_wallet::signing::{sign_data, signing_key_from_seed};
        let signer = self.signer().await?;
        let output = crate::wallet::unlock::with_seed_bytes(signer.keystore().as_ref(), |seed| {
            let key = signing_key_from_seed(seed, 0, 0).map_err(|e| anyhow!("deriving the signing key: {e}"))?;
            sign_data(&key, payload).map_err(|e| anyhow!("signing: {e}"))
        })?;
        Ok(Signed {
            data_hex: output.data_hex,
            signature_hex: output.signature_hex,
            verifying_key_hex: output.verifying_key_hex,
            scheme: output.scheme.to_owned(),
        })
    }

    /// The wallet's transaction history, from the project's store.
    ///
    /// # Errors
    ///
    /// When the store does not open.
    pub async fn history(&self) -> Result<Vec<HistoryEntry>> {
        use moonproof_contracts::providers::{DiskTransactionHistoryConfig, DiskTransactionHistoryStorage};
        use moonproof_wallet::tx_history::TransactionHistoryStorage;
        let signer = self.signer().await?;
        let s = signer.session();
        let cfg = moonproof_config::resolver::resolve().context("loading config")?;
        let project_root = cfg
            .project_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()), std::path::Path::to_path_buf);
        let private_state = cfg.merged.private_state.clone();
        let account_id = private_state
            .as_ref()
            .and_then(|c| c.account_id.clone())
            .unwrap_or_else(|| crate::wallet::private_state::default_account_id(s));
        let store = DiskTransactionHistoryStorage::open(DiskTransactionHistoryConfig {
            db_path: crate::wallet::private_state::resolve_wallet_disk_path(
                &project_root,
                private_state.as_ref(),
                &account_id,
            ),
            account_id,
            password: crate::wallet::private_state::session_password(s)
                .map_err(|e| anyhow!("deriving the store password: {e}"))?,
        })
        .map_err(|e| anyhow!("opening the history store: {e}"))?;
        let entries = store.get_all().await.map_err(|e| anyhow!("reading the history: {e}"))?;
        Ok(entries
            .into_iter()
            .map(|entry| HistoryEntry {
                hash: entry.hash.clone(),
                status: format!("{:?}", entry.status),
                timestamp_ms: entry.timestamp_ms.and_then(|t| u64::try_from(t).ok()),
                fees: entry.fees,
            })
            .collect())
    }

    /// The finalized transaction at `hash`.
    ///
    /// # Errors
    ///
    /// When the indexer does not answer or has no such transaction.
    pub async fn transaction(&self, hash: &str) -> Result<moonproof_indexer_client::Transaction> {
        use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider, TransactionOffset};
        let network = self.network()?;
        let client = HttpIndexerClient::new(&network.indexer_http).map_err(|e| anyhow!("indexer client: {e}"))?;
        let normalized = hash.trim_start_matches("0x").to_owned();
        client
            .transactions(TransactionOffset::Hash(normalized))
            .await
            .map_err(|e| anyhow!("indexer query: {e}"))?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("no transaction at hash {hash} on network `{}`", network.name))
    }

    /// The transaction at `hash`, polled every `interval` until it appears
    /// or `timeout` passes.
    ///
    /// # Errors
    ///
    /// When it has not appeared by `timeout`.
    pub async fn wait_for_transaction(
        &self,
        hash: &str,
        interval: Duration,
        timeout: Duration,
    ) -> Result<moonproof_indexer_client::Transaction> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(found) = self.transaction(hash).await {
                return Ok(found);
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("transaction {hash} did not appear within {}ms", timeout.as_millis()));
            }
            tokio::time::sleep(interval).await;
        }
    }
}

/// A contract the project declares.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContract {
    pub name: String,
    pub source: Option<String>,
    pub output_dir: Option<String>,
}

/// Every contract `[contracts.<name>]` declares.
///
/// # Errors
///
/// When the configuration does not load.
pub fn project_contracts() -> Result<Vec<ProjectContract>> {
    let cfg = moonproof_config::resolver::resolve().context("loading config")?;
    Ok(cfg
        .merged
        .contracts
        .iter()
        .map(|(name, section)| ProjectContract {
            name: name.clone(),
            source: section.source.clone(),
            output_dir: section.output_dir.clone(),
        })
        .collect())
}

/// Where the project last deployed a contract on a network.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployedRecord {
    pub name: String,
    pub network: String,
    pub address: String,
    pub tx_hash: String,
}

impl Session {
    /// Where the project last deployed contract `name` on the session's
    /// network, from its deployment cache; `None` when it has not.
    ///
    /// # Errors
    ///
    /// When the configuration or the cache does not load.
    pub fn deployed(&self, name: &str) -> Result<Option<DeployedRecord>> {
        let network = self.network()?;
        let cfg = moonproof_config::resolver::resolve().context("loading config")?;
        let root = cfg
            .project_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()), std::path::Path::to_path_buf);
        let cache = crate::deployments::read_cache(&crate::deployments::deployment_cache_path(&root, &network.name))?;
        Ok(cache.contracts.get(name).map(|entry| DeployedRecord {
            name: name.to_owned(),
            network: network.name.clone(),
            address: entry.address.clone(),
            tx_hash: entry.tx_hash.clone(),
        }))
    }
}

/// An address taken apart.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnshieldedView {
    pub kind: &'static str,
    pub hex: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShieldedView {
    pub kind: &'static str,
    pub coin_public_key_hex: String,
    pub encryption_public_key_hex: String,
}

/// The unshielded address `address` (bech32m) as its 32 bytes.
///
/// # Errors
///
/// When `address` is not an unshielded address.
pub fn parse_unshielded(address: &str) -> Result<UnshieldedView> {
    let parsed = moonproof_wallet::address::UnshieldedAddress::parse(address).map_err(|e| anyhow!("{e}"))?;
    Ok(UnshieldedView {
        kind: "unshielded",
        hex: hex::encode(parsed.0),
    })
}

/// The shielded address `address` (bech32m) as its keys.
///
/// # Errors
///
/// When `address` is not a shielded address.
pub fn parse_shielded(address: &str) -> Result<ShieldedView> {
    let parsed = moonproof_wallet::address::ShieldedAddress::parse(address).map_err(|e| anyhow!("{e}"))?;
    Ok(ShieldedView {
        kind: "shielded",
        coin_public_key_hex: hex::encode(parsed.coin_public_key.0),
        encryption_public_key_hex: hex::encode(parsed.encryption_public_key.0),
    })
}

impl Session {
    /// The unshielded address with bytes `hex`, bech32m-encoded for network
    /// id `network` (the session's when omitted).
    ///
    /// # Errors
    ///
    /// When `hex` is not 32 bytes of hex, or no network resolves.
    pub fn format_unshielded(&self, hex: &str, network: Option<&str>) -> Result<String> {
        use moonproof_wallet::abstractions::NetworkId;
        let id = match network {
            Some(label) => NetworkId::from_label(label),
            None => NetworkId::from_label(&self.network()?.network_id.to_string()),
        };
        let parsed = moonproof_wallet::address::UnshieldedAddress::from_hex(hex).map_err(|e| anyhow!("{e}"))?;
        parsed
            .encode(&id)
            .map_err(|e| anyhow!("{e}"))?
            .to_string()
            .map_err(|e| anyhow!("{e}"))
    }
}
