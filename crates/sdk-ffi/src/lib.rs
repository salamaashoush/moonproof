//! UniFFI-driven Moonproof bindings.
//!
//! Surface is declared via UniFFI proc-macros (`#[uniffi::export]`,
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
//!   callback interface. Per RFC 0001 §"Secret types across the FFI
//!   boundary", secrets cross as opaque interfaces, never as records or
//!   raw `bytes`.
//! - [`prover`] — `Prover`, `IrSource`, `ProofResult`. Sync helpers plus
//!   async `prove_preimage` / `fetch_srs`.
//! - [`wallet`] — abstractions (NetworkId / ProtocolVersion / etc), HD
//!   derivation, addresses (Bech32m + the specific shielded / unshielded
//!   / dust variants), value types (TokenType / SimpleCoin /
//!   TransactionCostModel).
//! - [`indexer`] — read-only HTTP indexer client + the offset enums and
//!   record types for blocks / transactions / contract actions.
//! - [`node`] — Polkadot-backed Midnight node client + the lifecycle
//!   event stream.

uniffi::setup_scaffolding!();

// SDK lifecycle entry points reach for runtime-side types through
// `moonproof_runtime_ffi`'s public path. UniFFI 0.31 emits generic
// `impl<UT> FfiConverter<UT>` impls for `#[derive(uniffi::Record)]` /
// `#[derive(uniffi::Enum)]` / `#[derive(uniffi::Object)]` types, so
// the same type binds against both cdylibs without an explicit
// `use_remote_type!` — host-language bindings get a single class
// shared across modules. Callback-interface traits ride the same way:
// the driver-side scaffolding generated in `runtime-ffi` is visible to
// any consumer crate that names the trait in its public signatures.

pub mod builtin_providers;
pub mod chain_state;
pub mod contract;
pub mod error;
pub mod indexer;
pub mod indexer_queries;
pub mod indexer_subscriptions;
pub mod keystore;
pub mod maintenance;
pub mod node;
pub mod prover;
pub mod providers;
pub mod state_fold;
pub mod types;
pub mod wallet;

// ---------------------------------------------------------------------------
// Crate-root namespace functions. UniFFI exposes these as plain free
// functions on the host (e.g. `moonproof.moonproof_version()` in Python).
// ---------------------------------------------------------------------------

/// Cargo `CARGO_PKG_VERSION` of `moonproof-sdk-ffi`.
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
