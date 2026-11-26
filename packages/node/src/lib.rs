#![deny(clippy::all)]

//! `@moonproof/node`: one addon for Node and Bun over the moonproof core.
//!
//! - Contracts and chains: [`chain`] (the simulator and network chains,
//!   contracts, receipts), [`session`] (wallet, network, transaction and
//!   project operations), and the provider pipeline ([`callbacks`],
//!   [`providers`], [`contract_modules`], [`maintenance`], [`types`]).
//! - [`wallet`]: HD derivation, addresses, key material, sub-wallet state.
//! - [`proof`]: the prover.
//! - [`indexer`]: indexer queries and subscriptions.
//!
//! Generated contract code depends on `@moonproof/runtime` alone; this
//! addon is the host side.

#[cfg(feature = "backend-napi")]
pub mod callbacks;
#[cfg(feature = "backend-napi")]
pub mod chain;
#[cfg(feature = "backend-napi")]
pub mod chain_state;
#[cfg(feature = "backend-napi")]
pub mod contract;
#[cfg(feature = "backend-napi")]
pub mod contract_modules;
#[cfg(feature = "backend-napi")]
pub mod indexer;
#[cfg(feature = "backend-napi")]
pub mod maintenance;
#[cfg(feature = "backend-napi")]
pub mod presented;
#[cfg(feature = "backend-napi")]
pub mod proof;
#[cfg(feature = "backend-napi")]
pub mod providers;
#[cfg(feature = "backend-napi")]
pub mod runtime_value;
#[cfg(feature = "backend-napi")]
pub mod session;
#[cfg(feature = "backend-napi")]
pub mod types;
#[cfg(feature = "backend-napi")]
pub mod wallet;
#[cfg(feature = "backend-napi")]
pub mod witnesses;

#[cfg(feature = "backend-wasm")]
pub mod browser;
mod shared;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[cfg(feature = "backend-napi")]
#[napi_derive::napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
