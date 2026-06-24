//! Wallet surface — abstractions, HD derivation, addresses, value types.
//!
//! Each sub-module mirrors a Rust file in `moonproof_wallet`:
//!
//! - [`abstractions`] ↔ `moonproof_wallet::abstractions` (`NetworkId`,
//!   `ProtocolVersion`, `SyncProgress`, `WalletSeed`)
//! - [`hd`] ↔ `moonproof_wallet::hd` (`HDWallet`, Role, `SecretKey`;
//!   the `AccountKey<'_>`/`RoleKey<'_>` lifetime-borrowed intermediates
//!   collapse to a flat `derive(account, role, index)` API since `UniFFI`
//!   can't model lifetimes)
//! - [`address`] ↔ `moonproof_wallet::address` (`MidnightBech32m` and
//!   the specific shielded / unshielded / dust address types)
//! - [`types`] ↔ `moonproof_wallet::types` (`TokenType`, `SimpleCoin`,
//!   `TransactionCostModel`; `Amount` (i128) marshals natively under
//!   proc-macros)

pub mod abstractions;
pub mod address;
pub mod balancer;
pub mod dust;
pub mod dust_balances;
pub mod dust_ledger;
pub mod dust_recipes;
pub mod dust_sync;
pub mod facade;
pub mod facade_registration;
pub mod facade_submission;
pub mod facade_swap;
pub mod facade_sync;
pub mod facade_transfer;
pub mod hd;
pub mod midnight_keys;
pub mod network;
pub mod proving;
pub mod shielded;
pub mod shielded_balances;
pub mod shielded_ledger;
pub mod shielded_sync;
pub mod testing;
pub mod types;
pub mod unshielded;
pub mod unshielded_sync;
