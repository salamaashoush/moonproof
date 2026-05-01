//! Built-in [`ContractProviders`] implementations.
//!
//! Hosts that don't need to plug their own logic into the contract
//! pipeline can take these instead of writing all six callback
//! interfaces from
//! [`crate::runtime_providers`]. Each one mirrors the corresponding
//! Rust impl from [`moonproof_runtime::providers`] and is exposed as
//! a UniFFI [`Object`](uniffi::Object) so hosts construct them
//! directly in their language:
//!
//! - [`FacadeWalletProvider`] — stateless balancer (seals proven txs +
//!   exposes Zswap public keys).
//! - [`FileSystemZkConfigProvider`] — reads `compactc` artifacts from
//!   a directory tree.
//! - [`InMemoryPrivateStateProvider`] — thread-safe `HashMap`-backed
//!   private-state store (encrypted export/import included).
//! - [`IndexerPublicDataProvider`] — Midnight-indexer-backed
//!   `query_*` / `watch_*` provider. Subscriptions intentionally not
//!   exposed via this provider — hosts use the typed indexer
//!   subscriptions in [`crate::indexer_subscriptions`].
//! - [`MoonproofProofProvider`] — in-process prover wrapping an FFI
//!   [`crate::prover::Prover`].
//! - [`NodeClientMidnightProvider`] — wraps an FFI
//!   [`crate::node::NodeClient`] for tx submission.
//!
//! Hosts assemble a [`ContractProviders`] bundle via
//! [`ContractProvidersBuilder`], which lets each slot be filled with
//! either a built-in (`use_*`) or a host callback (`set_*`). The
//! builder validates that all six slots are populated before
//! `build()` returns.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moonproof_runtime::providers as rt;
use moonproof_runtime::providers::ErasedProviders as RustContractProviders;
use moonproof_runtime::types::{
    CoinPublicKey as RustCoinPublicKey, EncPublicKey as RustEncPublicKey,
};

use crate::error::{BuildError, IndexerError};
use crate::node::{NodeClient, SubmissionStage};
use crate::prover::Prover;
use crate::runtime::LoggerProvider as FfiLoggerProvider;
use crate::runtime::LoggerProviderAdapter;
use crate::runtime_providers::{
    CoinPublicKey, ContractProviders, EncPublicKey, MidnightProvider as FfiMidnightProvider,
    MidnightProviderAdapter, PrivateStateProvider as FfiPrivateStateProvider,
    PrivateStateProviderAdapter, ProofProvider as FfiProofProvider, ProofProviderAdapter,
    PublicDataProvider as FfiPublicDataProvider, PublicDataProviderAdapter, RuntimeError,
    WalletProvider as FfiWalletProvider, WalletProviderAdapter,
    ZkConfigProvider as FfiZkConfigProvider, ZkConfigProviderAdapter,
};

// =============================================================================
// FacadeWalletProvider
// =============================================================================

/// Stateless wallet provider — seals a proven contract transaction
/// and exposes the caller's Zswap coin / encryption public keys.
/// Suitable for tests + flows that drive contracts without dust-fee
/// balancing.
#[derive(uniffi::Object)]
pub struct FacadeWalletProvider {
    inner: Arc<rt::facade_wallet::FacadeWalletProvider>,
}

#[uniffi::export]
impl FacadeWalletProvider {
    /// Construct from the caller's 32-byte Zswap coin + encryption
    /// public keys.
    #[uniffi::constructor]
    pub fn new(
        coin_public_key: CoinPublicKey,
        encryption_public_key: EncPublicKey,
    ) -> Result<Arc<Self>, RuntimeError> {
        let cpk = RustCoinPublicKey::try_from(coin_public_key)?;
        let epk = RustEncPublicKey::try_from(encryption_public_key)?;
        Ok(Arc::new(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::new(cpk, epk)),
        }))
    }

    /// All-zero keys — convenient default for tests that drive
    /// stateless contracts (no coin outputs, no encryption addressing).
    #[uniffi::constructor]
    pub fn zero_keys() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::zero_keys()),
        })
    }

    /// Caller's Zswap coin public key.
    pub fn coin_public_key(&self) -> CoinPublicKey {
        use rt::wallet::WalletProvider;
        self.inner.coin_public_key().into()
    }

    /// Caller's Zswap encryption public key.
    pub fn encryption_public_key(&self) -> EncPublicKey {
        use rt::wallet::WalletProvider;
        self.inner.encryption_public_key().into()
    }
}

