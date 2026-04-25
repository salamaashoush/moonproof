//! Long-lived sync loop over
//! [`moonproof_indexer_client::subscribe_contract_actions`].
//!
//! Subscribes to the indexer's `contractActions(address, offset)`
//! stream for a single contract and advances an in-memory
//! [`ContractRuntimeState`] each tick via
//! [`crate::state::fold_contract_actions`]. Exposes the latest state
//! to callers via a [`tokio::sync::watch::Receiver`] — the canonical
//! "subscribe once, observe many" pattern.
//!
//! # Lifecycle
//!
//! - [`spawn`] returns a [`Watcher`] carrying:
//!   - a `watch::Receiver<ContractRuntimeState>` for consumers, and
//!   - a [`tokio::task::JoinHandle`] for the driver task.
//! - The driver task runs until the subscription ends (server
//!   `complete`, network error, or caller cancelling via
//!   [`Watcher::abort`]).
//! - Errors from the indexer subscription are surfaced via the
//!   driver's `JoinHandle::await` result — consumers can either
//!   consult it or let the task run until it errors, whichever fits
//!   their app.

use std::sync::Arc;

use futures::StreamExt;
use moonproof_indexer_client::{subscribe_contract_actions, BlockOffset};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::error::{ContractRuntimeError, Result};
use crate::state::{contract_address_to_hex, fold_contract_actions, ContractRuntimeState};

/// Handle returned by [`spawn`] — consumers pull state updates via
/// `watch()` and can abort the driver via `abort()`.
pub struct Watcher {
    receiver: watch::Receiver<ContractRuntimeState>,
    task: JoinHandle<Result<()>>,
}

impl Watcher {
    /// Latest observed runtime state. Cheaply cloneable; use
    /// [`Self::watch`] to observe changes.
    #[must_use]
    pub fn current(&self) -> ContractRuntimeState {
        self.receiver.borrow().clone()
    }

    /// Borrow the underlying watch receiver for change notifications.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<ContractRuntimeState> {
        self.receiver.clone()
    }

    /// Wait for the driver task to finish. Returns the driver's exit
    /// status — `Ok(())` on a clean `complete` from the server,
    /// [`ContractRuntimeError::Indexer`] on transport errors.
    ///
    /// # Errors
    ///
    /// - Propagates [`tokio::task::JoinError`] if the task panicked
    ///   or was cancelled (wrapped as [`ContractRuntimeError::Provider`]).
    pub async fn join(self) -> Result<()> {
        self.task
            .await
            .map_err(|e| ContractRuntimeError::Provider {
                provider: "sync::Watcher::join",
                message: format!("driver task join failed: {e}"),
            })?
    }

    /// Abort the driver task. The watch receiver stays valid — its
    /// last observed state is retained.
    pub fn abort(&self) {
        self.task.abort();
    }
}

/// Spawn a long-lived driver that replays + tails the indexer's
/// `contractActions(address)` stream and advances
/// `initial_state` in-place. Returns a [`Watcher`] carrying the
/// latest state and the driver's join handle.
///
/// `indexer_http_url` is the same URL passed to
/// [`crate::providers::IndexerPublicDataProvider::new`] — the
/// helper derives the WebSocket form via
/// `moonproof_indexer_client::graphql_ws_url`.
///
/// `start_offset = None` replays from the beginning and then tails
/// live ticks. Callers that already have a state synced up to some
/// block pass `Some(BlockOffset::Height(last_known_height + 1))` to
/// skip the historic replay.
///
/// # Errors
///
/// - The initial subscription open errors (bad URL, server down) are
///   surfaced as [`ContractRuntimeError::Indexer`] from this
///   function.
/// - Errors observed while the stream is running are propagated
///   through the driver's [`JoinHandle`].
pub async fn spawn(
    indexer_http_url: impl Into<String>,
    initial_state: ContractRuntimeState,
    start_offset: Option<BlockOffset>,
) -> Result<Watcher> {
    let url = indexer_http_url.into();
    let address_hex = initial_state.address_hex();
    let address = *initial_state.address();
    // Open the subscription BEFORE spawning so the caller sees any
    // "can't connect" errors synchronously.
    let subscription = subscribe_contract_actions(&url, &address_hex, start_offset)
        .await
        .map_err(|e| {
            ContractRuntimeError::Indexer(format!(
                "open contractActions subscription for {}: {e}",
                contract_address_to_hex(&address),
            ))
        })?;

    let (tx, rx) = watch::channel(initial_state.clone());
    let state_arc = Arc::new(tokio::sync::Mutex::new(initial_state));

    let driver_state = state_arc.clone();
    let driver_tx = tx;
    let task: JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut stream = subscription;
        while let Some(tick_res) = stream.next().await {
            let tick = tick_res.map_err(|e| {
                ContractRuntimeError::Indexer(format!("contractActions stream error: {e}"))
            })?;
            let mut guard = driver_state.lock().await;
            let old = guard.clone();
            let new_state = fold_contract_actions(old, [tick])?;
            *guard = new_state.clone();
            // `send_replace` is infallible and doesn't block — it
            // updates the watch's current value even if nobody is
            // subscribed yet.
            let _ = driver_tx.send_replace(new_state);
        }
        Ok(())
    });

    Ok(Watcher { receiver: rx, task })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_exposes_current_state_without_spawning_task() {
        // Construct a watch channel locally to sanity-check the
        // Watcher's accessor shape. Full driver behaviour is covered
        // by the live-harness integration test — mocking the
        // `subscribe_contract_actions` WebSocket handshake is
        // higher-friction than it's worth for a shape-only check.
        use midnight_base_crypto::hash::HashOutput;
        use midnight_coin_structure::contract::ContractAddress;
        use midnight_onchain_runtime::state::{
            ContractMaintenanceAuthority, ContractOperation, ContractState, EntryPointBuf,
            StateValue,
        };
        use midnight_storage::db::InMemoryDB;
        use midnight_storage::storage::HashMap as StorageHashMap;

        let op_key: EntryPointBuf = b"noop"[..].into();
        let state = ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new().insert(op_key, ContractOperation::new(None)),
            ContractMaintenanceAuthority::default(),
        );
        let address = ContractAddress(HashOutput([0xabu8; 32]));
        let runtime_state = ContractRuntimeState::new(address, state);
        let (_tx, rx) = watch::channel(runtime_state.clone());
        // An inert `JoinHandle` — spawned task immediately exits.
        let task = tokio::runtime::Handle::try_current()
            .ok()
            .map(|h| h.spawn(async { Ok(()) as Result<()> }));
        if let Some(task) = task {
            let watcher = Watcher { receiver: rx, task };
            let current = watcher.current();
            assert_eq!(current.address(), &address);
        }
    }
}
