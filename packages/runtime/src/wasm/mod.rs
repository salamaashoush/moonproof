//! wasm-bindgen bridge — exposes the wasm-friendly runtime surface
//! (introspection, IR-driven executor, `RuntimeValue` marshaling,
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
pub mod walker;
pub mod witnesses;
pub mod zswap_local;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The largest integer a JS number holds exactly, `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// A JS number as an `i64`, truncated toward zero; an error when it is
/// not finite or lies outside the safe-integer range.
pub(crate) fn number_to_i64(n: f64, what: &str) -> Result<i64, JsValue> {
    let truncated = n.trunc();
    if !(truncated.is_finite() && truncated.abs() <= 9_007_199_254_740_991.0) {
        return Err(JsValue::from_str(&format!(
            "{what}: {n} is not a safe integer"
        )));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "integral and within ±(2^53 - 1), so exact in i64"
    )]
    let whole = truncated as i64;
    Ok(whole)
}

/// An `i64` as a JS number; an error past the safe-integer range, where
/// the number would round.
pub(crate) fn i64_to_number(v: i64, what: &str) -> Result<f64, JsValue> {
    if v.unsigned_abs() > MAX_SAFE_INTEGER {
        return Err(JsValue::from_str(&format!(
            "{what}: {v} is past Number.MAX_SAFE_INTEGER"
        )));
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "within ±(2^53 - 1), which f64 represents exactly"
    )]
    let number = v as f64;
    Ok(number)
}

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
