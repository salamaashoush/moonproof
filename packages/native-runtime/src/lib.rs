#![deny(clippy::all)]

//! Moonproof native-runtime — NAPI-RS bindings for the contract
//! pipeline runtime.
//!
//! Mirrors `crates/ffi-uniffi/src/{runtime,runtime_ir_introspection,
//! runtime_state,runtime_maintenance,runtime_builtin_providers,
//! runtime_providers}.rs` across the Node-side surface.
//!
//! Module layout matches the FFI-uniffi crate:
//!
//! - [`ir`] — Typed introspection over a parsed `runtime-ir.json`.
//! - [`types`] — Runtime value types + status enums.
//! - [`state`] — ContractRuntimeState + fold + hex codecs.
//! - [`providers`] — Built-in providers + ContractProviders bundle +
//!   ContractProvidersBuilder.
//! - [`maintenance`] — `submit_insert_verifier_key_tx` /
//!   `submit_remove_verifier_key_tx` /
//!   `submit_replace_authority_tx` + `MaintenanceFeeBalancingConfig`
//!   + `ttl_one_hour_secs` + `contract_address_to_hex`.
//! - [`bundled`] — typed `Deployed*` handles for the four shipped
//!   reference contracts (Counter / Registry / Mint / Vault).

// pub mod bundled; // removed during Phase 4 — needs rewrite vs IrExecutable<W> JSON-arg API
pub mod callbacks;
pub mod entry_points;
pub mod ir;
pub mod maintenance;
pub mod providers;
pub mod state;
pub mod types;

use napi_derive::napi;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
