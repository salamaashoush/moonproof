//! Built-in providers + ContractProviders bundle.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_builtin_providers.rs` and
//! `crates/ffi-uniffi/src/runtime_providers.rs::ContractProviders`.
//!
//! The six callback-based providers (when the host wants to plug
//! their own logic into the contract pipeline) live in
//! [`crate::callbacks`]. This module wraps the concrete Rust
//! implementations in NAPI Objects.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::providers::{self as rt, ContractProviders as RustContractProviders};
use moonproof_runtime::types::{
    CoinPublicKey as RustCoinPublicKey, EncPublicKey as RustEncPublicKey,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// Helpers
// ============================================================================

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(v)
        .map_err(|_| Error::from_reason(format!("{name}: expected 32 bytes, got {}", v.len())))
}

// ============================================================================
// FacadeWalletProvider — stateless contract-call balancer
// ============================================================================

/// Stateless wallet provider — seals a proven contract transaction
/// and exposes the caller's Zswap coin / encryption public keys.
/// Suitable for tests + flows that drive contracts without dust-fee
/// balancing.
#[napi]
pub struct FacadeWalletProvider {
    inner: Arc<rt::facade_wallet::FacadeWalletProvider>,
}

#[napi]
impl FacadeWalletProvider {
    /// Construct from the caller's 32-byte Zswap coin + encryption
    /// public keys.
    #[napi(factory)]
    pub fn from_keys(coin_public_key: Buffer, encryption_public_key: Buffer) -> Result<Self> {
        let cpk = RustCoinPublicKey(bytes32("coin_public_key", &coin_public_key)?);
        let epk = RustEncPublicKey(bytes32("encryption_public_key", &encryption_public_key)?);
        Ok(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::new(cpk, epk)),
        })
    }

    /// All-zero keys — convenient default for tests that drive
    /// stateless contracts (no coin outputs, no encryption addressing).
    #[napi(factory)]
    pub fn zero_keys() -> Self {
        Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::zero_keys()),
        }
    }

    /// Caller's Zswap coin public key bytes (32).
    #[napi]
    pub fn coin_public_key(&self) -> Buffer {
        use rt::wallet::WalletProvider;
        Buffer::from(self.inner.coin_public_key().0.to_vec())
    }

    /// Caller's Zswap encryption public key bytes (32).
    #[napi]
    pub fn encryption_public_key(&self) -> Buffer {
        use rt::wallet::WalletProvider;
        Buffer::from(self.inner.encryption_public_key().0.to_vec())
    }
}

impl FacadeWalletProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::wallet::WalletProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// FileSystemZkConfigProvider
// ============================================================================

/// Filesystem-backed ZK config provider — reads `compactc` artifacts
/// from `<root>/zkir/<circuit>.bzkir`,
/// `<root>/keys/<circuit>.{prover,verifier}`.
#[napi]
pub struct FileSystemZkConfigProvider {
    inner: Arc<rt::fs_zk_config::FileSystemZkConfigProvider>,
}

#[napi]
impl FileSystemZkConfigProvider {
    /// Construct rooted at the given directory.
    #[napi(factory)]
    pub fn new(root: String) -> Self {
        Self {
            inner: Arc::new(rt::fs_zk_config::FileSystemZkConfigProvider::new(
                PathBuf::from(root),
            )),
        }
    }

    #[napi]
    pub fn root(&self) -> String {
        self.inner.root().to_string_lossy().into_owned()
    }
}

impl FileSystemZkConfigProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::zk_config::ZkConfigProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// InMemoryPrivateStateProvider
// ============================================================================

/// Thread-safe `HashMap`-backed private-state provider — suitable for
/// tests and short-lived processes.
#[napi]
pub struct InMemoryPrivateStateProvider {
    inner: Arc<rt::in_memory_private_state::InMemoryPrivateStateProvider>,
}

#[napi]
impl InMemoryPrivateStateProvider {
    #[napi(factory)]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(rt::in_memory_private_state::InMemoryPrivateStateProvider::new()),
        }
    }
}

impl InMemoryPrivateStateProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::private_state::PrivateStateProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// IndexerPublicDataProvider
// ============================================================================

/// Midnight-indexer-backed `PublicDataProvider`. Construct with the
/// indexer's HTTP base URL or full GraphQL URL.
#[napi]
pub struct IndexerPublicDataProvider {
    inner: Arc<rt::indexer_public_data::IndexerPublicDataProvider>,
}

#[napi]
impl IndexerPublicDataProvider {
    #[napi(factory)]
    pub fn new(base_url: String) -> Result<Self> {
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(provider),
        })
    }

    /// Override the poll interval used by `watch_for_*` methods.
    /// Default is one second; tests typically tighten this.
    #[napi(factory)]
    pub fn with_poll_interval_ms(base_url: String, interval_ms: i64) -> Result<Self> {
        let interval = u64::try_from(interval_ms.max(0)).unwrap_or(0);
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| Error::from_reason(e.to_string()))?
            .with_poll_interval(StdDuration::from_millis(interval));
        Ok(Self {
            inner: Arc::new(provider),
        })
    }
}

