//! wasm-bindgen bridge — exposes the wasm-friendly runtime surface
//! to browsers (no WASI threads; pure `wasm32-unknown-unknown`).
//!
//! Currently a minimal stub — `version()` only. Subsequent commits
//! port the napi surface (ir / runtime_value / state / types) to
//! wasm-bindgen alongside the napi versions.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// Returns the package version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
