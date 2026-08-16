//! High-level [`Simulator`] driver wrapping [`SimulatorState`].
//!
//! Mirror of midnight-wallet's `Simulator` class — the procedural
//! state-transition functions in [`crate::transition`] /
//! [`crate::mempool`] / [`crate::time`] stay the source of truth;
//! this driver bundles them behind ergonomic methods so most tests
//! don't have to thread state through `let new_state =
//! advance_time(state, ...)` chains.
//!
//! ## Genesis funding
//!
//! Pre-funding test accounts with NIGHT / DUST / shielded balances
//! requires building real ledger transactions (claim-rewards for
//! Night, `ZswapOffer` for shielded mints). That logic lives in the
//! wallet's testing helpers, not the simulator itself —
//! [`Simulator::with_genesis_settings`] gives you a custom-pool
//! starting point, but per-account mints still need to be authored
//! by the caller (see follow-up #15).
//!
//! ## Example
//!
//! ```ignore
//! use moonproof_simulator::Simulator;
//! use moonproof_simulator::strictness::StrictnessConfig;
//!
//! let mut sim = Simulator::new("undeployed");
//! sim.submit(unproven_tx, None);
//! let block = sim.produce_block(StrictnessConfig::default_post_genesis())?;
//! assert!(block.transactions.len() == 1);
//! ```

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{LedgerParameters, LedgerState, MAX_SUPPLY};
use moonproof_ledger::storage::db::InMemoryDB;

use crate::block::next_block_context_from_block;
use crate::error::{Result, SimulatorError};
use crate::mempool::{add_to_mempool, all_mempool_transactions, remove_from_mempool};
use crate::state::{Block, PendingTransaction, SimTransaction, SimulatorState};
use crate::strictness::StrictnessConfig;
use crate::time::advance_time as advance_time_fn;
use crate::transition::process_transactions;

/// Mutable wrapper over [`SimulatorState`]. Owns the state; methods
/// take `&mut self` and update in place.
///
/// `Simulator` is **not** thread-safe — for parallel tests, give
/// each test its own instance. The shared state primitive
/// ([`moonproof_utils::StateCell`]) is the right choice for
/// production runtime code; tests don't need that overhead.
#[derive(Debug)]
pub struct Simulator {
    state: SimulatorState,
}

impl Simulator {
    /// Fresh simulator at block 0 with default
    /// [`LedgerParameters`] and full max-supply pools.
    pub fn new(network_id: impl Into<String>) -> Self {
        Self {
            state: SimulatorState::blank(network_id),
        }
    }

    /// Fresh simulator with custom genesis pool sizes. Mirror of
    /// [`LedgerState::with_genesis_settings`] — useful for tests
    /// that need a non-default reserve / treasury split.
    pub fn with_genesis_settings(
        network_id: impl Into<String>,
        parameters: LedgerParameters,
        locked_pool: u128,
        reserve_pool: u128,
        treasury: u128,
    ) -> Result<Self> {
        let network_id = network_id.into();
        let ledger = LedgerState::<InMemoryDB>::with_genesis_settings(
            network_id.clone(),
            parameters,
            locked_pool,
            reserve_pool,
            treasury,
        )
        .map_err(|e| SimulatorError::Genesis(format!("{e:?}")))?;
        let mut state = SimulatorState::blank(&network_id);
        state.ledger = ledger;
        Ok(Self { state })
    }

    /// Wrap a hand-crafted [`SimulatorState`]. Use when the test
    /// has already constructed an initial state (e.g. via
    /// `midnight-ledger`'s test utilities).
    #[must_use]
    pub fn from_state(state: SimulatorState) -> Self {
        Self { state }
    }

    /// Borrow the underlying state read-only.
    #[must_use]
    pub fn state(&self) -> &SimulatorState {
        &self.state
    }

    /// Move out the underlying state. Useful when handing off to
    /// pure-function code in [`crate::transition`].
    #[must_use]
    pub fn into_state(self) -> SimulatorState {
        self.state
    }

    /// Replace the state. For tests that snapshot/restore.
    pub fn set_state(&mut self, state: SimulatorState) {
        self.state = state;
    }

