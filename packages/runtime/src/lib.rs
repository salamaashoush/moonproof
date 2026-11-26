#![deny(clippy::all)]

//! `@moonproof/runtime` bindings — wasm-friendly contract runtime
//! surface (IR walker, IR-driven circuit executor, `RuntimeValue`
//! marshaling, contract state).
//!
//! Compiles to either an N-API binary (default, `backend-napi`) or
//! a wasm-bindgen module (`backend-wasm`, `--no-default-features`).
//! Cargo features pick the binding flavor; the underlying
//! [`moonproof_runtime`] crate is target-agnostic so the same surface
//! shows up on both.

#[cfg(feature = "backend-napi")]
pub mod napi;

#[cfg(feature = "backend-wasm")]
mod wasm;
