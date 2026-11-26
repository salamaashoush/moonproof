//! Single-import facade for native-Rust dapps built on moonproof.
//!
//! The crate split internal to moonproof (contracts / runtime /
//! wallet / session / keystore / prover / node-client / runtime-ir)
//! is an implementation detail. Dapp authors should never have to
//! touch any of those names directly. This crate is the stable
//! surface they consume:
//!
//! - **Provider framework** ([`providers`]) — pluggable signing +
//!   proving + IO trait abstractions, plus the canonical built-in
//!   impls.
//! - **Lifecycle** ([`deploy_contract`], [`find_deployed_contract`],
//!   [`Contract`], [`ContractCalls`]).
//! - **Project context** ([`Project`], [`Session`]) — high-level
//!   helpers that resolve `moonproof.toml`'s network preset, open
//!   the user's encrypted keystore, sync the wallet against the
//!   indexer, and read the deployment cache `moonproof deploy`
//!   writes (`.moonproof/deployments/<network>.toml`). Bundles the
//!   per-network plumbing every dapp needs without leaking how
//!   moonproof organises its crates.

pub use moonproof_contracts::{
    deploy_contract, find_deployed_contract, providers, query_full, query_public,
    query_with_private_state, BuildCallOptions, CallOptions, Contract, ContractCalls,
    ContractRuntimeError, DeployOptions, FeeBalancingConfig, FinalizedCallTxData,
    FinalizedDeployTxData, FinalizedTx, FindDeployedContractOptions, ProvenTx, UnprovenTx,
};

/// Common shared types — addresses, tx hashes, ledger fees. Dapps
/// reach `moonproof_dapp::types::*` for these instead of naming the
/// underlying crates.
pub use moonproof_contracts::types;

pub mod project;
pub use project::{Project, Session};

pub use moonproof_wallet::facade::FacadeState;
/// Wallet primitives — exposed for tests that build a [`Session`]
/// without going through [`Project::unlock_session`] (e.g. an
/// ephemeral sandbox harness driving a genesis test wallet).
/// Production dapps should prefer [`Project::unlock_session`].
pub use moonproof_wallet::session::{
    sync_wallet_fresh, ttl_from, wait_for_dust_balance, wait_for_native_balance, NetworkConfig,
    WalletSession, WalletSessionBuilder,
};
pub use moonproof_wallet::{fetch_chain_parameters, ChainParameters, NetworkId};

pub use moonproof_node_client::PolkadotNodeClient;
/// Convenience re-export for dapps that want to surface the prover
/// engine type directly. Most dapps just call `Session::providers(...)`
/// and never name this — it's here for the few that need to swap in
/// a remote `HttpProvingProvider` instead of the in-process default.
pub use moonproof_prover::{EngineProvingProvider, ProverEngine};
