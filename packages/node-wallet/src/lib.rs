#![deny(clippy::all)]
#![allow(clippy::needless_pass_by_value)]

//! Moonproof node-wallet — NAPI-RS bindings for [`moonproof_wallet`].
//!
//! Mirrors the FFI surface declared in `crates/sdk-ffi/src/wallet/*`
//! across the Node-side API. Module layout matches the wallet crate:
//!
//! - [`abstractions`] — NetworkId, ProtocolVersion, SyncProgress.
//! - [`types`] — TokenType, SimpleCoin, TransactionCostModel,
//!   parseAmount.
//! - [`address`] — full Bech32m address family (shielded /
//!   unshielded / dust + the ShieldedCoinPublicKey /
//!   ShieldedEncryptionPublicKey / ShieldedEncryptionSecretKey
//!   variants).
//! - [`hd`] — BIP32/BIP44 derivation, Role enum, RoleSecretKey.
//! - [`midnight_keys`] — ZswapSecretKeys, DustSecretKey,
//!   DustPublicKey, DustParameters.
//!
//! Sub-wallet state machines, facade composition, balancer, testing
//! helpers, proving bridge, and ledger adapters land in subsequent
//! modules.

pub mod abstractions;
pub mod address;
pub mod connected;
pub mod facade;
pub mod hd;
pub mod midnight_keys;
pub mod network;
pub mod proving;
pub mod state;
pub mod testing;
pub mod types;

use napi_derive::napi;

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