impl IndexerPublicDataProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::public_data::PublicDataProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// MoonproofProofProvider
// ============================================================================

/// In-process proof provider wrapping a fresh `ProverEngine`. For
/// deploy / maintenance-only flows, no [`FileSystemZkConfigProvider`]
/// is needed; for call-tx flows the host attaches one via
/// [`MoonproofProofProvider#with_zk_config`].
#[napi]
pub struct MoonproofProofProvider {
    inner: Arc<rt::moonproof_proof::MoonproofProofProvider>,
}

#[napi]
impl MoonproofProofProvider {
    /// Construct with a fresh `ProverEngine::from_env()`. Built-in
    /// ZSwap / Dust circuit key resolution is automatic.
    #[napi(factory)]
    pub fn new() -> Result<Self> {
        let engine = ProverEngine::from_env().map_err(|e| Error::from_reason(e.to_string()))?;
        let provider = EngineProvingProvider::new(Arc::new(engine));
        Ok(Self {
            inner: Arc::new(rt::moonproof_proof::MoonproofProofProvider::new(provider)),
        })
    }

    /// Attach a [`FileSystemZkConfigProvider`] so call-tx proving can
    /// load contract-circuit ZK key material on demand.
    #[napi]
    pub fn with_zk_config(&self, zk_config: &FileSystemZkConfigProvider) -> Self {
        let next = (*self.inner).clone().with_zk_config(zk_config.as_runtime());
        Self {
            inner: Arc::new(next),
        }
    }
}

impl MoonproofProofProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::proof::ProofProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// NodeClientMidnightProvider
// ============================================================================

/// Submits finalized transactions via a Polkadot node client and
/// waits for the chosen lifecycle stage.
#[napi]
pub struct NodeClientMidnightProvider {
    inner: Arc<
        rt::node_client_midnight::NodeClientMidnightProvider<
            moonproof_node_client::PolkadotNodeClient,
        >,
    >,
}

#[napi]
impl NodeClientMidnightProvider {
    /// Connect to a node WebSocket URL. Default wait stage is
    /// `"InBlock"`.
    #[napi(factory)]
    pub async fn new(node_url: String) -> Result<Self> {
        use moonproof_node_client::{Config, PolkadotNodeClient};
        let parsed = url::Url::parse(&node_url)
            .map_err(|e| Error::from_reason(format!("parse node URL: {e}")))?;
        let client = PolkadotNodeClient::connect(Config::new(parsed))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(rt::node_client_midnight::NodeClientMidnightProvider::new(
                Arc::new(client),
            )),
        })
    }

    /// Connect with an explicit wait stage. Stage names:
    /// "Submitted" / "InBlock" / "Finalized".
    #[napi(factory)]
    pub async fn with_wait_stage(node_url: String, stage: String) -> Result<Self> {
        use moonproof_node_client::{Config, NodeClient as _, PolkadotNodeClient, SubmissionStage};
        let parsed = url::Url::parse(&node_url)
            .map_err(|e| Error::from_reason(format!("parse node URL: {e}")))?;
        let stage = match stage.as_str() {
            "Submitted" => SubmissionStage::Submitted,
            "InBlock" => SubmissionStage::InBlock,
            "Finalized" => SubmissionStage::Finalized,
            other => {
                return Err(Error::from_reason(format!(
                    "unknown stage `{other}` (expected Submitted / InBlock / Finalized)"
                )))
            }
        };
        let client = PolkadotNodeClient::connect(Config::new(parsed))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(
                rt::node_client_midnight::NodeClientMidnightProvider::new(Arc::new(client))
                    .with_wait_stage(stage),
            ),
        })
    }
}

impl NodeClientMidnightProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::midnight::MidnightProvider> {
        self.inner.clone()
    }
}

// ============================================================================
// ContractProviders bundle + builder.
// ============================================================================

/// The six-provider bundle the contract-pipeline runtime needs. Build
/// via [`ContractProvidersBuilder`].
#[napi]
pub struct ContractProviders {
    pub(crate) inner: Arc<RustContractProviders>,
}

impl ContractProviders {
    pub(crate) fn from_inner(inner: RustContractProviders) -> Self {
        Self {
            inner: Arc::new(inner),
        }
    }

    pub(crate) fn inner(&self) -> Arc<RustContractProviders> {
        self.inner.clone()
    }
}