impl FacadeWalletProvider {
    fn as_runtime(&self) -> Arc<dyn rt::wallet::WalletProvider> {
        self.inner.clone()
    }
}

// =============================================================================
// FileSystemZkConfigProvider
// =============================================================================

/// Filesystem-backed ZK config provider — reads `compactc` artifacts
/// from `<root>/zkir/<circuit>.bzkir`,
/// `<root>/keys/<circuit>.{prover,verifier}`.
#[derive(uniffi::Object)]
pub struct FileSystemZkConfigProvider {
    inner: Arc<rt::fs_zk_config::FileSystemZkConfigProvider>,
}

#[uniffi::export]
impl FileSystemZkConfigProvider {
    /// Construct rooted at the given directory.
    #[uniffi::constructor]
    pub fn new(root: String) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::fs_zk_config::FileSystemZkConfigProvider::new(
                PathBuf::from(root),
            )),
        })
    }

    /// Configured root directory.
    pub fn root(&self) -> String {
        self.inner.root().to_string_lossy().into_owned()
    }
}

impl FileSystemZkConfigProvider {
    fn as_runtime(&self) -> Arc<dyn rt::zk_config::ZkConfigProvider> {
        self.inner.clone()
    }
}

// =============================================================================
// InMemoryPrivateStateProvider
// =============================================================================

/// Thread-safe `HashMap`-backed private-state provider — suitable for
/// tests and short-lived processes. Cheap to clone (the inner state
/// is reference-counted), but each new FFI Object wraps its own
/// shared inner.
#[derive(uniffi::Object)]
pub struct InMemoryPrivateStateProvider {
    inner: Arc<rt::in_memory_private_state::InMemoryPrivateStateProvider>,
}

#[uniffi::export]
impl InMemoryPrivateStateProvider {
    /// Empty store.
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::in_memory_private_state::InMemoryPrivateStateProvider::new()),
        })
    }
}

impl InMemoryPrivateStateProvider {
    fn as_runtime(&self) -> Arc<dyn rt::private_state::PrivateStateProvider> {
        self.inner.clone()
    }
}

// =============================================================================
// IndexerPublicDataProvider
// =============================================================================

/// Midnight-indexer-backed `PublicDataProvider`. Construct with the
/// indexer's HTTP base URL or full GraphQL URL.
#[derive(uniffi::Object)]
pub struct IndexerPublicDataProvider {
    inner: Arc<rt::indexer_public_data::IndexerPublicDataProvider>,
}

#[uniffi::export]
impl IndexerPublicDataProvider {
    /// Build from an indexer URL. `http://host:port` is auto-suffixed
    /// with `/api/v4/graphql`; a full GraphQL URL is used as-is.
    #[uniffi::constructor]
    pub fn new(base_url: String) -> Result<Arc<Self>, IndexerError> {
        let provider =
            rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url).map_err(|e| {
                IndexerError::Http {
                    details: e.to_string(),
                }
            })?;
        Ok(Arc::new(Self {
            inner: Arc::new(provider),
        }))
    }

    /// Override the poll interval used by `watch_for_*` methods.
    /// Default is one second; tests typically tighten this.
    #[uniffi::constructor]
    pub fn with_poll_interval_ms(
        base_url: String,
        interval_ms: u64,
    ) -> Result<Arc<Self>, IndexerError> {
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| IndexerError::Http {
                details: e.to_string(),
            })?
            .with_poll_interval(Duration::from_millis(interval_ms));
        Ok(Arc::new(Self {
            inner: Arc::new(provider),
        }))
    }
}

