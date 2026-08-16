//! Project-level dapp helpers — opens the user's `moonproof.toml`,
//! resolves the active network preset, unlocks an encrypted keystore,
//! syncs the wallet against the indexer, builds a standard providers
//! bundle, and reads the deployment cache `moonproof deploy` writes
//! at `.moonproof/deployments/<network>.toml`.
//!
//! These helpers exist so a dapp's `main.rs` doesn't have to wire
//! keystore → wallet → session → providers by hand. Dapps that need
//! finer control (custom network config, alternate wallet provider,
//! HSM signer) should bypass [`Project`] / [`Session`] and consume
//! [`crate::providers`] directly.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, InMemoryPrivateStateProvider,
    InProcessProofProvider, IndexerPublicDataProvider, NodeClientMidnightProvider,
};
use moonproof_contracts::types::{CoinPublicKey, ContractAddress, EncPublicKey};
use moonproof_contracts::{CallOptions, FeeBalancingConfig};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::runtime_ir::RuntimeValue;
use moonproof_session::deployments::{deployment_cache_path, read_cache};
use moonproof_session::wallet::{chain, unlock as session_unlock};
use moonproof_wallet::facade::FacadeState;
use moonproof_wallet::session::{
    sync_wallet_fresh, ttl_from, NetworkConfig, WalletSession,
};
use rand::rngs::OsRng;

/// Project context — wraps the merged configuration loaded from the
/// dapp's `moonproof.toml` and the project root path needed to find
/// the deployment cache + managed contract artifacts.
///
/// Construct via [`Project::open`] (auto-detects from the current
/// working directory) or [`Project::open_at`] (explicit root).
pub struct Project {
    project_root: PathBuf,
    network: NetworkConfig,
}

impl Project {
    /// Open the moonproof project rooted at the current working
    /// directory (walks up looking for `moonproof.toml`). Resolves the
    /// network preset from `[dev] default_network` (or the passed
    /// override).
    ///
    /// Errors if the project doesn't have a `moonproof.toml`, or the
    /// `[dev] default_network` preset is missing required fields.
    pub fn open() -> Result<Self> {
        Self::open_with_network(None)
    }

    /// Same as [`Self::open`] but with an explicit network preset
    /// name (overrides `[dev] default_network` from the merged
    /// config).
    pub fn open_with_network(network_name: Option<&str>) -> Result<Self> {
        let cfg = moonproof_config::resolver::resolve()
            .context("loading moonproof.toml + layered config")?;
        let project_root = cfg
            .project_path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .ok_or_else(|| {
                anyhow!(
                    "no moonproof.toml found from current directory. \
                     Run `moonproof init` or cd into a moonproof project."
                )
            })?;
        let network = chain::resolve_network(network_name)?;
        Ok(Self {
            project_root,
            network,
        })
    }

    /// Open a project at an explicit `project_root` path with a
    /// pre-resolved network. Useful for tests + ad-hoc tooling.
    #[must_use]
    pub fn open_at(project_root: PathBuf, network: NetworkConfig) -> Self {
        Self {
            project_root,
            network,
        }
    }

