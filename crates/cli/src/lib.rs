//! moonproof CLI library surface — exposes the binary's internal
//! modules so benches and downstream tests can exercise them without
//! shelling out.

pub mod cli;
pub mod commands;
pub mod js;
pub mod logging;
pub mod output;
pub mod pkg;
pub mod toolchain;
pub mod ts_types;

/// Re-export of the harness library so existing call sites and
/// downstream test crates that wrote `moonproof_cli::dev::*` continue
/// to resolve. New code should depend on `moonproof_harness` directly.
pub use moonproof_harness as harness;

/// Re-export of the layered config crate so existing call sites that
/// wrote `crate::config::*` continue to resolve. New code should
/// depend on `moonproof_config` directly.
pub use moonproof_config as config;

/// Re-exports of the shared session crate so existing in-tree
/// imports (`crate::wallet::*`, `crate::contract_args::*`) keep
/// resolving without churning ~50 call sites. New code should depend
/// on `moonproof_session` directly.
pub use moonproof_session::{contract_args, wallet};
