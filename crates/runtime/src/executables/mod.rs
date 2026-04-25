//! Concrete [`ContractExecutable`](crate::executable::ContractExecutable)
//! implementations shipped with the runtime. Each submodule implements
//! one contract.
//!
//! These are hand-written Rust equivalents of what
//! `compactc` emits as JS bindings in the TS SDK — one VM-op sequence
//! per constructor / provable circuit, driven through
//! [`midnight_onchain_runtime::context::QueryContext`].

pub mod counter;
pub mod mint;
pub mod registry;
pub mod vault;

pub use counter::{increment_circuit_id, CounterExecutable};
pub use mint::{mint_circuit_id, MintArgs, MintExecutable};
pub use registry::{increment_by_circuit_id, IncrementByArgs, RegistryExecutable};
pub use vault::{
    deposit_circuit_id, evolve_recipient_nonce, vault_recipient, withdraw_circuit_id, DepositArgs,
    VaultExecutable, WithdrawArgs,
};
