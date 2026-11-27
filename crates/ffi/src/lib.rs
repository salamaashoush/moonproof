#![recursion_limit = "256"]
//! UniFFI-driven Moonproof bindings.
//!
//! Surface is declared via `UniFFI` proc-macros (`#[uniffi::export]`,
//! `#[derive(uniffi::Record)]`, `#[derive(uniffi::Enum)]`,
//! `#[derive(uniffi::Object)]`, `#[derive(uniffi::Error)]`,
//! `#[uniffi::export(callback_interface)]`) — there is no `.udl` file.
//! The host-language bindings are produced by running
//! `uniffi-bindgen --library` against the cdylib; the bindgen reads the
//! crate's embedded metadata so Python / Kotlin / Swift / Ruby / Go / C#
//! all see the same surface.
//!
//! Module layout:
//!
//! - [`error`] — every FFI-facing error enum (Prover, Wallet, Node,
//!   Indexer, Signing). Each one mirrors its underlying Rust error
//!   variant set so hosts can react with the same granularity they'd
//!   have in pure Rust.
//! - [`keystore`] — opaque `SecretBytes` handle + `SigningProvider`
//!   callback interface. Secret types cross the FFI
//!   boundary", secrets cross as opaque interfaces, never as records or
//!   raw `bytes`.
//! - [`prover`] — `Prover`, `IrSource`, `ProofResult`. Sync helpers plus
//!   async `prove_preimage` / `fetch_srs`.
//! - [`wallet`] — abstractions (`NetworkId` / `ProtocolVersion` / etc), HD
//!   derivation, addresses (Bech32m + the specific shielded / unshielded
//!   / dust variants), value types (`TokenType` / `SimpleCoin` /
//!   `TransactionCostModel`).
//! - [`indexer`] — read-only HTTP indexer client + the offset enums and
//!   record types for blocks / transactions / contract actions.
//! - [`node`] — Polkadot-backed Midnight node client + the lifecycle
//!   event stream.

uniffi::setup_scaffolding!("moonproof");

// Runtime-side surface (IrExecutable, RuntimeValue, ContractStateHandle,
// walker / ledger / compact_types) and the lifecycle SDK (providers,
// wallet, prover, keystore, node + indexer clients, contract lifecycle)
// live in this one crate so every host language sees a single
// `moonproof` module.

pub mod builtin_providers;
pub mod chain_state;
pub mod compact_crypto;
pub mod compact_types;
pub mod contract;
pub mod contract_modules;
pub mod contract_state;
pub mod error;
pub mod indexer;
pub mod indexer_queries;
pub mod indexer_subscriptions;
pub mod ir_executable;
pub mod keystore;
pub mod ledger;
pub mod maintenance;
pub mod node;
pub mod prover;
pub mod providers;
mod rt;
pub mod runtime_ir;
pub mod runtime_value;
pub mod state_fold;
pub mod testkit;
pub mod types;
pub mod walker;
pub mod wallet;
pub mod witnesses;
pub mod zswap_local;

pub use error::RuntimeError;
pub use ir_executable::IrExecutable;
pub use runtime_ir::RuntimeIrHandle;
pub use runtime_value::{RuntimeValue, RuntimeValueEntry};
pub use witnesses::{WitnessInvocation, Witnesses};

// ---------------------------------------------------------------------------
// Crate-root namespace functions. UniFFI exposes these as plain free
// functions on the host (e.g. `moonproof.moonproof_version()` in Python).
// ---------------------------------------------------------------------------

/// Cargo `CARGO_PKG_VERSION` of `moonproof-ffi`.
#[uniffi::export]
#[must_use]
pub fn moonproof_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Proof versions this build supports. Mirrors the proof-server's
/// `GET /proof-versions` response shape.
#[uniffi::export]
#[must_use]
pub fn proof_versions() -> Vec<String> {
    vec!["V2".to_owned()]
}
