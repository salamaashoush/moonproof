//! UniFFI bindings for `moonproof-runtime`.
//!
//! This crate is the runtime-side of the moonproof multi-language
//! bridge. Surface mirrors `@moonproof/runtime` (the napi/wasm bridge
//! at `packages/runtime`) for non-JS hosts:
//!
//! - [`runtime_value`] — `RuntimeValue` enum + reverse converter.
//! - [`types`]         — `PrivateStateId` / `BlockHash` / etc. records.
//! - [`witnesses`]     — `Witnesses` callback interface (host-supplied
//!   witness dispatcher).
//! - [`runtime_ir`]    — `RuntimeIrHandle` introspection over a parsed
//!   `runtime-ir.cbor`.
//! - [`compact_types`] — Generic-erased Compact storage views (Map / Set
//!   / List / MerkleTree projections).
//! - [`zswap_local`]   — `CompactZswapLocalState` per-execution view.
//! - [`walker`]        — `AtomBuffer` + walker / encoder / decoder fns.
//! - [`ledger`]        — `StateValueHandle` + `field_at` /
//!   `project_atoms_as_json`.
//! - [`contract_state`] — `ContractStateHandle` + typed `read_*_field`
//!   readers.
//! - [`ir_executable`] — `IrExecutable` Object — sync ctor +
//!   `initialize` / `execute_circuit` async methods.
//! - [`state`]         — Hex codec free fns (`decode_contract_state_hex`
//!   / `encode_contract_state_hex` / `address_to_hex` / etc.).
//! - [`runtime_state`] — `ContractRuntimeState` indexer-driven state
//!   tracker.
//!
//! Host-language bindings are produced by the companion `uniffi-bindgen`
//! binary (`src/bin/uniffi-bindgen.rs`) reading the cdylib's embedded
//! metadata. Invoke as
//! `cargo run -p moonproof-runtime-ffi --bin uniffi-bindgen -- generate
//! --library target/release/libmoonproof_runtime_ffi.so --language
//! python -o target/uniffi/python`.

uniffi::setup_scaffolding!();

pub mod compact_types;
pub mod contract_state;
pub mod error;
pub mod ir_executable;
pub mod ledger;
pub mod runtime_ir;
pub mod runtime_state;
pub mod runtime_value;
pub mod state;
pub mod types;
pub mod walker;
pub mod witnesses;
pub mod zswap_local;

// Crate-root re-exports — sibling cdylibs (e.g. `moonproof-sdk-ffi`)
// reach for these via `uniffi::use_remote_type!(moonproof_runtime_ffi::T)`,
// which expects the top-level path `moonproof_runtime_ffi::T`.
pub use error::RuntimeError;
pub use ir_executable::IrExecutable;
pub use runtime_ir::RuntimeIrHandle;
pub use runtime_value::{RuntimeValue, RuntimeValueEntry};
pub use witnesses::{WitnessInvocation, Witnesses};

/// Cargo `CARGO_PKG_VERSION` of `moonproof-runtime-ffi`.
#[uniffi::export]
#[must_use]
pub fn moonproof_runtime_ffi_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
