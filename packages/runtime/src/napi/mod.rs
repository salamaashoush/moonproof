//! NAPI bridge — exposes the wasm-friendly runtime surface
//! (introspection, IR-driven executor, RuntimeValue marshaling,
//! contract state, sync ledger readers, witness callbacks) to Node.

use napi_derive::napi;

pub mod compact_types;
pub mod contract_state;
pub mod executable;
pub mod ir;
pub mod ledger;
pub mod runtime_state;
pub mod runtime_value;
pub mod state;
pub mod types;
pub mod walker;
pub mod witnesses;
pub mod zswap_local;

pub(crate) use runtime_value::RuntimeValue;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
