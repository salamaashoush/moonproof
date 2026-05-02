//! Mempool transformations. Mirror of TS `addToMempool`,
//! `removeFromMempool`, `allMempoolTransactions`. Pure functions —
//! caller threads the returned state.

use std::sync::Arc;

use crate::state::{BlockProductionRequest, PendingTransaction, ReadyTransaction, SimulatorState};
use crate::strictness::StrictnessConfig;

/// Append a pending transaction. Mirror of TS `addToMempool`.
#[must_use]
pub fn add_to_mempool(mut state: SimulatorState, pending: PendingTransaction) -> SimulatorState {
    state.mempool.push(pending);
    state
}

/// Drop transactions that match (by `Arc` identity) any in `processed`.
/// Mirror of TS `removeFromMempool`.
#[must_use]
pub fn remove_from_mempool(
    mut state: SimulatorState,
    processed: &[ReadyTransaction],
) -> SimulatorState {
    let to_remove: Vec<*const _> = processed.iter().map(|r| Arc::as_ptr(&r.tx)).collect();
    state.mempool.retain(|p| {
        let ptr = Arc::as_ptr(&p.tx);
        !to_remove.contains(&ptr)
    });
    state
}

/// Build a [`BlockProductionRequest`] containing every mempool entry,
/// each promoted to [`ReadyTransaction`] using `default_strictness`
/// when the entry has no per-tx override. Mirror of TS
/// `allMempoolTransactions`.
#[must_use]
pub fn all_mempool_transactions(
    state: &SimulatorState,
    fullness: f64,
    default_strictness: StrictnessConfig,
) -> BlockProductionRequest {
    let transactions = state
        .mempool
        .iter()
        .cloned()
        .map(|p| p.assign_strictness(default_strictness))
        .collect();
    BlockProductionRequest {
        transactions,
        fullness,
    }
}