impl IndexerPublicDataProvider {
    fn as_runtime(&self) -> Arc<dyn rt::public_data::PublicDataProvider> {
        self.inner.clone()
    }
}

// =============================================================================
// MoonproofProofProvider
// =============================================================================

/// In-process proof provider wrapping an FFI [`Prover`] (which
/// itself wraps [`moonproof_prover::ProverEngine`]). For deploy /
/// maintenance-only flows, no [`FileSystemZkConfigProvider`] is
/// needed; for call-tx flows the host attaches one via
/// [`Self::with_zk_config`] so contract-circuit keys can be
/// preloaded.
#[derive(uniffi::Object)]
pub struct MoonproofProofProvider {
    inner: Arc<rt::moonproof_proof::MoonproofProofProvider>,
}

#[uniffi::export]
impl MoonproofProofProvider {
    /// Construct from an existing FFI [`Prover`]. Uses the canonical
    /// `INITIAL_COST_MODEL`. Suitable for deploys + maintenance txs.
    #[uniffi::constructor]
    pub fn new(prover: Arc<Prover>) -> Arc<Self> {
        let engine = moonproof_prover::EngineProvingProvider::new(prover.engine());
        Arc::new(Self {
            inner: Arc::new(rt::moonproof_proof::MoonproofProofProvider::new(engine)),
        })
    }

    /// Attach a [`FileSystemZkConfigProvider`] so call-tx proving can
    /// load contract-circuit ZK key material on demand. Returns a new
    /// provider — the original is unchanged.
    pub fn with_zk_config(
        self: Arc<Self>,
        zk_config: Arc<FileSystemZkConfigProvider>,
    ) -> Arc<Self> {
        let next = (*self.inner).clone().with_zk_config(zk_config.as_runtime());
        Arc::new(Self {
            inner: Arc::new(next),
        })
    }
}

impl MoonproofProofProvider {
    fn as_runtime(&self) -> Arc<dyn rt::proof::ProofProvider> {
        self.inner.clone()
    }

    /// Borrow the wrapped runtime [`rt::moonproof_proof::MoonproofProofProvider`]
    /// — used by the wallet proving bridge in
    /// [`crate::wallet::proving`] to call the runtime's
    /// `prove_and_seal_tx` directly without a second FFI hop.
    #[inline]
    pub(crate) fn runtime(&self) -> &Arc<rt::moonproof_proof::MoonproofProofProvider> {
        &self.inner
    }
}

// =============================================================================
// NodeClientMidnightProvider
// =============================================================================

/// Submits finalized transactions via an FFI [`NodeClient`] (Polkadot
/// transport) and waits for the chosen [`SubmissionStage`] before
/// returning.
#[derive(uniffi::Object)]
pub struct NodeClientMidnightProvider {
    inner: Arc<
        rt::node_client_midnight::NodeClientMidnightProvider<
            moonproof_node_client::PolkadotNodeClient,
        >,
    >,
}

#[uniffi::export]
impl NodeClientMidnightProvider {
    /// Default submission stage is [`SubmissionStage::InBlock`] —
    /// matches the TS reference's `sendMidnightTransactionAndWait('InBlock')`.
    #[uniffi::constructor]
    pub fn new(client: Arc<NodeClient>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::node_client_midnight::NodeClientMidnightProvider::new(
                client.inner(),
            )),
        })
    }

    /// Configure a different lifecycle stage to wait for — `Submitted`
    /// for quicker acks, `Finalized` for stronger finality.
    #[uniffi::constructor]
    pub fn with_wait_stage(client: Arc<NodeClient>, stage: SubmissionStage) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(
                rt::node_client_midnight::NodeClientMidnightProvider::new(client.inner())
                    .with_wait_stage(stage.into()),
            ),
        })
    }
}

impl NodeClientMidnightProvider {
    fn as_runtime(&self) -> Arc<dyn rt::midnight::MidnightProvider> {
        self.inner.clone()
    }
}

// =============================================================================
// ContractProvidersBuilder — fluent assembly of a ContractProviders
// bundle from any mix of built-ins + host callbacks.
// =============================================================================

