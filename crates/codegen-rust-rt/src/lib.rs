//! Runtime helpers consumed by the Rust source emitted by
//! `moonproof-codegen` (`Lang::Rust`). Rust analog of compactc's
//! `compact/runtime/src/compact-types.ts`.
//!
//! ## Layering
//!
//! ```text
//!   runtime-ir          IR data types
//!   runtime             on-chain ops + generic ledger readers
//!                       (returns serde_json::Value — language-agnostic)
//!   codegen-core        cross-language type resolver
//!   codegen-rust-rt     ← this crate (Rust-specific runtime helpers)
//!   codegen             multi-language source emitter
//!     rust/             emits calls into runtime::ledger + this crate
//!     ts/               TS analog uses compactc's compact-types.ts
//!     python/, …        each language gets its own *-rt crate
//! ```
//!
//! The on-chain runtime (`moonproof-runtime`) returns
//! `serde_json::Value` from its ledger readers — the canonical
//! language-agnostic intermediate. This crate wraps those values in
//! typed Rust shapes so the source emitted by codegen-rust can
//! return `Result<u64>` / `CompactMap<K, V>` / `Bytes<32>` etc.
//! instead of leaking JSON to the user.
//!
//! Pure data — no I/O, no async, no on-chain coupling. Safe to use
//! anywhere the emitted bindings end up (server-side, NAPI, FFI).

mod atoms;
mod decode;
mod descriptors;
mod types;
mod views;

pub use atoms::AtomCursor;

pub use decode::{
    as_array_n, as_bool, as_enum, as_hex_array, as_hex_vec, as_object, as_string, as_u128, as_u64,
    as_uint, as_vec, decode_map, enum_variant, object_field, tuple_elem, DecodeError,
    DecodeResult,
};
pub use descriptors::{
    decode_contract_address, decode_field, decode_jubjub_point, decode_merkle_tree_digest,
    decode_merkle_tree_path, decode_merkle_tree_path_entry, decode_recipient,
    decode_shielded_coin_info, decode_shielded_coin_recipient, decode_uint,
    decode_zswap_coin_public_key,
};
pub use types::{
    ContractAddress, JubjubPoint, MerkleTreeDigest, MerkleTreePath, MerkleTreePathEntry,
    Recipient, ShieldedCoinInfo, ShieldedCoinRecipient, ZswapCoinPublicKey,
};
pub use views::{
    decode_historic_merkle_tree_view, decode_merkle_tree_view, CompactHistoricMerkleTreeView,
    CompactList, CompactMap, CompactMerkleTreeView, CompactSet,
};
