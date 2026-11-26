#![deny(clippy::all)]

//! `@moonproof/node` — NAPI-RS bindings for the host-side contract
//! pipeline (providers, transaction phase handles, builder, contract
//! maintenance flows).
//!
//! Runtime concepts (IR introspection, IR-driven circuit executor,
//! `RuntimeValue` marshaling, `ContractStateHandle` ledger readers)
//! live in `@moonproof/runtime` (`packages/runtime`) — this package
//! is host-lifecycle only.
//!
//! Module layout:
//!
//! - [`callbacks`] — Provider adapters (`ProofProvider` /
//!   `WalletProvider` / `MidnightProvider` / `ZkConfigProvider` /
//!   `LoggerProvider`) wrapping JS delegate callbacks via
//!   `ThreadsafeFunction`, plus typed transaction-phase handles
//!   (`UnprovenTx` / `ProvenTx` / `FinalizedTx`).
//! - [`providers`] — `ContractProviders` bundle + builder.
//! - [`contract_modules`] — `ContractModule` / `ContractModuleRegistry`
//!   / `ContractModuleProvider`: the callees a cross-contract call runs.
//! - [`maintenance`] — `submit_insert_verifier_key_tx` /
//!   `submit_remove_verifier_key_tx` / `submit_replace_authority_tx`
//!   + `MaintenanceFeeBalancingConfig` + helpers.
//! - [`types`] — Host-side typed records + status enums
//!   (`PrivateStateId` / `BlockHash` / `TransactionId` /
//!   `TransactionHash` / `CircuitId` / `Zkir` / `ProverKey` /
//!   `VerifierKey` / `ZkConfig` / `TxStatus` / `SegmentStatus`).

pub mod callbacks;
pub mod chain;
pub mod chain_state;
pub mod contract;
pub mod contract_modules;
pub mod maintenance;
pub mod presented;
pub mod session;
pub mod providers;
pub mod runtime_value;
pub mod types;
pub mod witnesses;

use napi_derive::napi;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
