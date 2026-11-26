//! Layered moonproof.toml schema + resolver + contract graph.
//!
//! Single source of truth for configuration types, shared between
//! the CLI, codegen build scripts, and any downstream Rust tooling
//! that needs to read the same `[contracts.*]` / `[networks.*]` /
//! `[dev.*]` tables the CLI consumes.
//!
//! ## Modules
//!
//! - [`schema`] — strongly-typed mirror of `moonproof.toml`.
//! - [`resolver`] — walks project + user + defaults layers.
//! - [`paths`] — locates config files per scope.
//! - [`edit`] — format-preserving in-place TOML mutations.
//! - [`contracts_graph`] — validate / topo-sort / dependents over
//!   the `[contracts.<name>]` table.

pub mod contracts_graph;
pub mod edit;
pub mod paths;
pub mod resolver;
pub mod schema;

pub use resolver::{resolve, LayerSource, ResolvedConfig};
pub use schema::{
    defaults, AccountSection, CodegenSection, Config, ContractSection, DevSection,
    HarnessOverrideSection, NetworkSection, PrivateStateSection, ProjectSection, WalletSection,
};
