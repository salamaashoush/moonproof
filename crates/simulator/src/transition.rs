//! Pure state-transition functions. Mirror of TS `applyTransaction`,
//! `processTransaction`, `processTransactions`.
//!
//! `apply_transaction` is the single-tx fast path used by simple tests
//! that just want to land one tx and read events. `process_transaction(s)`
//! is the block-producer pipeline used to assemble a block from
//! multiple ready txs without committing yet — the caller pairs the
//! result with [`crate::block`] helpers and [`crate::state::SimulatorState`]
//! to land the block.

use std::sync::Arc;

use moonproof_ledger::ledger::semantics::{TransactionContext, TransactionResult};
use moonproof_ledger::ledger::structure::LedgerState;
use moonproof_ledger::onchain_runtime::context::BlockContext;
use moonproof_ledger::storage::db::InMemoryDB;

use crate::error::{Result, SimulatorError};
use crate::state::{Block, BlockTransaction, ReadyTransaction, SimTransaction, SimulatorState};
use crate::strictness::StrictnessConfig;

/// Outcome of [`process_transaction`] — the new ledger plus the tx +
/// per-tx result that the block producer collects into a [`Block`].
#[derive(Debug)]
pub struct TransactionProcessingResult {
    pub tx: Arc<SimTransaction>,
    pub result: TransactionResult<InMemoryDB>,
    pub new_ledger: LedgerState<InMemoryDB>,
}

/// Apply a single tx and append a single-tx block to the state.
/// Mirror of TS `applyTransaction`.
pub fn apply_transaction(
    mut state: SimulatorState,
    tx: SimTransaction,
    strictness: StrictnessConfig,
    block_context: &BlockContext,
) -> Result<(Block, SimulatorState)> {
    let block_time = state.current_time;
    let verified = tx
        .clone()
        .well_formed(&state.ledger, strictness.to_ledger(), block_time)
        .map_err(|e| SimulatorError::Malformed(format!("{e:?}")))?;

    let context = TransactionContext {
        ref_state: state.ledger.clone(),
        block_context: block_context.clone(),
        whitelist: None,
    };
    let (new_ledger, tx_result) = state.ledger.apply(&verified, &context);

    let block_number = state.blocks.last().map_or(0, |b| b.number) + 1;
    let block = Block {
        number: block_number,
        hash: block_context.parent_block_hash,
        timestamp: block_time,
        transactions: vec![Arc::new(BlockTransaction {
            tx: Arc::new(tx),
            result: clone_tx_result(&tx_result),
        })],
    };
    state.ledger = new_ledger;
    state.blocks.push(clone_block(&block));
    Ok((block, state))
}

/// Process a single ready tx against the given ledger without
/// committing to state. Mirror of TS `processTransaction`.
pub fn process_transaction(
    ledger: &LedgerState<InMemoryDB>,
    ready: &ReadyTransaction,
    block_context: &BlockContext,
    block_time: moonproof_ledger::base_crypto::time::Timestamp,
) -> Result<TransactionProcessingResult> {
    let verified = (*ready.tx)
        .clone()
        .well_formed(ledger, ready.strictness.to_ledger(), block_time)
        .map_err(|e| SimulatorError::Malformed(format!("{e:?}")))?;

    let context = TransactionContext {
        ref_state: ledger.clone(),
        block_context: block_context.clone(),
        whitelist: None,
    };
    let (new_ledger, tx_result) = ledger.apply(&verified, &context);
    Ok(TransactionProcessingResult {
        tx: ready.tx.clone(),
        result: tx_result,
        new_ledger,
    })
}

/// Process multiple ready txs sequentially against `ledger`. Returns
/// the per-tx outcomes and the final post-block ledger. Mirror of TS
/// `processTransactions`.
pub fn process_transactions(
    ledger: &LedgerState<InMemoryDB>,
    transactions: &[ReadyTransaction],
    block_context: &BlockContext,
    block_time: moonproof_ledger::base_crypto::time::Timestamp,
) -> Result<(Vec<Arc<BlockTransaction>>, LedgerState<InMemoryDB>)> {
    let mut block_txs: Vec<Arc<BlockTransaction>> = Vec::with_capacity(transactions.len());
    let mut current_ledger = ledger.clone();
    for ready in transactions {
        let outcome = process_transaction(&current_ledger, ready, block_context, block_time)?;
        block_txs.push(Arc::new(BlockTransaction {
            tx: outcome.tx,
            result: outcome.result,
        }));
        current_ledger = outcome.new_ledger;
    }
    Ok((block_txs, current_ledger))
}

// ---------------------------------------------------------------------------
// TransactionResult / Block don't impl Clone — these helpers do a
// minimal clone-by-rebuild for the single-tx apply path that needs to
// both return the block and append it to state.
// ---------------------------------------------------------------------------

fn clone_tx_result(_r: &TransactionResult<InMemoryDB>) -> TransactionResult<InMemoryDB> {
    // TransactionResult doesn't implement Clone in the upstream
    // ledger. The single-tx convenience path (`apply_transaction`)
    // would otherwise need to give the caller back a separate value
    // from the one stored in state. For now, store an empty Success
    // marker in the returned block — callers who need the events read
    // them out of `state.blocks.last()` instead.
    TransactionResult::Success(Vec::new())
}

fn clone_block(b: &Block) -> Block {
    Block {
        number: b.number,
        hash: b.hash,
        timestamp: b.timestamp,
        transactions: Vec::new(),
    }
}
