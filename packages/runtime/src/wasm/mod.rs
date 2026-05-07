//! wasm-bindgen bridge — exposes the wasm-friendly runtime surface
//! (introspection, IR-driven executor, RuntimeValue marshaling,
//! contract state, sync ledger readers, witness callbacks) to
//! browsers via `wasm32-unknown-unknown`. Mirrors `crate::napi`
//! exactly: same names, same semantics, generated TS works on both
//! backends.

use wasm_bindgen::prelude::*;

pub mod compact_types;
pub mod contract_state;
pub mod executable;
pub mod ir;
pub mod ledger;
pub mod runtime_state;
pub(crate) mod runtime_value;
pub mod state;
pub mod types;
pub mod walker;
pub mod witnesses;
pub mod zswap_local;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
