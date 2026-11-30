//! A moonproof project as its chains see it: the contracts it builds,
//! the accounts it declares, and, with the `network` feature, the
//! network chains it connects to, one per network and wallet. Every host
//! (the console, a test runner, a language binding) drives chains
//! through one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::account::Account;
use crate::artifact::Artifact;
use crate::audit::PrivacyAudit;
use crate::chain::Chain;
use crate::contract_chain::ContractChain;
use crate::coverage::Coverage;
use crate::error::{Error, Result};

/// A project, or the configuration outside one.
pub struct Project {
    /// The directory holding `moonproof.toml`, when there is one.
    root: Option<PathBuf>,
    config: moonproof_config::Config,
    coverage: Option<Arc<Coverage>>,
    audit: Option<Arc<PrivacyAudit>>,
    records_deployments: bool,
    artifacts: Mutex<HashMap<String, Artifact>>,
    #[cfg(feature = "network")]
    networks: tokio::sync::Mutex<HashMap<(String, String), Arc<crate::NetworkChain>>>,
}

impl std::fmt::Debug for Project {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Project")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Project {
    /// The project at `root`, configured by `config`.
    #[must_use]
    pub fn new(root: PathBuf, config: moonproof_config::Config) -> Self {
        Self::with(Some(root), config)
    }

    /// The project whose `moonproof.toml` the working directory (or
    /// `MOONPROOF_PROJECT_ROOT` when set) is in, or, outside one, the
    /// user's configuration alone: then accounts and networks resolve,
    /// and project contracts do not.
    ///
    /// # Errors
    ///
    /// When a configuration file does not parse.
    pub fn from_working_directory() -> Result<Self> {
        if let Ok(root) = std::env::var("MOONPROOF_PROJECT_ROOT") {
            if !root.is_empty() {
                return Self::from_dir(Path::new(&root));
            }
        }
        let resolved =
            moonproof_config::resolver::resolve().map_err(|e| Error::Config(format!("{e:#}")))?;
        let root = resolved
            .project_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Ok(Self::with(root, resolved.merged))
    }