#[derive(Default)]
struct BuilderState {
    private_state: Option<Arc<dyn rt::private_state::PrivateStateProvider>>,
    public_data: Option<Arc<dyn rt::public_data::PublicDataProvider>>,
    zk_config: Option<Arc<dyn rt::zk_config::ZkConfigProvider>>,
    proof: Option<Arc<dyn rt::proof::ProofProvider>>,
    /// Direct built-in wallet (sync key getters) — set via
    /// [`ContractProvidersBuilder::use_facade_wallet`].
    wallet_builtin: Option<Arc<dyn rt::wallet::WalletProvider>>,
    /// Pending host callback that needs key materialization at
    /// `build()` time. Only one of `wallet_builtin` /
    /// `wallet_callback` should be set.
    wallet_callback: Option<Box<dyn FfiWalletProvider>>,
    midnight: Option<Arc<dyn rt::midnight::MidnightProvider>>,
    logger: Option<Arc<dyn rt::logger::LoggerProvider>>,
}

/// Fluent builder for [`ContractProviders`]. Each slot can be filled
/// with either a built-in (`use_*`) or a host callback (`set_*`); the
/// final call validates that every slot is populated.
///
/// The builder is single-use — `build()` consumes the staged state.
/// Construct a new builder for each bundle.
#[derive(uniffi::Object)]
pub struct ContractProvidersBuilder {
    state: Mutex<BuilderState>,
}

