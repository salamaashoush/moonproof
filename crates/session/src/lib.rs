//! Shared session helpers used by the moonproof CLI and console.
//!
//! Both the `moonproof` binary and the embedded REPL crate need the
//! same plumbing: locate a network preset, unlock a keystore, derive
//! the wallet, sync against the indexer, then drive contract calls.
//! Keeping that plumbing in a dedicated crate avoids a dependency
//! cycle between the CLI binary and the console library, and lets
//! downstream Rust dApps drop the same helpers in without pulling
//! the CLI's clap surface.
//!
//! Re-exports `moonproof_config::paths::Scope` at the crate root so
//! the keystore and config-path helpers can refer to it as
//! `crate::Scope` regardless of which downstream crate ultimately
//! pulls them in.

pub mod contract_args;
pub mod deploy;
pub mod deployments;
pub mod session;
pub mod signer;
pub mod wallet;

pub use moonproof_config::paths::Scope;