    /// Mutable borrow of the underlying state. Pub-crate so
    /// adjacent simulator modules (e.g. [`crate::genesis`]) can
    /// thread system-level mutations without going through a
    /// public clone-and-set round-trip.
    pub(crate) fn state_mut(&mut self) -> &mut SimulatorState {
        &mut self.state
    }

    // --- Mempool -------------------------------------------------------

    /// Push a tx onto the mempool. Optional per-tx strictness
    /// overrides the default applied at block-production time.
    pub fn submit(&mut self, tx: SimTransaction, strictness: Option<StrictnessConfig>) {
        let pending = PendingTransaction {
            tx: std::sync::Arc::new(tx),
            strictness,
        };
        let prev = std::mem::replace(&mut self.state, SimulatorState::blank("placeholder"));
        self.state = add_to_mempool(prev, pending);
    }

    /// Drop transactions from the mempool. No-op for unknown entries.
    pub fn forget(&mut self, txs: &[crate::state::ReadyTransaction]) {
        let prev = std::mem::replace(&mut self.state, SimulatorState::blank("placeholder"));
        self.state = remove_from_mempool(prev, txs);
    }

    /// Pending mempool transactions count.
    #[must_use]
    pub fn mempool_size(&self) -> usize {
        self.state.mempool.len()
    }

    // --- Block production ----------------------------------------------

    /// Drain every mempool tx into a single block, applying each
    /// against the running ledger. Returns the produced block.
    /// Mempool is cleared on success.
    pub fn produce_block(&mut self, default_strictness: StrictnessConfig) -> Result<Block> {
        let request = all_mempool_transactions(&self.state, 0.0, default_strictness);
        let block_time = self.state.current_time;
        let block_context =
            next_block_context_from_block(self.state.blocks.last(), block_time);
        let (block_txs, new_ledger) = process_transactions(
            &self.state.ledger,
            &request.transactions,
            &block_context,
            block_time,
        )?;
        let block_number = self.state.blocks.last().map_or(0, |b| b.number) + 1;
        let block = Block {
            number: block_number,
            hash: block_context.parent_block_hash,
            timestamp: block_time,
            transactions: block_txs,
        };
        let processed_txs = request.transactions.clone();
        let mut state = std::mem::replace(&mut self.state, SimulatorState::blank("placeholder"));
        state.ledger = new_ledger;
        // Drop processed entries before pushing the block (block
        // owns the per-tx outcomes already).
        state = remove_from_mempool(state, &processed_txs);
        // Cheap clone of the block header for state.blocks; full
        // outcomes live in the returned `block`.
        let block_for_state = Block {
            number: block.number,
            hash: block.hash,
            timestamp: block.timestamp,
            transactions: Vec::new(),
        };
        state.blocks.push(block_for_state);
        self.state = state;
        Ok(block)
    }

    /// Produce an empty block (no mempool drain). Useful for
    /// time-bound tests that need block height / timestamps to
    /// advance without any tx activity.
    pub fn produce_empty_block(&mut self) -> Result<()> {
        let block_time = self.state.current_time;
        let block_context =
            next_block_context_from_block(self.state.blocks.last(), block_time);
        let block_number = self.state.blocks.last().map_or(0, |b| b.number) + 1;
        let block = Block {
            number: block_number,
            hash: block_context.parent_block_hash,
            timestamp: block_time,
            transactions: Vec::new(),
        };
        self.state.blocks.push(block);
        Ok(())
    }

    // --- Time ----------------------------------------------------------

    /// Advance the simulator clock. Block timestamps are unchanged
    /// — call [`Self::produce_empty_block`] after to bake the new
    /// time into a block.
    pub fn advance_time(&mut self, seconds: i64) {
        let prev = std::mem::replace(&mut self.state, SimulatorState::blank("placeholder"));
        self.state = advance_time_fn(prev, seconds);
    }

    /// Current chain time.
    #[must_use]
    pub fn current_time(&self) -> Timestamp {
        self.state.current_time
    }

    /// Current block number.
    #[must_use]
    pub fn current_block_number(&self) -> u64 {
        self.state.blocks.last().map_or(0, |b| b.number)
    }

    // --- Cheatcodes ----------------------------------------------------
    //
    // Layer-1 cheats. See [`crate::cheats`] for the Snapshot type and
    // the layer-2 cheats on [`crate::CircuitSimulator`].

