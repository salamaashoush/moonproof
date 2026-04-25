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
/// The Rust bundle holds `Arc<dyn Trait + Send + Sync>` so callers
/// compose providers dynamically at runtime without threading generic
/// type parameters through every call site. The TS generics
/// `<PCK, PSI, PS>` mapped naturally to trait-level generics on the
/// individual provider traits; the bundle doesn't need to re-carry
/// them.
#[derive(Clone)]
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
    /// Construct a bundle, logger and maintenance defaults omitted.
    pub fn new(
        private_state: Arc<dyn PrivateStateProvider>,
        public_data: Arc<dyn PublicDataProvider>,
        zk_config: Arc<dyn ZkConfigProvider>,
        proof: Arc<dyn ProofProvider>,
        wallet: Arc<dyn WalletProvider>,
        midnight: Arc<dyn MidnightProvider>,
    ) -> Self {
        Self {
            private_state,
            public_data,
            zk_config,
            proof,
            wallet,
            midnight,
            logger: None,
            maintenance_defaults: None,
        }
    }

    /// Attach a logger provider to this bundle.
    #[must_use]
    pub fn with_logger(mut self, logger: Arc<dyn LoggerProvider>) -> Self {
        self.logger = Some(logger);
        self
    }

    /// Set the bundle-level maintenance defaults. After this is set,
    /// `CircuitMaintenanceTx::*` and `ContractMaintenanceTx::*`
    /// callers can pass `None` for their `options` parameter and the
    /// runtime will resolve to these defaults.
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
