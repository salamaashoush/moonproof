//! Internal type re-exports used inside this crate. Public-facing
//! re-exports live in [`crate::ir`] / [`crate::chain`].

pub(crate) use moonproof_ledger::coin_structure::contract::ContractAddress;
pub(crate) use moonproof_ledger::onchain_runtime::state::ContractState;
pub(crate) use moonproof_ledger::storage::db::InMemoryDB;
pub(crate) use moonproof_runtime::runtime_ir::RuntimeValue;
