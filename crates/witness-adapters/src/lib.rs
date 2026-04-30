//! Witness backends for the IR-driven runtime.
//!
//! Two flavors:
//!
//! - [`ConstantWitnesses`] — in-process constant table.  The host
//!   passes `(name, value)` pairs; every `invoke(name, _, ps)` returns
//!   the table's `value` and threads `ps` through unchanged.  Covers
//!   "witness reads private state, doesn't mutate it" — the registry,
//!   bboard, and identity-registry secret-key witnesses.
//!
//! - [`ScriptWitnesses`] — child-process witness backend speaking a
//!   JSON-line stdio protocol.  One JSON request per witness call on
//!   stdin, one JSON response on stdout.  Stateful (the script keeps
//!   private state in-process across calls), language-agnostic (any
//!   executable that can read/write JSON lines works — Python, Node,
//!   Bash, a compiled Go binary, etc.).
//!
//! `Witnesses` is a public trait, so a host that wants a different
//! backend (in-process Rust closure, dlopen'd cdylib, gRPC, …)
//! implements it directly.

mod constant;
mod script;

pub use constant::ConstantWitnesses;
pub use script::ScriptWitnesses;
