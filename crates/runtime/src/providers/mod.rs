//! Provider traits — Rust port of
//! `@midnight-ntwrk/midnight-js-types/src/providers.ts`.
//!
//! Every interface exported from the TS `midnight-js-types` package
//! has a Rust `trait` equivalent in a dedicated submodule. Concrete
//! implementations that wrap moonproof's existing crates live
//! separately — this module just defines the contract.
//!
//! # Reactivity
//!
//! The TS `PublicDataProvider` exposes RxJS observables
//! (`contractStateObservable`, `unshieldedBalancesObservable`). The
//! Rust equivalents return `impl Stream<Item = _> + Send + Unpin`
//! (see [`public_data`]), composable with `StreamExt` and directly
//! driveable from any async runtime. No reactive behavior is dropped
//! — only the RxJS library surface.
//!
//! # Async
//!
//! All trait methods that are `async` in TS are `async fn` in Rust.
//! Where the TS surface uses `Promise<T>` directly, the Rust trait
//! method returns a future. Dynamic dispatch (`dyn ProviderTrait`) is
//! supported via `#[async_trait::async_trait]` on the traits that
//! need it for integration points.

pub mod capability;
pub mod facade_wallet;
pub mod fs_zk_config;
pub mod in_memory_private_state;
pub mod indexer_public_data;
pub mod logger;
pub mod midnight;
pub mod moonproof_proof;
pub mod node_client_midnight;
pub mod private_state;
pub mod proof;
pub mod public_data;
pub mod storage_encryption;
pub mod wallet;
pub mod zk_config;

pub use capability::{
    HasLogger, HasMidnight, HasPrivateState, HasProof, HasPublicData, HasWallet, HasZkConfig,
};

pub use facade_wallet::FacadeWalletProvider;
pub use fs_zk_config::FileSystemZkConfigProvider;
pub use in_memory_private_state::InMemoryPrivateStateProvider;
pub use indexer_public_data::IndexerPublicDataProvider;
pub use logger::LoggerProvider;
pub use midnight::MidnightProvider;
pub use moonproof_proof::MoonproofProofProvider;
pub use node_client_midnight::NodeClientMidnightProvider;
pub use private_state::{
    ExportPrivateStatesOptions, ImportConflictStrategy, ImportPrivateStatesOptions,
    ImportPrivateStatesResult, PrivateStateExport, PrivateStateProvider, SigningKeyExport,
    MAX_EXPORT_SIGNING_KEYS, MAX_EXPORT_STATES,
};
pub use proof::{ProofProvider, ProveTxConfig};
pub use public_data::PublicDataProvider;
pub use wallet::WalletProvider;
pub use zk_config::ZkConfigProvider;

use std::sync::Arc;

/// Bundle-level defaults for maintenance transactions. When set on
/// [`ContractProviders::maintenance_defaults`], every
/// `CircuitMaintenanceTx::*` and `ContractMaintenanceTx::*` call can
/// pass `None` for its options and fall back to these values.
///
/// `current_time` is intentionally a function (`Fn() -> Timestamp`)
/// rather than a static value, since chain time advances and a stale
/// stamp would cause `well_formed` to reject. Callers typically wire
/// this to an indexer-tip lookup.
#[derive(Clone)]
pub struct MaintenanceDefaults {
    pub current_time: Arc<dyn Fn() -> midnight_base_crypto::time::Timestamp + Send + Sync>,
    pub network_id: String,
    pub fee_balancing: Option<crate::fee_balancing::FeeBalancingConfig>,
}

impl std::fmt::Debug for MaintenanceDefaults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaintenanceDefaults")
            .field("network_id", &self.network_id)
            .field("fee_balancing", &self.fee_balancing.is_some())
            .finish_non_exhaustive()
    }
}

/// Set of providers needed for transaction construction and
/// submission. Port of TS `MidnightProviders<PCK, PSI, PS>`.
///
/// Phase 1 keeps the storage as `Arc<dyn Trait + Send + Sync>` so
/// callers can compose providers dynamically at runtime without
/// threading generic parameters through every call site. Phase 2
/// will swap the fields to typed generics for static dispatch on
/// internal hot paths and provide an [`ErasedProviders`]-equivalent
/// for FFI consumers that still need a concrete type.
///
/// Construction goes through [`bon::Builder`]: required fields are
/// enforced at compile time, optional fields default sensibly,
/// argument order is irrelevant.
#[derive(Clone, ::bon::Builder)]
pub struct ContractProviders {
    pub private_state: Arc<dyn PrivateStateProvider>,
    pub public_data: Arc<dyn PublicDataProvider>,
    pub zk_config: Arc<dyn ZkConfigProvider>,
    pub proof: Arc<dyn ProofProvider>,
    pub wallet: Arc<dyn WalletProvider>,
    pub midnight: Arc<dyn MidnightProvider>,
    /// Optional — matches TS `loggerProvider?: LoggerProvider`.
    pub logger: Option<Arc<dyn LoggerProvider>>,
    /// Optional bundle-level defaults for maintenance txs. When set,
    /// `CircuitMaintenanceTx::*` and `ContractMaintenanceTx::*`
    /// callers can pass `None` and fall back to these values.
    pub maintenance_defaults: Option<MaintenanceDefaults>,
}

impl ContractProviders {
    /// Attach a logger provider to an already-built bundle. Equivalent
    /// to `.logger(...)` on the builder; provided as a post-build
    /// chainable mutator for ergonomics.
    #[must_use]
    pub fn with_logger(mut self, logger: Arc<dyn LoggerProvider>) -> Self {
        self.logger = Some(logger);
        self
    }

    /// Set bundle-level maintenance defaults on an already-built
    /// bundle. Equivalent to `.maintenance_defaults(...)` on the
    /// builder.
    #[must_use]
    pub fn with_maintenance_defaults(mut self, defaults: MaintenanceDefaults) -> Self {
        self.maintenance_defaults = Some(defaults);
        self
    }
}

impl std::fmt::Debug for ContractProviders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractProviders")
            .field("logger", &self.logger.is_some())
            .finish_non_exhaustive()
    }
}

// -- Capability impls (Phase 1) -----------------------------------------
//
// While the bundle still stores `Arc<dyn FooProvider>`, the associated
// `Has*` types are the unsized `dyn FooProvider`. Phase 2 will swap to
// typed generics + concrete associated types.

impl HasProof for ContractProviders {
    type Proof = dyn ProofProvider;
    fn proof(&self) -> &Self::Proof {
        &*self.proof
    }
}

impl HasWallet for ContractProviders {
    type Wallet = dyn WalletProvider;
    fn wallet(&self) -> &Self::Wallet {
        &*self.wallet
    }
}

impl HasMidnight for ContractProviders {
    type Midnight = dyn MidnightProvider;
    fn midnight(&self) -> &Self::Midnight {
        &*self.midnight
    }
}

impl HasPublicData for ContractProviders {
    type PublicData = dyn PublicDataProvider;
    fn public_data(&self) -> &Self::PublicData {
        &*self.public_data
    }
}

impl HasPrivateState for ContractProviders {
    type PrivateState = dyn PrivateStateProvider;
    fn private_state(&self) -> &Self::PrivateState {
        &*self.private_state
    }
}

impl HasZkConfig for ContractProviders {
    type ZkConfig = dyn ZkConfigProvider;
    fn zk_config(&self) -> &Self::ZkConfig {
        &*self.zk_config
    }
}

impl HasLogger for ContractProviders {
    type Logger = dyn LoggerProvider;
    fn logger(&self) -> Option<&Self::Logger> {
        self.logger.as_deref()
    }
}
