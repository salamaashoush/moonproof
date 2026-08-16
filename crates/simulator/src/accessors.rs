//! State accessors — pure read-only helpers. Mirror of TS
//! `getLastBlock`, `getCurrentBlockNumber`, `getBlockByNumber`,
//! `getLastBlockResults`, `getBlockEventsFrom`,
//! `hasPendingTransactions`, `getCurrentTime`.

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::events::Event;
use moonproof_ledger::ledger::semantics::TransactionResult;
use moonproof_ledger::storage::db::InMemoryDB;

use crate::state::{Block, SimulatorState};

/// Last produced block. The state always has at least the genesis
/// block, so this is infallible.
pub fn get_last_block(state: &SimulatorState) -> &Block {
    state.blocks.last().expect("simulator always has genesis")
}

/// Current block number = number of last block.
#[must_use]
pub fn get_current_block_number(state: &SimulatorState) -> u64 {
    get_last_block(state).number
}

/// Look up a block by number. None if the number is beyond the
/// produced range (or pre-genesis).
pub fn get_block_by_number(state: &SimulatorState, number: u64) -> Option<&Block> {
    state.blocks.iter().find(|b| b.number == number)
}

/// Transaction results from the last block.
pub fn get_last_block_results(state: &SimulatorState) -> Vec<&TransactionResult<InMemoryDB>> {
    get_last_block(state)
        .transactions
        .iter()
        .map(|bt| &bt.result)
        .collect()
}

/// Flatten events from the last block's transactions.
pub fn get_last_block_events(state: &SimulatorState) -> Vec<&Event<InMemoryDB>> {
    get_last_block_results(state)
        .into_iter()
        .flat_map(|r| r.events().iter())
        .collect()
}

/// Events from blocks with `number >= from_block_number`. Mirror of
/// TS `getBlockEventsFrom`. Use the wallet's next-to-process index for
/// `from_block_number` (i.e. `last_processed + 1`).
pub fn get_block_events_from(
    state: &SimulatorState,
    from_block_number: u64,
) -> Vec<&Event<InMemoryDB>> {
    state
        .blocks
        .iter()
        .filter(|b| b.number >= from_block_number)
        .flat_map(|b| b.transactions.iter().flat_map(|t| t.result.events().iter()))
        .collect()
}

/// True if any pending tx waits in the mempool.
#[must_use]
pub fn has_pending_transactions(state: &SimulatorState) -> bool {
    !state.mempool.is_empty()
}

/// Current simulator clock.
#[must_use]
pub fn get_current_time(state: &SimulatorState) -> Timestamp {
    state.current_time
}
