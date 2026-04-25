//! Runtime interpreter that drives `moonproof-runtime`'s
//! [`ContractExecutable`] trait from a [`runtime-ir.json`] IR and a
//! host-supplied [`Witnesses`] callback.
//!
//! [`runtime-ir.json`]: https://github.com/salamaashoush/compact/blob/feat/json-ir-emitter/doc/runtime-ir.md
//!
//! # What this crate is
//!
//! Hand-written `ContractExecutable` impls (e.g.
//! `crates/runtime/src/executables/registry.rs`) translate a Compact
//! contract's compiled VM op sequences into Rust by hand. That works
//! but it's per-contract code that has to be written for every
//! contract a Rust runtime wants to deploy.
//!
//! [`IrExecutable`] does the same job *generically*: it takes a parsed
//! [`moonproof_runtime_ir::RuntimeIr`] (deserialized from a
//! `runtime-ir.json` file emitted by the patched compactc fork — see
//! the [doc spec](https://github.com/salamaashoush/compact/blob/feat/json-ir-emitter/doc/runtime-ir.md))
//! and a host-supplied [`Witnesses`] callback, and implements
//! `ContractExecutable` by walking the IR's Statement / Expression body
//! at runtime.
//!
//! # Scope today (registry-shape contracts)
//!
//! The interpreter currently handles the construct set used by
//! moonproof's `RegistryExecutable`-shape contracts (the closest
//! reference to OwlID's three production registries — issuer,
//! revocation, identity). That includes:
//!
//! - `Statement::Seq`, `Statement::Const`, `Statement::Expr`
//! - `Expression::Var`, `Expression::Literal`, `Expression::Call`
//!   (witness invocations only — calls to other circuits are a
//!   future extension), `Expression::AdtOp` (with literal field-paths
//!   and `vmref-expr` substitution for arg values), `Expression::EltRef`
//! - VM ops: `push`, `idx`, `addi`, `subi`, `ins`, `popeq`, `pop`, `dup`,
//!   `swap`, `lt`, `eq`, `member`, `concat`, `rem`, `size`, `noop`
//! - State values: `null`, `cell` (with literal value), `array`
//! - Constructor: `initial-state` (skeleton tree), `register-operations`
//!   (provable circuit names), `init-ops` (per-field `resetToDefault`
//!   sequences)
//!
//! Constructs the registry shape doesn't exercise — kernel ops on the
//! magic `Kernel` ADT (mint/vault), shielded coin emission, off-chain
//! crypto helpers (`coin-commit`, `leaf-hash`), `MerkleTree` /
//! `HistoricMerkleTree` operations beyond the basic insert/root —
//! return [`IrDriverError::Unimplemented`] with a clear pointer at the
//! unhandled IR node. The contract surface this crate covers is
//! deliberately the OwlID-replacement minimum first; mint/vault
//! support is the next slice.
//!
//! # Architectural rule
//!
//! The interpreter is the **only** place IR semantics turn into Rust
//! VM op execution. The rest of moonproof never reaches in here: the
//! runtime crate calls `ContractExecutable::execute_circuit`, which is
//! `IrExecutable::execute_circuit`, which is the interpreter loop.
//! This matches RFC 0001 §6 (Rust core, thin wrappers) — the
//! interpreter IS the algorithm; everything above it is dispatch.

#![allow(clippy::too_many_lines, clippy::missing_panics_doc)]

mod descriptor;
mod error;
mod executable;
mod interp;
mod state_value;
mod value;
mod vm_decode;
pub mod witnesses;

pub use descriptor::{decode_aligned_value_full, encode_literal};
pub use error::{IrDriverError, Result};
pub use executable::IrExecutable;
pub use witnesses::{NoWitnesses, Witnesses};
