//! Single-source data walker. Turns descriptor + atom buffer into
//! [`moonproof_runtime_ir::RuntimeValue`] for every binding language
//! (Rust, TypeScript via napi/wasm, Swift/Python/etc via uniffi).
//!
//! Replaces the per-language atom walkers that used to live in
//! `codegen-rust-rt`, `codegen-ts-rt`, and the per-emitter inline
//! walkers under `crates/codegen/src/{rust,ts}/atom_walker.rs`.

pub mod atoms;
pub mod error;
pub mod walk;

pub use atoms::AtomCursor;
pub use error::{DecodeError, DecodeResult};
pub use walk::{
    uint_byte_len, walk, walk_cell, walk_counter, walk_historic_merkle_tree, walk_list, walk_map,
    walk_merkle_tree, walk_set,
};
