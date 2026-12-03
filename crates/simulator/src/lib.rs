//! Pure-Rust offline simulator stack — ledger + circuit layers.
//!
//! Lets a Compact dApp's tests run `cargo test` without `moonproof
//! dev start` — no node, no indexer, no proof server. Two distinct
//! simulator layers; pick the one that matches the test's scope:
//!
//! ## Layer 1 — [`Simulator`] (ledger replay)
//!
//! Mirror of `midnight-wallet/packages/capabilities/src/simulation/`
//! (`Simulator.ts`). Holds an in-memory
//! [`moonproof_ledger::ledger::structure::LedgerState`] + block history +
//! mempool. Submit pre-built [`moonproof_ledger::ledger::structure::Transaction`]
//! objects; the simulator drains the mempool and applies via
//! `LedgerState::apply`. Used for:
//!
//! - tests that exercise multi-tx flows (deploy + call + transfer);
//! - genesis-mint pre-funding ([`GenesisMint`]);
//! - the on-chain leg of dApp e2e tests (validate that a tx the
//!   wallet built passes `well_formed` and lands in the ledger).
//!
//! ## Layer 2 — [`CircuitSimulator`] (circuit replay)
//!
//! Mirror of TS contract-test harnesses (e.g. `BBoardSimulator` in
//! `example-bboard/contract/src/test/bboard-simulator.ts`). Wraps a
//! single contract instance's `(contract_state, private_state,
//! zswap_local_state, address, coin_pk)` tuple and executes named
//! circuits in place via [`moonproof_runtime::IrExecutable::execute_circuit`].
//! Used for:
//!
//! - unit-testing circuit logic without building any ledger tx;
//! - witness behaviour tests (pass a real witness adapter, assert
//!   the rotated private state shape).
//!
//! ## Module layout
//!
//! - [`state`] / [`block`] / [`mempool`] / [`accessors`] / [`time`] /
//!   [`transition`] — layer-1 primitives.
//! - [`simulator`] — layer-1 driver ([`Simulator`]).
//! - [`genesis`] — [`GenesisMint`] + apply paths (NIGHT / unshielded
//!   custom token / shielded), used by layer 1.
//! - [`circuit`] — layer-2 driver ([`CircuitSimulator`]).
//! - [`strictness`] — strictness presets shared by both layers.
//!
//! ## Example — layer 1 deploy + state assertion
//!
//! ```ignore
//! use moonproof_simulator::{Simulator, StrictnessConfig};
//!
//! let mut sim = Simulator::new("undeployed");
//! sim.apply_unverified_tx(&deploy_tx, block_time)?;
//! assert!(sim.state().ledger.contract.get(&address).is_some());
//! ```
//!
//! ## Example — layer 2 circuit call + state readback
//!
//! ```ignore
//! use moonproof_simulator::CircuitSimulator;
//!
//! let mut sim = CircuitSimulator::deploy(executable, Value::Null).await?;
//! sim.call("increment", Value::Null).await?;
//! let new_state = sim.contract_state();
//! ```

pub mod accessors;
pub mod block;
pub mod cheats;
pub mod circuit;
pub mod diff;
pub mod error;
pub mod genesis;
pub mod invariant;
pub mod ledger_inspect;
pub mod mempool;
pub mod profiler;
pub mod simulator;
pub mod state;
pub mod strictness;
pub mod time;
pub mod transition;
pub mod verify;
pub mod witness;
pub mod world;

pub use cheats::{
    Coverage, CoverageHit, CoverageStats, ExpectedRevert, FuzzConfig, FuzzOutcome, FuzzReport,
    LedgerSnapshot, RosterReport, Snapshot,
};
pub use circuit::CircuitSimulator;
pub use diff::{diff_ledger, event_count, has_event_matching, FieldChange, StateDiff};
pub use error::{Result, SimulatorError};
pub use genesis::GenesisMint;
pub use invariant::{
    ActionRecord, InvariantConfig, InvariantDirective, InvariantDriver, InvariantFailure,
    InvariantReport, InvariantSuite,
};
pub use ledger_inspect::{
    decode_aligned_value_by_descriptor, inspect_ledger, read_ledger_field, LedgerValue,
};
pub use profiler::{CallSample, CircuitProfile, SimProfiler};
pub use simulator::{default_genesis_pools, Simulator};
pub use state::{
    Block, BlockInfo, BlockProductionRequest, BlockTransaction, PendingTransaction,
    ReadyTransaction, SimTransaction, SimulatorState,
};
pub use strictness::StrictnessConfig;
#[cfg(all(feature = "zkir-check", not(feature = "ledger8")))]
pub use verify::ZkirVerifier;
pub use verify::{
    assert_privacy_clean, assert_privacy_clean_with_options, audit_contract,
    audit_contract_with_options, AuditReport, AuditRule, ContractAuditReport, Severity, SinkKind,
    StaticAuditOptions, StaticFinding, ZkirCheckReport,
};
pub use witness::{DynamicWitnesses, WitnessCall, WitnessSnapshot};
pub use world::{SimWorld, WorldCallResult, WorldSnapshot};
