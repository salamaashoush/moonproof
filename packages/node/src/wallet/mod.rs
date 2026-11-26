#![allow(clippy::needless_pass_by_value)]

//! Wallet bindings over [`moonproof_wallet`]: HD derivation, the
//! Bech32m address family, key material, the sub-wallet state machines,
//! the facade, and transfer, swap and dust recipes.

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