    /// Path to the project's `moonproof.toml` parent directory. Used
    /// internally for wallet + deployment-cache lookups.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.project_root
    }

    /// Active network preset (name + indexer/node URLs + network
    /// identifier). `Session::sync` connects to this network.
    #[must_use]
    pub fn network(&self) -> &NetworkConfig {
        &self.network
    }

    /// Path to the per-contract artifacts directory `moonproof build`
    /// emits, e.g. `<root>/managed/counter` for the `counter`
    /// contract. ZK config (verifier keys), runtime-ir.cbor, and
    /// codegen-emitted source live under this path.
    #[must_use]
    pub fn contract_dir(&self, contract_name: &str) -> PathBuf {
        self.project_root.join("managed").join(contract_name)
    }

    /// Address of the deployed `contract_name` on the active
    /// network. Reads `.moonproof/deployments/<network>.toml` —
    /// populated by `moonproof deploy`. Errors if the contract has
    /// no recorded deployment yet.
    pub fn deployed_address(&self, contract_name: &str) -> Result<ContractAddress> {
        let cache_path = deployment_cache_path(&self.project_root, &self.network.name);
        let cache = read_cache(&cache_path).with_context(|| {
            format!(
                "reading deployment cache {} (run `moonproof deploy {contract_name}` first)",
                cache_path.display()
            )
        })?;
        let entry = cache.contracts.get(contract_name).ok_or_else(|| {
            anyhow!(
                "no deployment recorded for `{contract_name}` on network `{}`. \
                 Run `moonproof deploy {contract_name}` first.",
                self.network.name
            )
        })?;
        let bytes = hex::decode(&entry.address).with_context(|| {
            format!(
                "deployment address `{}` for `{contract_name}` is not valid hex",
                entry.address
            )
        })?;
        let arr: [u8; 32] = bytes.as_slice().try_into().with_context(|| {
            format!(
                "deployment address `{}` for `{contract_name}` is not 32 bytes",
                entry.address
            )
        })?;
        Ok(ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput(arr)))
    }

    /// Unlock the named wallet + open a synced wallet session
    /// against the active network.
    ///
    /// `MOONPROOF_WALLET_PASSWORD` is honoured for non-interactive
    /// flows; otherwise the user is prompted on stdin. The OS
    /// keychain unlock is consulted unless `no_keychain` is set.
    pub async fn unlock_session(
        &self,
        keystore_name: &str,
        no_keychain: bool,
    ) -> Result<Session> {
        let unlocked = session_unlock::unlock_keystore(keystore_name, no_keychain)
            .with_context(|| format!("unlocking wallet `{keystore_name}`"))?;
        let wallet = session_unlock::with_seed_bytes(&unlocked, |seed| {
            chain::derive_wallet(seed, &self.network)
        })?;
        let node = chain::connect_node(&self.network).await?;
        let session = WalletSession {
            network: self.network.clone(),
            wallet,
            node,
        };
        let synced = sync_wallet_fresh(&session)
            .await
            .context("initial wallet sync against indexer")?;
        Ok(Session {
            inner: session,
            synced,
            network_id: self.network.network_id.to_string(),
        })
    }
}

/// Synced wallet session — owns the connected node, the derived
/// signing keys, and the latest [`FacadeState`] from the indexer.
///
/// Construct via [`Project::unlock_session`]. Drop the session to
/// close the node WebSocket.
pub struct Session {
    inner: WalletSession,
    synced: FacadeState,
    network_id: String,
}

impl Session {
    /// Wrap an externally-built [`WalletSession`] + synced
    /// [`FacadeState`] into a [`Session`]. Escape hatch for tests
    /// and tools that own their wallet construction (e.g. an
    /// isolated sandbox harness with a genesis test wallet) and
    /// don't want the project / wallet lookup
    /// [`Project::unlock_session`] performs.
    #[must_use]
    pub fn wrap(wallet_session: WalletSession, synced: FacadeState) -> Self {
        let network_id = wallet_session.network.network_id.to_string();
        Self {
            inner: wallet_session,
            synced,
            network_id,
        }
    }