#[uniffi::export(async_runtime = "tokio")]
impl ContractProvidersBuilder {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(BuilderState::default()),
        })
    }

    // -----------------------------------------------------------------
    // private_state
    // -----------------------------------------------------------------

    pub fn use_in_memory_private_state(
        self: Arc<Self>,
        provider: Arc<InMemoryPrivateStateProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .private_state = Some(provider.as_runtime());
        self
    }

    pub fn set_private_state(
        self: Arc<Self>,
        provider: Box<dyn FfiPrivateStateProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .private_state = Some(Arc::new(PrivateStateProviderAdapter::new(provider)));
        self
    }

    // -----------------------------------------------------------------
    // public_data
    // -----------------------------------------------------------------

    pub fn use_indexer_public_data(
        self: Arc<Self>,
        provider: Arc<IndexerPublicDataProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .public_data = Some(provider.as_runtime());
        self
    }

    pub fn set_public_data(self: Arc<Self>, provider: Box<dyn FfiPublicDataProvider>) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .public_data = Some(Arc::new(PublicDataProviderAdapter::new(provider)));
        self
    }

    // -----------------------------------------------------------------
    // zk_config
    // -----------------------------------------------------------------

    pub fn use_filesystem_zk_config(
        self: Arc<Self>,
        provider: Arc<FileSystemZkConfigProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").zk_config = Some(provider.as_runtime());
        self
    }

    pub fn set_zk_config(self: Arc<Self>, provider: Box<dyn FfiZkConfigProvider>) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").zk_config =
            Some(Arc::new(ZkConfigProviderAdapter::new(provider)));
        self
    }

    // -----------------------------------------------------------------
    // proof
    // -----------------------------------------------------------------

    pub fn use_moonproof_proof(
        self: Arc<Self>,
        provider: Arc<MoonproofProofProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").proof = Some(provider.as_runtime());
        self
    }

    pub fn set_proof(self: Arc<Self>, provider: Box<dyn FfiProofProvider>) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").proof =
            Some(Arc::new(ProofProviderAdapter::new(provider)));
        self
    }

    // -----------------------------------------------------------------
    // wallet
    // -----------------------------------------------------------------

    pub fn use_facade_wallet(self: Arc<Self>, provider: Arc<FacadeWalletProvider>) -> Arc<Self> {
        let mut s = self.state.lock().expect("builder mutex poisoned");
        s.wallet_builtin = Some(provider.as_runtime());
        s.wallet_callback = None;
        drop(s);
        self
    }

    pub fn set_wallet(self: Arc<Self>, provider: Box<dyn FfiWalletProvider>) -> Arc<Self> {
        let mut s = self.state.lock().expect("builder mutex poisoned");
        s.wallet_callback = Some(provider);
        s.wallet_builtin = None;
        drop(s);
        self
    }

    // -----------------------------------------------------------------
    // midnight
    // -----------------------------------------------------------------

    pub fn use_node_client_midnight(
        self: Arc<Self>,
        provider: Arc<NodeClientMidnightProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").midnight = Some(provider.as_runtime());
        self
    }

    pub fn set_midnight(self: Arc<Self>, provider: Box<dyn FfiMidnightProvider>) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").midnight =
            Some(Arc::new(MidnightProviderAdapter::new(provider)));
        self
    }

    // -----------------------------------------------------------------
    // logger (optional)
    // -----------------------------------------------------------------

    pub fn set_logger(self: Arc<Self>, logger: Box<dyn FfiLoggerProvider>) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").logger =
            Some(Arc::new(LoggerProviderAdapter::new(logger)));
        self
    }

    // -----------------------------------------------------------------
    // build
    // -----------------------------------------------------------------

    /// Validate every slot is populated, then construct the bundle.
    /// The builder is consumed — every staged provider is moved out.
    ///
    /// On failure returns a structured [`BuildError`] — hosts pattern
    /// match on the variant rather than parsing strings.
    pub async fn build(self: Arc<Self>) -> Result<Arc<ContractProviders>, BuildError> {
        let staged = std::mem::take(&mut *self.state.lock().expect("builder mutex poisoned"));

        let private_state = staged.private_state.ok_or_else(|| BuildError::MissingSlot {
            slot: "private_state".to_owned(),
        })?;
        let public_data = staged.public_data.ok_or_else(|| BuildError::MissingSlot {
            slot: "public_data".to_owned(),
        })?;
        let zk_config = staged.zk_config.ok_or_else(|| BuildError::MissingSlot {
            slot: "zk_config".to_owned(),
        })?;
        let proof = staged.proof.ok_or_else(|| BuildError::MissingSlot {
            slot: "proof".to_owned(),
        })?;
        let midnight = staged.midnight.ok_or_else(|| BuildError::MissingSlot {
            slot: "midnight".to_owned(),
        })?;

        // Wallet: prefer the built-in (sync getters), otherwise
        // materialize the callback's keys via the async path.
        let wallet: Arc<dyn rt::wallet::WalletProvider> = match (
            staged.wallet_builtin,
            staged.wallet_callback,
        ) {
            (Some(builtin), _) => builtin,
            (None, Some(callback)) => {
                let coin_pk_ffi =
                    callback
                        .coin_public_key()
                        .await
                        .map_err(|e| BuildError::ProviderRejected {
                            provider: "wallet".to_owned(),
                            reason: format!("coin_public_key: {e}"),
                        })?;
                let enc_pk_ffi = callback.encryption_public_key().await.map_err(|e| {
                    BuildError::ProviderRejected {
                        provider: "wallet".to_owned(),
                        reason: format!("encryption_public_key: {e}"),
                    }
                })?;
                let coin_pk =
                    RustCoinPublicKey::try_from(coin_pk_ffi).map_err(|e| {
                        BuildError::ProviderRejected {
                            provider: "wallet".to_owned(),
                            reason: format!("coin_public_key decode: {e}"),
                        }
                    })?;
                let enc_pk =
                    RustEncPublicKey::try_from(enc_pk_ffi).map_err(|e| {
                        BuildError::ProviderRejected {
                            provider: "wallet".to_owned(),
                            reason: format!("encryption_public_key decode: {e}"),
                        }
                    })?;
                Arc::new(WalletProviderAdapter::new(callback, coin_pk, enc_pk))
            }
            (None, None) => {
                return Err(BuildError::MissingSlot {
                    slot: "wallet".to_owned(),
                })
            }
        };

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
        Ok(Arc::new(ContractProviders::from_runtime(bundle)))
    }
}