    /// The project whose `moonproof.toml` is at or above `dir`, or,
    /// outside one, the user's configuration alone.
    ///
    /// # Errors
    ///
    /// When a configuration file does not parse.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let resolved = moonproof_config::resolver::resolve_from(dir)
            .map_err(|e| Error::Config(format!("{e:#}")))?;
        let root = resolved
            .project_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Ok(Self::with(root, resolved.merged))
    }

    /// Configuration alone, with no project directory behind it, as in a
    /// browser: accounts resolve, and project contracts do not.
    #[must_use]
    pub fn from_config(config: moonproof_config::Config) -> Self {
        Self::with(None, config)
    }

    /// Standalone project with built-in defaults and no `moonproof.toml`
    /// required (useful for mobile/desktop apps and programmatic SDK callers).
    #[must_use]
    pub fn standalone() -> Self {
        Self::with(None, moonproof_config::schema::defaults())
    }

    fn with(root: Option<PathBuf>, config: moonproof_config::Config) -> Self {
        Self {
            root,
            config,
            coverage: None,
            audit: None,
            records_deployments: false,
            artifacts: Mutex::new(HashMap::new()),
            #[cfg(feature = "network")]
            networks: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    /// The project, counting every simulator call into `coverage`.
    #[must_use]
    pub fn with_coverage(mut self, coverage: Arc<Coverage>) -> Self {
        self.coverage = Some(coverage);
        self
    }

    /// The project, recording every simulator privacy audit into `audit`.
    #[must_use]
    pub fn with_audit(mut self, audit: Arc<PrivacyAudit>) -> Self {
        if let Some(cfg) = &self.config.audit {
            audit.allow_all(cfg.allow.iter().cloned());
        }
        self.audit = Some(audit);
        self
    }

    /// The project, recording each network deploy in its deployment
    /// cache, as a script's or the console's are and a test's are not.
    #[must_use]
    pub fn recording_deployments(mut self) -> Self {
        self.records_deployments = true;
        self
    }

    /// The directory holding `moonproof.toml`, when there is one.
    #[must_use]
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    #[must_use]
    pub fn config(&self) -> &moonproof_config::Config {
        &self.config
    }

    #[must_use]
    pub fn coverage(&self) -> Option<&Arc<Coverage>> {
        self.coverage.as_ref()
    }

    #[must_use]
    pub fn audit(&self) -> Option<&Arc<PrivacyAudit>> {
        self.audit.as_ref()
    }

    /// A new simulator, counting into the project's coverage and privacy audit.
    #[must_use]
    pub fn simulator(&self) -> Chain {
        let mut chain = Chain::simulator();
        if let Some(coverage) = &self.coverage {
            chain = chain.with_coverage(Arc::clone(coverage));
        }
        if let Some(audit) = &self.audit {
            chain = chain.with_audit(Arc::clone(audit));
        } else if let (Some(audit), Some(cfg)) = (chain.audit(), &self.config.audit) {
            audit.allow_all(cfg.allow.iter().cloned());
        }
        chain
    }

    /// Project contract `name`, as built; loaded once.
    ///
    /// # Errors
    ///
    /// Outside a project, when the project declares no such contract, or
    /// when it has not been built.
    pub fn artifact(&self, name: &str) -> Result<Artifact> {
        let mut cache = self
            .artifacts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = cache.get(name) {
            return Ok(found.clone());
        }
        let root = self.root.as_deref().ok_or_else(|| {
            Error::Config(format!("contract `{name}` is a project contract, and there is no moonproof.toml here or above"))
        })?;
        let artifact = Artifact::from_project(root, &self.config, name)?;
        cache.insert(name.to_owned(), artifact.clone());
        Ok(artifact)
    }

    /// The account `name` the project declares, or one derived from the
    /// name alone.
    ///
    /// # Errors
    ///
    /// When its declared mnemonic is invalid or its variable unset.
    pub fn account(&self, name: &str) -> Result<Account> {
        Account::named(Some(&self.config), name)
    }

    /// The account `name` on `chain`: where one wallet signs, that wallet,
    /// under its own name or one the project maps to it with
    /// `[dev.accounts.<name>] wallet = "<wallet>"`; elsewhere, the
    /// project's account.
    ///
    /// # Errors
    ///
    /// When `name` is not the signing wallet nor mapped to it.
    pub fn account_on(&self, chain: &dyn ContractChain, name: &str) -> Result<Account> {
        let Some(signer) = chain.signer() else {
            return self.account(name);
        };
        let mapped = self
            .config
            .dev
            .as_ref()
            .and_then(|dev| dev.accounts.get(name))
            .and_then(|section| section.wallet.as_deref());
        if name == signer.name() || mapped == Some(signer.name()) {
            return Ok(signer.clone());
        }
        Err(Error::Account {
            name: name.to_owned(),
            message: format!(
                "on {}, calls are signed by wallet \"{}\", and this account is not mapped to it \
                 (set [dev.accounts.{name}] wallet = \"{}\" in moonproof.toml)",
                chain.kind(),
                signer.name(),
                signer.name()
            ),
        })
    }

    /// Who acts on `chain` when no one is named: the signing wallet, or on
    /// the simulator `alice`.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub fn default_account(&self, chain: &dyn ContractChain) -> Result<Account> {
        match chain.signer() {
            Some(signer) => Ok(signer.clone()),
            None => self.account("alice"),
        }
    }

    /// The chain on network `network` signing with wallet `wallet`, each
    /// resolved in order from the argument, the `MOONPROOF_NETWORK` /
    /// `MOONPROOF_WALLET` variables a test run sets, and the
    /// configuration (`[dev] default_network`, `[wallet] default_wallet`).
    ///
    /// # Errors
    ///
    /// When no network or wallet resolves, or as [`Self::network`].
    #[cfg(feature = "network")]
    pub async fn connect(
        &self,
        network: Option<&str>,
        wallet: Option<&str>,
        rng: Option<crate::RngSource>,
    ) -> Result<Arc<crate::NetworkChain>> {
        let from_env = |var: &str| std::env::var(var).ok().filter(|v| !v.is_empty());
        let network = network
            .map(str::to_owned)
            .or_else(|| from_env("MOONPROOF_NETWORK"));
        let network = moonproof_session::signer::Signer::resolve_network(network.as_deref())
            .map_err(|e| Error::Config(format!("{e:#}")))?;
        let wallet = wallet
            .map(str::to_owned)
            .or_else(|| from_env("MOONPROOF_WALLET"))
            .or_else(|| self.config.wallet.as_ref().and_then(|w| w.default_wallet.clone()))
            .ok_or_else(|| {
                Error::Config(
                    "no wallet to sign with: pass one, set MOONPROOF_WALLET, or set [wallet] default_wallet".to_owned(),
                )
            })?;
        self.network(network, &wallet, rng).await
    }

    /// The chain on `network` signing with `wallet`: connected on first
    /// use, the same chain after, recording deploys when the project
    /// does, its randomness from `rng` when given.
    ///
    /// # Errors
    ///
    /// When the wallet does not unlock or the node does not answer.
    #[cfg(feature = "network")]
    pub async fn network(
        &self,
        network: moonproof_session::wallet::chain::NetworkConfig,
        wallet: &str,
        rng: Option<crate::RngSource>,
    ) -> Result<Arc<crate::NetworkChain>> {
        let mut networks = self.networks.lock().await;
        let key = (network.name.clone(), wallet.to_owned());
        if let Some(found) = networks.get(&key) {
            return Ok(Arc::clone(found));
        }
        let name = network.name.clone();
        let signer = moonproof_session::signer::Signer::connect(network, wallet)
            .await
            .map_err(|e| Error::Network {
                network: name,
                message: format!("{e:#}"),
            })?;
        let mut chain = crate::NetworkChain::new(Arc::new(signer));
        if let (true, Some(root)) = (self.records_deployments, &self.root) {
            chain = chain.recording_deployments(root.clone());
        }
        if let Some(rng) = rng {
            chain = chain.with_rng(rng);
        }
        let chain = Arc::new(chain);
        networks.insert(key, Arc::clone(&chain));
        Ok(chain)
    }

    /// Connect directly to an explicit Midnight endpoint using raw wallet seed
    /// bytes without requiring `moonproof.toml` or an on-disk CLI keystore.
    ///
    /// # Errors
    ///
    /// When the wallet fails to derive or the node does not answer.
    #[cfg(feature = "network")]
    pub async fn connect_endpoint(
        &self,
        indexer_uri: String,
        node_ws_url: String,
        network_id: String,
        proof_server_url: Option<String>,
        seed_bytes: &[u8],
    ) -> Result<Arc<crate::NetworkChain>> {
        let network = moonproof_session::wallet::chain::NetworkConfig {
            name: network_id.clone(),
            indexer_http: indexer_uri,
            node_ws: node_ws_url,
            proof_server_url: proof_server_url.filter(|u| !u.trim().is_empty()),
            proof_server_remote_url: None,
            network_id: moonproof_wallet::session::network_id_for_chain_kind(
                &network_id,
                &network_id,
            ),
            chain_kind: network_id.clone(),
        };
        let signer =
            moonproof_session::signer::Signer::connect_seed(network, "endpoint", seed_bytes)
                .await
                .map_err(|e| Error::Network {
                    network: network_id,
                    message: format!("{e:#}"),
                })?;
        Ok(Arc::new(crate::NetworkChain::new(Arc::new(signer))))
    }
}
