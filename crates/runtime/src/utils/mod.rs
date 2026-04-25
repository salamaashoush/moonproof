//! Port of `@midnight-ntwrk/midnight-js-contracts/src/utils/`.
//!
//! Two submodules:
//! - [`zswap_utils`] — encryption-public-key resolution, zswap offer
//!   construction from a local state.
//! - [`ledger_utils`] — ledger-type translators that turn an executed
//!   circuit's result into a `ContractDeploy` / `ContractCallPrototype`
//!   and embed those in a `Transaction`.

pub mod ledger_utils;
pub mod zswap_utils;