    /// Cheatcode: set the block clock to `ts` directly. Mirror of
    /// Foundry's `vm.warp(ts)`. The next block produced via
    /// [`Self::produce_empty_block`] / [`Self::produce_block`] will
    /// carry this timestamp.
    pub fn warp(&mut self, ts: Timestamp) {
        self.state.current_time = ts;
    }

    /// Cheatcode: produce `n` empty blocks. Mirror of Foundry's
    /// `vm.roll(blockNumber)` (relative form).
    pub fn roll(&mut self, n: u64) -> Result<()> {
        for _ in 0..n {
            self.produce_empty_block()?;
        }
        Ok(())
    }

    /// Cheatcode: capture the full simulator state. Cheap clone —
    /// `LedgerState`'s storage is `Arc`-shared, so the snapshot only
    /// duplicates surrounding metadata. Pair with [`Self::revert_to`]
    /// to bracket destructive sequences.
    #[must_use]
    pub fn snapshot(&self) -> crate::cheats::LedgerSnapshot {
        crate::cheats::LedgerSnapshot {
            state: self.state.clone(),
        }
    }

    /// Cheatcode: restore a captured snapshot.
    pub fn revert_to(&mut self, snap: crate::cheats::LedgerSnapshot) {
        self.state = snap.state;
    }
}

/// Convenience helper — same default-funded pools the
/// `LedgerState::new` constructor uses, but exposed via the
/// simulator's API for callers that want to read the constants
/// before constructing.
#[must_use]
pub fn default_genesis_pools() -> (u128, u128, u128) {
    (0, MAX_SUPPLY, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_sim_starts_at_block_zero() {
        let sim = Simulator::new("undeployed");
        assert_eq!(sim.current_block_number(), 0);
        assert_eq!(sim.mempool_size(), 0);
    }

    #[test]
    fn produce_empty_block_advances_block_number() {
        let mut sim = Simulator::new("undeployed");
        sim.produce_empty_block().unwrap();
        assert_eq!(sim.current_block_number(), 1);
        sim.produce_empty_block().unwrap();
        assert_eq!(sim.current_block_number(), 2);
    }

    #[test]
    fn advance_time_moves_clock_only() {
        let mut sim = Simulator::new("undeployed");
        let before = sim.current_time().to_secs();
        sim.advance_time(60);
        assert_eq!(sim.current_time().to_secs(), before + 60);
        // Block timestamps unaffected — last block is the genesis one.
        assert_eq!(sim.current_block_number(), 0);
    }

    #[test]
    fn from_state_round_trips() {
        let mut sim = Simulator::new("undeployed");
        sim.advance_time(120);
        let state = sim.into_state();
        assert_eq!(state.current_time.to_secs(), 120);
        let sim2 = Simulator::from_state(state);
        assert_eq!(sim2.current_time().to_secs(), 120);
    }

    #[test]
    fn default_genesis_pools_match_max_supply() {
        let (locked, reserve, treasury) = default_genesis_pools();
        assert_eq!(locked, 0);
        assert_eq!(reserve, MAX_SUPPLY);
        assert_eq!(treasury, 0);
    }

    #[test]
    fn warp_sets_absolute_clock() {
        let mut sim = Simulator::new("undeployed");
        sim.warp(Timestamp::from_secs(1_700_000_000));
        assert_eq!(sim.current_time().to_secs(), 1_700_000_000);
    }

    #[test]
    fn roll_produces_n_empty_blocks() {
        let mut sim = Simulator::new("undeployed");
        sim.roll(5).unwrap();
        assert_eq!(sim.current_block_number(), 5);
    }

    #[test]
    fn snapshot_and_revert_to_round_trip_layer_1_state() {
        let mut sim = Simulator::new("undeployed");
        let snap = sim.snapshot();
        sim.advance_time(120);
        sim.produce_empty_block().unwrap();
        sim.produce_empty_block().unwrap();
        assert_eq!(sim.current_block_number(), 2);
        assert_eq!(sim.current_time().to_secs(), 120);
        sim.revert_to(snap);
        assert_eq!(sim.current_block_number(), 0);
        assert_eq!(sim.current_time().to_secs(), 0);
    }
}
