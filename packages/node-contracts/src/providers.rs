//! `ContractProviders` bundle + fluent builder.
//!
//! Each slot of a [`ContractProviders`] bundle is filled by passing
//! the unified Provider class for that slot — see
//! [`crate::callbacks::{ProofProvider, WalletProvider, MidnightProvider,
//! PublicDataProvider, PrivateStateProvider, ZkConfigProvider, LoggerProvider}`].
//!
//! Each unified class exposes static factory constructors for every
//! built-in implementation (e.g. `ProofProvider.inProcess()`,
//! `WalletProvider.stateless(coinPk, encPk)`,
//! `PublicDataProvider.indexer(url)`) plus a `from` factory
//! that wraps host-implemented async functions. Adding a new built-in
//! impl is just adding another factory method on the relevant class —
//! no new public type to learn.
//!
//! ```ts
//! const providers = new ContractProvidersBuilder()
//!   .withPrivateState(PrivateStateProvider.inMemory())
//!   .withPublicData(PublicDataProvider.indexer(indexerUrl))
//!   .withZkConfig(ZkConfigProvider.filesystem(zkRoot))
//!   .withProof(ProofProvider.inProcess())
//!   .withWallet(WalletProvider.stateless(coinPk, encPk))
//!   .withMidnight(await MidnightProvider.nodeClient(nodeUrl))
//!   .build();
//! ```

use std::sync::Arc;

use moonproof_contracts::providers::{self as rt, ErasedProviders as RustContractProviders};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::callbacks::{
    LoggerProvider, MidnightProvider, PrivateStateProvider, ProofProvider, PublicDataProvider,
    WalletProvider, ZkConfigProvider,
};
use crate::contract_modules::ContractModuleProvider;

// ============================================================================
// ContractProviders bundle.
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
}

#[napi]
impl ContractProviders {
    /// Pull the proof slot off this bundle.
    #[napi]
    pub fn proof(&self) -> ProofProvider {
        ProofProvider {
            inner: self.inner.proof.clone(),
        }
    }

    /// Pull the wallet slot off this bundle.
    #[napi]
    pub fn wallet(&self) -> WalletProvider {
        WalletProvider {
            inner: self.inner.wallet.clone(),
        }
    }

    /// Pull the midnight (tx-submission) slot off this bundle.
    #[napi]
    pub fn midnight(&self) -> MidnightProvider {
        MidnightProvider {
            inner: self.inner.midnight.clone(),
        }
    }

    /// Pull the public-data (chain-query) slot off this bundle.
    #[napi]
    pub fn public_data(&self) -> PublicDataProvider {
        PublicDataProvider {
            inner: self.inner.public_data.clone(),
        }
    }

    /// Pull the private-state slot off this bundle.
    #[napi]
    pub fn private_state(&self) -> PrivateStateProvider {
        PrivateStateProvider {
            inner: self.inner.private_state.clone(),
        }
    }

    /// Pull the ZK-config slot off this bundle.
    #[napi]
    pub fn zk_config(&self) -> ZkConfigProvider {
        ZkConfigProvider {
            inner: self.inner.zk_config.clone(),
        }
    }

    /// Pull the optional logger slot off this bundle, if attached.
    #[napi]
    pub fn logger(&self) -> Option<LoggerProvider> {
        self.inner
            .logger
            .clone()
            .map(|inner| LoggerProvider { inner })
    }

    /// Pull the optional contract-module slot off this bundle, if
    /// attached.
    #[napi]
    pub fn contract_modules(&self) -> Option<ContractModuleProvider> {
        self.inner
            .contract_modules
            .clone()
            .map(|inner| ContractModuleProvider { inner })
    }
}

// ============================================================================
// BuildError code — typed JS Error `.code` for build() failures.
//
// napi-rs has no first-class tagged-union error like UniFFI, so the
// kind rides as a typed `code` string on the thrown JS error and the
// payload rides as JSON in `message`. Hosts switch on `err.code` and
// parse `err.message` for the typed fields.
// ============================================================================

/// `code` field set on the JS Error thrown by
/// [`ContractProvidersBuilder.build`]. Mirrors the UniFFI-side
/// `BuildError` enum variants.
#[napi(string_enum)]
pub enum BuildErrorCode {
    /// A required provider slot wasn't filled before `.build()`.
    /// Message body: `{"slot": "<slot-name>"}`.
    MissingSlot,
    /// A provider rejected the build itself.
    /// Message body: `{"provider": "<slot-name>", "reason": "<message>"}`.
    ProviderRejected,
}

impl AsRef<str> for BuildErrorCode {
    fn as_ref(&self) -> &str {
        match self {
            BuildErrorCode::MissingSlot => "MissingSlot",
            BuildErrorCode::ProviderRejected => "ProviderRejected",
        }
    }
}