#[derive(Default)]
struct BuilderState {
    private_state: Option<Arc<dyn rt::private_state::PrivateStateProvider>>,
    public_data: Option<Arc<dyn rt::public_data::PublicDataProvider>>,
    zk_config: Option<Arc<dyn rt::zk_config::ZkConfigProvider>>,
    proof: Option<Arc<dyn rt::proof::ProofProvider>>,
    wallet: Option<Arc<dyn rt::wallet::WalletProvider>>,
    midnight: Option<Arc<dyn rt::midnight::MidnightProvider>>,
    logger: Option<Arc<dyn rt::logger::LoggerProvider>>,
}

/// Fluent builder for [`ContractProviders`]. Each slot is filled
/// with a built-in `useX(provider)` call (the host-callback variants
/// `setX(callback)` come in a follow-up commit alongside the
/// callback-interface adapters).
#[napi]
pub struct ContractProvidersBuilder {
    state: std::sync::Mutex<BuilderState>,
}

#[napi]
impl ContractProvidersBuilder {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(BuilderState::default()),
        }
    }

    #[napi]
    pub fn use_in_memory_private_state(&self, provider: &InMemoryPrivateStateProvider) {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .private_state = Some(provider.as_runtime());
    }

    #[napi]
    pub fn use_indexer_public_data(&self, provider: &IndexerPublicDataProvider) {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .public_data = Some(provider.as_runtime());
    }

    #[napi]
    pub fn use_filesystem_zk_config(&self, provider: &FileSystemZkConfigProvider) {
        self.state.lock().expect("builder lock poisoned").zk_config = Some(provider.as_runtime());
    }

    #[napi]
    pub fn use_moonproof_proof(&self, provider: &MoonproofProofProvider) {
        self.state.lock().expect("builder lock poisoned").proof = Some(provider.as_runtime());
    }

    #[napi]
    pub fn use_facade_wallet(&self, provider: &FacadeWalletProvider) {
        self.state.lock().expect("builder lock poisoned").wallet = Some(provider.as_runtime());
    }

    #[napi]
    pub fn use_node_client_midnight(&self, provider: &NodeClientMidnightProvider) {
        self.state.lock().expect("builder lock poisoned").midnight = Some(provider.as_runtime());
    }

    // ----------------------------------------------------------------
    // Host-callback variants — set_* methods take a JsXxxProvider
    // backed by ThreadsafeFunction callbacks the host implemented in
    // JS. Each call replaces whatever the matching `use_*` may have
    // installed previously.
    // ----------------------------------------------------------------

    #[napi]
    pub fn set_private_state(&self, provider: &crate::callbacks::JsPrivateStateProvider) {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .private_state = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_public_data(&self, provider: &crate::callbacks::JsPublicDataProvider) {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .public_data = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_proof(&self, provider: &crate::callbacks::JsProofProvider) {
        self.state.lock().expect("builder lock poisoned").proof = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_wallet(&self, provider: &crate::callbacks::JsWalletProvider) {
        self.state.lock().expect("builder lock poisoned").wallet = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_midnight(&self, provider: &crate::callbacks::JsMidnightProvider) {
        self.state.lock().expect("builder lock poisoned").midnight = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_zk_config(&self, provider: &crate::callbacks::JsZkConfigProvider) {
        self.state.lock().expect("builder lock poisoned").zk_config = Some(provider.as_runtime());
    }

    #[napi]
    pub fn set_logger(&self, provider: &crate::callbacks::JsLoggerProvider) {
        self.state.lock().expect("builder lock poisoned").logger = Some(provider.as_runtime());
    }

    /// Validate every slot is populated and assemble the bundle.
    #[napi]
    pub fn build(&self) -> Result<ContractProviders> {
        let staged = std::mem::take(&mut *self.state.lock().expect("builder lock poisoned"));

        let private_state = staged
            .private_state
            .ok_or_else(|| Error::from_reason("private_state slot empty"))?;
        let public_data = staged
            .public_data
            .ok_or_else(|| Error::from_reason("public_data slot empty"))?;
        let zk_config = staged
            .zk_config
            .ok_or_else(|| Error::from_reason("zk_config slot empty"))?;
        let proof = staged
            .proof
            .ok_or_else(|| Error::from_reason("proof slot empty"))?;
        let wallet = staged
            .wallet
            .ok_or_else(|| Error::from_reason("wallet slot empty"))?;
        let midnight = staged
            .midnight
            .ok_or_else(|| Error::from_reason("midnight slot empty"))?;

        let mut bundle = RustContractProviders::builder()
            .private_state(private_state)
            .public_data(public_data)
            .zk_config(zk_config)
            .proof(proof)
            .wallet(wallet)
            .midnight(midnight)
            .build();
        if let Some(logger) = staged.logger {
            bundle = bundle.with_logger(logger);
        }
        Ok(ContractProviders::from_inner(bundle))
    }
}
