//! NAPI bridge — exposes the wasm-friendly runtime surface
//! (introspection, IR-driven executor, RuntimeValue marshaling,
//! contract state) to Node.

use napi_derive::napi;

pub mod ir;
pub mod runtime_value;
pub mod state;
pub mod types;

pub use runtime_value::NapiRuntimeValue;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
