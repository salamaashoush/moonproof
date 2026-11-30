#![recursion_limit = "256"]
//! Wasm-friendly Compact contract runtime core — IR walker, IR
//! executor, contract state, and the runtime value type.
//!
//! Pure compute. No network, no disk, no proving. The lifecycle layer
//! (deploy / call / maintenance / submission / providers) lives in
//! the [`moonproof_contracts`] crate, which depends on this one.
//!
//! # What lives here
//!
//! - [`ir`] — descriptor walker, interpreter, witnesses, vm-decode.
//! - [`walker`] — storage-shape readers (Cell / Map / Set / List /
//!   `MerkleTree` / `HistoricMerkleTree`).
//! - [`ir_executable`] — IR-driven circuit executor.
//! - [`cross_contract`] — call trees: circuits that call circuits of
//!   other deployed contracts.
//! - [`executable`] — executor inputs/outputs (`CircuitCallContext`,
//!   `ConstructorContext`, `ExecuteCircuitResult`, `InitializeResult`).
//! - [`state`] — [`state::ContractRuntimeState`] struct + accessors.
//!   Indexer-driven fold lives in [`moonproof_contracts::state_fold`].
//! - [`ledger`] — [`ledger::AtomBuffer`] + Merkle snapshot types +
//!   the descriptor-aware projector. Async readers live in
//!   [`moonproof_contracts::ledger_readers`].
//! - [`zswap_local`] — `CompactZswapLocalState` + `CompactZswapOutput`,
//!   the per-circuit-execution zswap view consumed by the executor.
//! - [`compact_types`] — typed wrappers (`CompactMap`, `CompactSet`,
//!   `CompactList`, views, `ContractAddress`, `JubjubPoint`, …) for
//!   codegen-emitted contract bindings.

pub mod compact_types;
pub mod coverage;
pub mod cross_contract;
pub mod error;
pub mod executable;
// Re-export `hex` so generated code can reach for `moonproof_runtime::hex`
// without pulling a parallel dep into every scaffolded project.
pub use hex;

// Re-export the IR value crate so codegen-emitted Rust code can refer
// to `::moonproof_runtime::runtime_ir::*` (RuntimeValue, ValueProjectionError,
// ir::TypeDescriptor, etc.) without forcing every scaffolded dapp to
// add `moonproof-runtime-ir` to its Cargo.toml.
pub use moonproof_runtime_ir as runtime_ir;
pub mod ir;
pub mod ir_executable;
pub mod ledger;
pub mod ledger_read;
pub mod state;
pub mod trace;
pub mod types;
pub mod walker;
pub mod zswap_local;

// =====================================================================
// Crate-root re-exports.
// =====================================================================

pub use error::{ContractRuntimeError, Result};
pub use types::{
    BlockHash, CircuitId, CoinPublicKey, EncPublicKey, PrivateStateId, ProverKey, TransactionHash,
    TransactionId, VerifierKey, ZkConfig, Zkir,
};

// Stdlib opaque-projection shapes — codegen targets these for
// `Opaque<'JubjubPoint'>`, `Opaque<'MerkleTreeDigest'>`, etc.
pub use compact_types::{Curve25519Point, JubjubPoint, Secp256k1Point, Secp256r1Point};

pub use executable::{
    CircuitCallContext, ConstructorContext, ExecuteCircuitResult, InitializeResult,
};
pub use ir::descriptor::{decode_aligned_value_full, encode_literal};
pub use ir::error::{IrDriverError, Result as IrResult};
pub use ir::witnesses::{self, NoWitnesses, ScriptedWitnesses, Witnesses};
pub use ir_executable::{IrExecutable, LedgerFieldSchema};

pub use cross_contract::{
    CallTreeOutcome, CallTreeResult, CalleeCall, CalleeContract, CrossContractSession,
};

pub use coverage::{
    AssertCoverage, BranchCoverage, BranchKind, CircuitIrCoverage, EmitCoverage,
    IrCoverageCollector, IrCoverageMap, IrCoverageSnapshot, IrCoverageTotals, LedgerOpCoverage,
};
pub use state::{contract_address_to_hex, ContractRuntimeState};
pub use trace::{ExecutionTrace, TraceEvent, TraceLevel};

pub use zswap_local::{CompactZswapLocalState, CompactZswapOutput};

// Re-export the storage-bound midnight types codegen-emitted code
// reaches for so generated user crates only need a `moonproof-runtime`
// dep, not direct deps on midnight crates.
pub use moonproof_ledger::onchain_runtime::state::ContractState;
pub use moonproof_ledger::storage::db::InMemoryDB;
