//! The contract environment a test, a script or a REPL drives, in any
//! language.
//!
//! A [`Chain`] deploys contract [`Artifact`]s, calls their circuits as a
//! named [`Account`], reads their ledger fields as typed
//! [`RuntimeValue`]s and, where the chain allows, moves time and rolls
//! state back. Values cross this API as `RuntimeValue`s; each language
//! binding converts to its own types once, at its edge.
//!
//! The in-process chain executes circuits directly, without proofs,
//! fees or a node: a test runs in milliseconds.

mod account;
mod artifact;
mod chain;
mod contract_chain;
mod coverage;
mod effects;
mod error;
mod events;
pub mod expect;
mod ledger;
#[cfg(feature = "network")]
mod network;
pub mod present;
mod project;
pub mod verify;

pub use account::Account;
pub use project::Project;
pub use artifact::{Artifact, ArtifactSummary};
pub use coverage::{CircuitCoverage, Coverage, Outcome};
pub use chain::{Batch, CallOutcome, CalleeOutcome, Chain, ContractId, Snapshot, Submitted, Witnesses};
pub use contract_chain::ContractChain;
#[cfg(feature = "network")]
pub use network::{NetworkChain, RngSource};
pub use effects::{bytes32, BalanceChange, CallEffects, ClaimedCall, Holder, Token};
pub use events::Event;
pub use error::{Error, Result};
pub use ledger::read as read_ledger_field;
pub use moonproof_runtime_ir::RuntimeValue;
