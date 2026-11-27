//! Single-crate Rust SDK for Midnight Compact dApps powered by Moonproof.
//!
//! Add a single dependency to `Cargo.toml`:
//! ```toml
//! [dependencies]
//! moonproof = "0.1"
//! ```
//! Then import the prelude:
//! ```ignore
//! use moonproof::prelude::*;
//! ```
//!
//! All `moonproof codegen --lang rust` generated modules resolve their runtime,
//! dapp, serde, and test-harness types through `moonproof::__codegen`, so
//! consumer crates never need to depend on internal `moonproof-*` crates.

pub use moonproof_dapp::*;

/// One-line consumer prelude (`use moonproof::prelude::*;`).
pub mod prelude {
    pub use moonproof_dapp::prelude::*;
}

/// Test harness re-exports (`moonproof::test::*`). Enable the `test-simulator`
/// or `test-sandbox` feature in `[dev-dependencies]` for `TestContext`.
pub mod test {
    pub use moonproof_test::*;
}

/// Internal re-exports consumed by `moonproof-codegen` generated Rust modules.
#[doc(hidden)]
pub mod __codegen {
    pub use anyhow;
    pub use moonproof_dapp as dapp;
    pub use moonproof_runtime as runtime;
    pub use moonproof_test as test;
    pub use serde;
}
