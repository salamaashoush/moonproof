#![deny(clippy::all)]

//! Moonproof native-runtime — NAPI-RS bindings for the
//! [`moonproof_runtime_ir`] introspection surface plus the runtime
//! crate's storage-bound state primitives.
//!
//! Mirrors `crates/ffi-uniffi/src/{runtime,runtime_ir_introspection,runtime_state,runtime_maintenance}.rs`.
//!
//! Callback-interface-bound surfaces (the six provider traits, the
//! ContractProvidersBuilder, deploy_from_ir / find_deployed_from_ir,
//! the bundled-contract typed handles, and the submit_*_vk_tx
//! maintenance helpers) live in `crates/ffi-uniffi` — those need a
//! full Tokio runtime and host callback adapters, which is more
//! cleanly modeled with UniFFI's trait-callback bindgen than with
//! NAPI-RS's JsFunction. Hosts that need the contract-pipeline
//! runtime use the UniFFI binding (e.g. `crates/ffi-uniffi`'s
//! Python / Kotlin / Swift / Go / .NET surface).

pub mod ir;
pub mod state;
pub mod types;

use napi_derive::napi;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
