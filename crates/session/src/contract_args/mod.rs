//! Universal IR-aware argument encoder for `moonproof contract`
//! subcommands and `moonproof deploy` constructor args.
//!
//! The encoder walks each `TypeDescriptor` from the runtime IR and
//! produces a `serde_json::Value` shaped exactly like
//! `moonproof_runtime::ir::interp::encode_literal` accepts. The
//! reverse direction is handled by `decode_aligned_value_full`.
//!
//! User-facing string forms accepted per descriptor variant — see the
//! module-level docs at the top of `encode.rs`.
//!
//! Sentinels (`@wallet`, `@contract:<n>`, `@now`, …) are resolved
//! through the `SentinelContext` trait so the encoder stays free of
//! wallet / network / clock dependencies and remains testable in
//! isolation.

mod encode;
mod sentinels;
mod witness_select;

#[cfg(test)]
mod tests;

pub use encode::{
    encode_argument, encode_arguments, encode_json_argument, render_signature, render_type,
    EncodeError, EncodeOptions,
};
pub use sentinels::{
    CallSentinels, NoSentinels, ResolvedSentinel, SentinelContext, SentinelError, WalletKeys,
};
pub use witness_select::CliWitnesses;
