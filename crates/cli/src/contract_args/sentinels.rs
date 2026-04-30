//! Sentinel resolution surface.
//!
//! Sentinels are `@`-prefixed tokens that the encoder substitutes at
//! call time:
//!
//! - `@wallet`                 — caller's coin / enc / signing key
//! - `@wallet:<keystore>`      — same but for a named keystore
//! - `@keystore:<name>`        — alias of `@wallet:<name>`
//! - `@contract:<name>`        — `ContractAddress` for the named
//!   deployed contract on the current network
//! - `@contract:<name>@<network>` — explicit network override
//! - `@now`                    — chain-tip Timestamp (u64 seconds)
//! - `@hex32:<value>`          — pad-to-32-bytes hex shorthand
//! - `@nonce`                  — fresh 32-byte random nonce
//! - `@domain:<label>`         — sha256(label) right-padded
//! - `@bech32:<addr>`          — decode bech32 → coin/contract bytes
//!
//! The encoder doesn't care where the resolution comes from — it
//! depends on the [`SentinelContext`] trait.  Production callers wire
//! it to the unlocked keystore + deployment cache; tests use
//! [`NoSentinels`] which fails on every sentinel lookup.

use moonproof_runtime_ir::ir::TypeDescriptor;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum SentinelError {
    #[error("unknown sentinel `{0}` — see `moonproof contract call --help`")]
    Unknown(String),
    #[error("sentinel `{0}` not supported in this context: {1}")]
    Unsupported(String, String),
    #[error("malformed sentinel `{0}`: {1}")]
    Malformed(String, String),
    #[error("sentinel `{name}` failed: {reason}")]
    Resolve { name: String, reason: String },
}

/// Result of resolving a sentinel: a JSON value shaped like the
/// surrounding `TypeDescriptor` expects.  Concrete shapes:
///
/// - `Bytes<32>` field → hex string
/// - `Struct{ZswapCoinPublicKey,..}` → `{"bytes": "<hex>"}`
/// - `Struct{ContractAddress,..}` → `{"bytes": "<hex>"}`
/// - `Uint{..}` → number / decimal string (used for `@now`)
#[derive(Debug, Clone)]
pub struct ResolvedSentinel(pub Value);

/// Host context resolving sentinels to JSON values typed against the
/// surrounding descriptor.
pub trait SentinelContext: Send + Sync {
    /// Resolve a single `@…` sentinel against the surrounding type.
    /// `raw` is the full sentinel text including the leading `@`.
    fn resolve(
        &self,
        raw: &str,
        descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError>;
}

/// Sentinel context that fails on every lookup — for tests and
/// situations where sentinels must not be expanded.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSentinels;

impl SentinelContext for NoSentinels {
    fn resolve(
        &self,
        raw: &str,
        _descriptor: &TypeDescriptor,
    ) -> std::result::Result<ResolvedSentinel, SentinelError> {
        Err(SentinelError::Unsupported(
            raw.to_owned(),
            "no sentinel context wired (this command path runs without a wallet/cache)".into(),
        ))
    }
}
