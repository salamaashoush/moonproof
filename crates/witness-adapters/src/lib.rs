//! Witness backends for the IR-driven runtime.
//!
//! Three flavors:
//!
//! - [`ConstantWitnesses`] — in-process constant table.  The host
//!   passes `(name, value)` pairs; every `invoke(name, _, ps)` returns
//!   the table's `value` and threads `ps` through unchanged.  Covers
//!   "witness reads private state, doesn't mutate it" — the registry,
//!   bboard, and identity-registry secret-key witnesses.
//!
//! - [`ScriptWitnesses`] — child-process witness backend speaking a
//!   JSON-line stdio protocol.  One JSON request per witness call on
//!   stdin, one JSON response on stdout.  Same protocol shape that
//!   `codegen-core::CodeGenRequest` reserves so the cross-language
//!   story stays consistent.
//!
//! - [`CdylibWitnesses`] — dlopen'd cdylib exposing
//!   `extern "C" fn moonproof_witness(name, name_len, args_json,
//!   args_len, ps_json, ps_len, out, out_cap) -> u32`.  Same JSON-in /
//!   JSON-out contract — useful when a host language can produce a
//!   shared library (Rust, Go, Swift, .NET) and a child-process round
//!   trip is too expensive.

mod cdylib;
mod constant;
mod script;

pub use cdylib::CdylibWitnesses;
pub use constant::ConstantWitnesses;
pub use script::ScriptWitnesses;