    /// Assemble the standard [`ErasedProviders`] bundle dapps consume.
    /// `contract_dir` is typically `project.contract_dir(contract_name)`
    /// — points at the per-contract artifacts directory `moonproof
    /// build` writes (provides verifier keys + runtime-ir.cbor).
    ///
    /// The bundle wires:
    /// - in-memory private-state provider (suitable for stateless
    ///   contracts; swap in `DiskPrivateStateProvider` for state that
    ///   must survive across runs);
    /// - indexer-backed public-data provider against the session's
    ///   network;
    /// - filesystem ZK-config provider rooted at `contract_dir`;
    /// - in-process proof provider built from `MIDNIGHT_DATA_DIR` (or
    ///   the default `~/.cache/midnight/zk-params`);
    /// - [`FacadeWalletProvider`] carrying the session's Zswap public
    ///   keys (no fee-balancing in this provider — fee balancing rides
    ///   on [`Self::call_options`]);
    /// - polkadot-backed midnight provider against the session's
    ///   node WebSocket.
    pub fn providers(&self, contract_dir: &Path) -> Result<Arc<ErasedProviders>> {
        let private_state = Arc::new(InMemoryPrivateStateProvider::new());
        let public_data = Arc::new(
            IndexerPublicDataProvider::new(&self.inner.network.indexer_http)
                .map_err(|e| anyhow!("build indexer provider: {e}"))?,
        );
        let zk_config = Arc::new(FileSystemZkConfigProvider::new(contract_dir.to_path_buf()));
        let prover = Arc::new(
            ProverEngine::from_env()
                .context("init ProverEngine (set MIDNIGHT_DATA_DIR if cache lives elsewhere)")?,
        );
        let proof = Arc::new(
            InProcessProofProvider::new(EngineProvingProvider::new(prover))
                .with_zk_config(zk_config.clone()),
        );
        let zswap = self.inner.wallet.zswap_secret_keys();
        let coin_pk = CoinPublicKey(zswap.coin_public_key().0 .0);
        let enc_pk = encode_enc_pk(&zswap)?;
        let wallet = Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk));
        let midnight = Arc::new(NodeClientMidnightProvider::new(self.inner.node.clone()));
        Ok(Arc::new(
            ErasedProviders::builder()
                .private_state(private_state)
                .public_data(public_data)
                .zk_config(zk_config)
                .proof(proof)
                .wallet(wallet)
                .midnight(midnight)
                .build(),
        ))
    }

    /// Build a [`CallOptions`] with fee-balancing wired against the
    /// synced facade state. Suitable for one-shot
    /// `ContractCalls::call(...)` invocations on the active network.
    ///
    /// `initial_private_state` defaults to `RuntimeValue::Null` for
    /// stateless contracts; pass an explicit value when the dapp
    /// stores per-call private state.
    #[must_use]
    pub fn call_options(&self) -> CallOptions {
        let block_ts = self.synced.chain_tip_ts();
        let ttl = ttl_from(block_ts);
        let fee_balancing = FeeBalancingConfig::new(
            self.synced.dust.clone(),
            self.inner.wallet.dust_secret_key(),
            block_ts,
            ttl,
        );
        CallOptions {
            current_time: block_ts,
            network_id: self.network_id.clone(),
            fee_balancing: Some(fee_balancing),
            initial_private_state: Some(RuntimeValue::Null),
            ..CallOptions::default()
        }
    }

    /// Borrow the inner [`WalletSession`] — escape hatch for dapps
    /// that need direct access to the wallet's signing keys, the node
    /// client, or the network config.
    #[must_use]
    pub fn inner(&self) -> &WalletSession {
        &self.inner
    }

    /// Borrow the latest synced [`FacadeState`]. Re-sync between
    /// calls if the dapp does long-running work between submits.
    #[must_use]
    pub fn synced(&self) -> &FacadeState {
        &self.synced
    }
}

fn encode_enc_pk(keys: &moonproof_ledger::zswap::keys::SecretKeys) -> Result<EncPublicKey> {
    use moonproof_ledger::serialize::Serializable;
    let mut buf = Vec::new();
    keys.enc_public_key()
        .serialize(&mut buf)
        .map_err(|e| anyhow!("serializing enc public key: {e}"))?;
    let arr: [u8; 32] = buf
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("enc public key not 32 bytes"))?;
    Ok(EncPublicKey(arr))
}

// Convenience: dapps that already have a fresh RNG can skip building
// one. `OsRng` is the canonical choice for transaction submission.
pub use rand;

#[doc(hidden)]
pub fn os_rng() -> OsRng {
    OsRng
}