fn missing_slot(slot: &str) -> Error<BuildErrorCode> {
    Error::new(
        BuildErrorCode::MissingSlot,
        format!(r#"{{"slot":"{slot}"}}"#),
    )
}

// ============================================================================
// ContractProvidersBuilder — fluent builder.
// ============================================================================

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

/// Fluent builder for [`ContractProviders`]. Each `with*` setter
/// returns the same builder instance so JS can chain in one
/// expression. `build()` validates every required slot is populated
/// and throws a typed [`BuildErrorCode`]-coded JS Error on failure.
#[napi]
pub struct ContractProvidersBuilder {
    state: std::sync::Mutex<BuilderState>,
}

#[napi]
impl ContractProvidersBuilder {
    #[napi(constructor)]
    #[allow(clippy::new_without_default)] // napi constructor, not a Rust `Default`
    pub fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(BuilderState::default()),
        }
    }

    /// Set the private-state slot.
    #[napi]
    pub fn with_private_state(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &PrivateStateProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .private_state = Some(provider.inner.clone());
        this
    }

    /// Set the public-data slot.
    #[napi]
    pub fn with_public_data(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &PublicDataProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .public_data = Some(provider.inner.clone());
        this
    }

    /// Set the ZK-config slot.
    #[napi]
    pub fn with_zk_config(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &ZkConfigProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state.lock().expect("builder lock poisoned").zk_config =
            Some(provider.inner.clone());
        this
    }

    /// Set the proof slot.
    #[napi]
    pub fn with_proof(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &ProofProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state.lock().expect("builder lock poisoned").proof =
            Some(provider.inner.clone());
        this
    }

    /// Set the wallet slot.
    #[napi]
    pub fn with_wallet(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &WalletProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state.lock().expect("builder lock poisoned").wallet =
            Some(provider.inner.clone());
        this
    }

    /// Set the midnight (tx-submission) slot.
    #[napi]
    pub fn with_midnight(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &MidnightProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state.lock().expect("builder lock poisoned").midnight =
            Some(provider.inner.clone());
        this
    }

    /// Set the optional logger slot.
    #[napi]
    pub fn with_logger(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &LoggerProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state.lock().expect("builder lock poisoned").logger =
            Some(provider.inner.clone());
        this
    }

    /// Set the optional contract-module slot: the code of the contracts
    /// a circuit calls. Calls through the built bundle run the whole
    /// call tree and carry every call in one transaction.
    #[napi]
    pub fn with_contract_modules(
        &self,
        this: Reference<ContractProvidersBuilder>,
        provider: &ContractModuleProvider,
    ) -> Reference<ContractProvidersBuilder> {
        self.state
            .lock()
            .expect("builder lock poisoned")
            .contract_modules = Some(provider.inner.clone());
        this
    }

    /// Validate every required slot is populated and assemble the
    /// bundle. Throws a typed [`BuildErrorCode`]-coded JS Error on
    /// failure.
    #[napi]
    pub fn build(&self) -> std::result::Result<ContractProviders, Error<BuildErrorCode>> {
        let staged = std::mem::take(&mut *self.state.lock().expect("builder lock poisoned"));

        let private_state = staged.private_state.ok_or_else(|| missing_slot("private_state"))?;
        let public_data = staged.public_data.ok_or_else(|| missing_slot("public_data"))?;
        let zk_config = staged.zk_config.ok_or_else(|| missing_slot("zk_config"))?;
        let proof = staged.proof.ok_or_else(|| missing_slot("proof"))?;
        let wallet = staged.wallet.ok_or_else(|| missing_slot("wallet"))?;
        let midnight = staged.midnight.ok_or_else(|| missing_slot("midnight"))?;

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
        Ok(ContractProviders::from_inner(bundle))
    }
}

// ============================================================================
// Capability-sliced free function.
// ============================================================================

/// Query the on-chain contract state at `address` via a single
/// `PublicDataProvider`. Demonstrates capability slicing — no other
/// provider slot is touched. `address` rides as tagged-serialised
/// `ContractAddress` bytes.
#[napi]
pub async fn query_contract_state_via(
    public_data: &PublicDataProvider,
    address: Buffer,
) -> Result<Option<Buffer>> {
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
    let addr: ContractAddress = tagged_deserialize(&mut std::io::Cursor::new(address.as_ref()))
        .map_err(|e| Error::from_reason(format!("ContractAddress parse: {e}")))?;
    let inner = public_data.inner.clone();
    let res = inner
        .query_contract_state(&addr, None)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    match res {
        None => Ok(None),
        Some(state) => {
            let mut buf = Vec::with_capacity(256);
            tagged_serialize(&state, &mut buf)
                .map_err(|e| Error::from_reason(format!("ContractState serialize: {e}")))?;
            Ok(Some(Buffer::from(buf)))
        }
    }
}
