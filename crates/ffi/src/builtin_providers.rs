//! Fluent builder for [`ContractProviders`].
//!
//! Every slot of a [`ContractProviders`] bundle is filled by passing
//! the unified Provider class for that slot — see
//! [`crate::providers::{ProofProvider, WalletProvider, MidnightProvider,
//! PublicDataProvider, PrivateStateProvider, ZkConfigProvider, LoggerProvider}`].
//!
//! Each unified class exposes static factory constructors for every
//! built-in implementation (e.g. `ProofProvider::in_process(prover)`,
//! `WalletProvider::stateless(coin_pk, enc_pk)`, `PublicDataProvider
//! ::indexer(url)`) plus a `from` constructor that wraps a
//! host-implemented callback. Adding a new built-in impl is just
//! adding another factory method on the relevant class — no new
//! public type needed.
//!
//! ```ignore
//! ContractProvidersBuilder::new()
//!     .with_private_state(PrivateStateProvider::in_memory())
//!     .with_public_data(PublicDataProvider::indexer(indexer_url)?)
//!     .with_zk_config(ZkConfigProvider::filesystem(zk_root))
//!     .with_proof(ProofProvider::in_process(prover))
//!     .with_wallet(WalletProvider::stateless(coin_pk, enc_pk)?)
//!     .with_midnight(MidnightProvider::node_client(node_client))
//!     .build()
//! ```

use std::sync::{Arc, Mutex};

use moonproof_contracts::providers as rt;
use moonproof_contracts::providers::ErasedProviders as RustContractProviders;

use crate::contract_modules::ContractModuleProvider;
use crate::error::BuildError;
use crate::providers::{
    ContractProviders, LoggerProvider, MidnightProvider, PrivateStateProvider, ProofProvider,
    PublicDataProvider, WalletProvider, ZkConfigProvider,
};

#[derive(Default)]
struct BuilderState {
    private_state: Option<Arc<dyn rt::private_state::PrivateStateProvider>>,
    public_data: Option<Arc<dyn rt::public_data::PublicDataProvider>>,
    zk_config: Option<Arc<dyn rt::zk_config::ZkConfigProvider>>,
    proof: Option<Arc<dyn rt::proof::ProofProvider>>,
    wallet: Option<Arc<dyn rt::wallet::WalletProvider>>,
    midnight: Option<Arc<dyn rt::midnight::MidnightProvider>>,
    logger: Option<Arc<dyn rt::logger::LoggerProvider>>,
    contract_modules: Option<Arc<dyn rt::ContractModuleProvider>>,
}

/// Fluent builder for [`ContractProviders`]. Each `with_*` call sets
/// the matching slot and returns the same builder so JS / Swift /
/// Kotlin / Python / etc. can chain in one expression.
///
/// `build()` validates every required slot is populated, returning a
/// structured [`BuildError`] on failure.
#[derive(uniffi::Object, Default)]
pub struct ContractProvidersBuilder {
    state: Mutex<BuilderState>,
}

#[uniffi::export]
impl ContractProvidersBuilder {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(BuilderState::default()),
        })
    }

    /// Set the private-state slot. Construct the [`PrivateStateProvider`]
    /// via any of its static factories.
    pub fn with_private_state(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<PrivateStateProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .private_state = Some(provider.inner.clone());
        self
    }

    /// Set the public-data slot.
    pub fn with_public_data(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<PublicDataProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .public_data = Some(provider.inner.clone());
        self
    }

    /// Set the ZK-config slot.
    pub fn with_zk_config(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<ZkConfigProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").zk_config =
            Some(provider.inner.clone());
        self
    }

    /// Set the proof slot.
    pub fn with_proof(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<ProofProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").proof =
            Some(provider.inner.clone());
        self
    }

    /// Set the wallet slot.
    pub fn with_wallet(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<WalletProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").wallet =
            Some(provider.inner.clone());
        self
    }

    /// Set the midnight (tx-submission) slot.
    pub fn with_midnight(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<MidnightProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").midnight =
            Some(provider.inner.clone());
        self
    }

    /// Set the optional logger slot.
    pub fn with_logger(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<LoggerProvider>,
    ) -> Arc<Self> {
        self.state.lock().expect("builder mutex poisoned").logger =
            Some(provider.inner.clone());
        self
    }

    /// Set the optional contract-module slot: the code of the contracts
    /// a circuit calls. Calls through the built bundle run the whole
    /// call tree and carry every call in one transaction.
    pub fn with_contract_modules(
        self: Arc<Self>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        provider: Arc<ContractModuleProvider>,
    ) -> Arc<Self> {
        self.state
            .lock()
            .expect("builder mutex poisoned")
            .contract_modules = Some(provider.inner.clone());
        self
    }

    /// Validate every required slot is populated and assemble the
    /// bundle. Returns a structured [`BuildError`] on failure — hosts
    /// pattern-match on the variant.
    pub fn build(self: Arc<Self>) -> Result<Arc<ContractProviders>, BuildError> {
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
        let wallet = staged.wallet.ok_or_else(|| BuildError::MissingSlot {
            slot: "wallet".to_owned(),
        })?;
        let midnight = staged.midnight.ok_or_else(|| BuildError::MissingSlot {
            slot: "midnight".to_owned(),
        })?;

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
        if let Some(modules) = staged.contract_modules {
            bundle = bundle.with_contract_modules(modules);
        }
        Ok(Arc::new(ContractProviders::from_runtime(bundle)))
    }
}
