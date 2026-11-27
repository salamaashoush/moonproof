// Send-bound resolution through the deeply-nested hyper / midnight
// futures hits the default recursion limit; raise it.
#![recursion_limit = "256"]

//! Ergonomic test harness for moonproof contracts.
//!
//! The painful 120-line wiring (sandbox bring-up, indexer block
//! wait, genesis test wallet, dust accrual wait, verifier-key map,
//! `DeployOptions` / `CallOptions`, `query_full` + typed ledger
//! decode) collapses into:
//!
//! ```ignore
//! #[moonproof::test(layer = "sandbox")]
//! async fn increment_advances_round(mut ctx: TestContext) {
//!     let mut counter = ctx.deploy::<Counter<DefaultCounterWitnesses>>().await?;
//!     assert_eq!(counter.ledger().round()?, 0);
//!     counter.increment().await?;
//!     assert_eq!(counter.ledger().round()?, 1);
//! }
//! ```
//!
//! ## Feature flags
//!
//! - **default** (none) — exposes the trait surface the codegen-
//!   emitted contract bindings bind against (`Contract`, `Deployed`,
//!   `impl_calls!`, `ExpectedRevert`, `Signer`). User crates list
//!   `moonproof-test` under `[dependencies]` so the contracts module
//!   compiles in production builds without pulling docker.
//! - **`sandbox`** — pulls in `moonproof-harness` + the wallet/dapp
//!   stack and exposes `TestContext`. User crates opt in via
//!   `[dev-dependencies] moonproof-test = { features = [\"sandbox\"] }`.

mod cheats;
mod contract;
mod deployed;
mod error;
mod macros;
mod signer;
mod types;

#[cfg(any(feature = "simulator", feature = "sandbox"))]
mod context;
#[cfg(feature = "sandbox")]
mod sandbox;
#[cfg(feature = "simulator")]
mod simulator;

pub use cheats::ExpectedRevert;
#[cfg(feature = "simulator")]
pub use cheats::{FuzzConfig, FuzzOutcome, FuzzReport};
pub use contract::Contract;
pub use deployed::Deployed;
pub use error::{Result, TestError};
pub use signer::{Signer, SignerRegistry};

#[cfg(any(feature = "simulator", feature = "sandbox"))]
pub use context::{Layer, TestContext};

pub mod ir {
    //! Runtime-IR + execution surfaces a codegen-emitted `Contract`
    //! impl reaches for. Re-exported here so generated code names
    //! `moonproof_test::ir::IrExecutable` rather than the underlying
    //! crate paths — keeps generated code stable across moonproof
    //! workspace refactors.
    pub use moonproof_runtime::runtime_ir::RuntimeValue;
    pub use moonproof_runtime::IrExecutable;
}

pub mod chain {
    //! Chain-state surfaces a codegen-emitted `Contract::ledger` impl
    //! returns into.
    pub use moonproof_ledger::onchain_runtime::state::ContractState;
    pub use moonproof_ledger::storage::db::InMemoryDB;
}

pub use moonproof_test_macros::test;

#[doc(hidden)]
pub use anyhow as __anyhow;
