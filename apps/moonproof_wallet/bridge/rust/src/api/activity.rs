//! Activity surface — tx-history + pending-tx subscriptions.
//!
//! Reads from the per-account redb stores opened by
//! [`super::wallet::Session`] when it unlocks. Each subscribe stream
//! pushes a fresh snapshot whenever the session records a new
//! submission; consumers diff against their last view and re-render.
//!
//! The submit path inside `session_send_native` records the pending-tx
//! row, and the history row once the chain's outcome for it is known —
//! this module is read-side and a small `clear` helper for the "Forget
//! local activity" Settings button.

use flutter_rust_bridge::frb;
use moonproof_wallet::pending_tx::{
    PendingTransactionEntry, PendingTransactionStatus, PendingTransactionsStorage,
};
use moonproof_wallet::tx_history::{
    TransactionHistoryEntry, TransactionHistoryStatus, TransactionHistoryStorage,
};

use super::wallet::Session;
use crate::frb_generated::StreamSink;

/// One row of transaction history. JSON sub-sections are flattened
/// into convenient top-level fields for the UI:
///
/// - `direction` / `counterparty` / `amount_atomic` / `token` come
///   from `unshielded.{direction,recipient,amount_atomic,token}`,
///   populated by the SDK's send path. External tools that write
///   different schemas will leave these `None`.
/// - `block_hash` / `block_height` / `stage` come from the
///   submission `extra` block recorded at write time.
#[derive(Debug, Clone)]
pub struct TxHistoryEntryDto {
    pub tx_hash: String,
    /// `"success"` | `"failure"` | `"partial_success"`.
    pub status: String,
    pub timestamp_ms: Option<i64>,
    pub fees_atomic: Option<String>,
    pub direction: Option<String>,
    pub counterparty: Option<String>,
    pub amount_atomic: Option<String>,
    pub token: Option<String>,
    pub stage: Option<String>,
    pub block_hash: Option<String>,
    pub block_height: Option<i64>,
}

/// One pending-tx entry. `status = "pending"` while the chain hasn't
/// reported back; otherwise mirrors the chain-reported result.
#[derive(Debug, Clone)]
pub struct PendingTxEntryDto {
    pub tx_hash: String,
    pub creation_time_ms: i64,
    pub ttl_secs: Option<i64>,
    /// `"pending"` | `"success"` | `"failure"` | `"partial_success"`.
    pub status: String,
    /// Hex-encoded segment ids. Empty for single-segment txs.
    pub segment_ids: Vec<i32>,
    /// Whether the entry retained the wire-encoded tx bytes for
    /// rebroadcast. Bytes themselves stay on the Rust side — the UI
    /// never needs them.
    pub has_raw_tx: bool,
}

// ---------------------------------------------------------------------------
// One-shot queries
// ---------------------------------------------------------------------------

/// Snapshot the tx-history rows for the active session, newest first.
/// Returns an empty list when activity persistence was disabled or
/// the disk store is unavailable.
#[frb]
pub async fn session_list_tx_history(session: &Session) -> anyhow::Result<Vec<TxHistoryEntryDto>> {
    let stores = session.activity_stores().await;
    let Some(stores) = stores else {
        return Ok(Vec::new());
    };
    let mut entries = stores
        .history
        .get_all()
        .await
        .map_err(|e| anyhow::anyhow!("read tx history: {e}"))?;
    sort_history_newest_first(&mut entries);
    Ok(entries.into_iter().map(history_to_dto).collect())
}

/// Snapshot the pending-tx rows for the active session, newest
/// first. Returns an empty list when activity persistence was
/// disabled.
#[frb]
pub async fn session_list_pending_txs(session: &Session) -> anyhow::Result<Vec<PendingTxEntryDto>> {
    let stores = session.activity_stores().await;
    let Some(stores) = stores else {
        return Ok(Vec::new());
    };
    let mut entries = stores
        .pending
        .get_all()
        .await
        .map_err(|e| anyhow::anyhow!("read pending tx: {e}"))?;
    entries.sort_by(|a, b| b.creation_time_ms.cmp(&a.creation_time_ms));
    Ok(entries.into_iter().map(pending_to_dto).collect())
}

// ---------------------------------------------------------------------------
// Reactive subscriptions
// ---------------------------------------------------------------------------

/// Push the current tx-history snapshot every time the session
/// records a transaction's outcome. Yields one initial snapshot
/// immediately, then re-emits whenever a submission from
/// [`super::wallet::session_send_native`] gets its row.
///
/// The Dart side cancels by dropping its `Stream` subscription; the
/// next `sink.add` call returns `Err` and this loop exits.
#[frb]
pub async fn session_subscribe_tx_history(
    session: &Session,
    sink: StreamSink<Vec<TxHistoryEntryDto>>,
) -> anyhow::Result<()> {
    let stores_opt = session.activity_stores().await;
    // Subscribe BEFORE pushing the initial snapshot so writes
    // landing in between still wake the loop.
    let mut rx = stores_opt.as_ref().map(|s| s.history.subscribe());
    loop {
        let snapshot = match stores_opt.as_ref() {
            Some(s) => {
                let mut all = TransactionHistoryStorage::get_all(&*s.history)
                    .await
                    .map_err(|e| anyhow::anyhow!("read tx history: {e}"))?;
                sort_history_newest_first(&mut all);
                all.into_iter().map(history_to_dto).collect()
            }
            None => Vec::new(),
        };
        if sink.add(snapshot).is_err() {
            break;
        }
        match rx.as_mut() {
            Some(r) => match r.recv().await {
                Ok(_) => {}
                // Lagged consumer: drop into the snapshot path
                // anyway — full re-read recovers from missed events.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            None => break,
        }
    }
    Ok(())
}

/// Push the current pending-tx snapshot every time the session
/// records a new submission or its outcome.
#[frb]
pub async fn session_subscribe_pending_txs(
    session: &Session,
    sink: StreamSink<Vec<PendingTxEntryDto>>,
) -> anyhow::Result<()> {
    let stores_opt = session.activity_stores().await;
    let mut rx = stores_opt.as_ref().map(|s| s.pending.subscribe());
    loop {
        let snapshot = match stores_opt.as_ref() {
            Some(s) => {
                let mut all = PendingTransactionsStorage::get_all(&*s.pending)
                    .await
                    .map_err(|e| anyhow::anyhow!("read pending tx: {e}"))?;
                all.sort_by(|a, b| b.creation_time_ms.cmp(&a.creation_time_ms));
                all.into_iter().map(pending_to_dto).collect()
            }
            None => Vec::new(),
        };
        if sink.add(snapshot).is_err() {
            break;
        }
        match rx.as_mut() {
            Some(r) => match r.recv().await {
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            None => break,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------

/// Drop every locally-recorded tx-history + pending-tx row for the
/// active (owner, network) account. The chain itself is untouched —
/// this is purely client-side state.
#[frb]
pub async fn session_clear_activity(session: &Session) -> anyhow::Result<()> {
    let stores_opt = session.activity_stores().await;
    if let Some(stores) = stores_opt {
        TransactionHistoryStorage::clear(&*stores.history)
            .await
            .map_err(|e| anyhow::anyhow!("clear tx history: {e}"))?;
        PendingTransactionsStorage::clear(&*stores.pending)
            .await
            .map_err(|e| anyhow::anyhow!("clear pending tx: {e}"))?;
        // Watched* wrappers broadcast Cleared events automatically.
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// internals
// ---------------------------------------------------------------------------

fn sort_history_newest_first(entries: &mut [TransactionHistoryEntry]) {
    entries.sort_by(|a, b| {
        // `timestamp_ms` ordering with `None`s sorted last keeps
        // recently-recorded but block-time-unknown rows visible.
        match (a.timestamp_ms, b.timestamp_ms) {
            (Some(x), Some(y)) => y.cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
}

fn history_to_dto(e: TransactionHistoryEntry) -> TxHistoryEntryDto {
    let status = match e.status {
        TransactionHistoryStatus::Success => "success",
        TransactionHistoryStatus::Failure => "failure",
        TransactionHistoryStatus::PartialSuccess => "partial_success",
    }
    .to_owned();
    let unshielded = e.unshielded.as_ref().and_then(|v| v.as_object());
    let direction = unshielded
        .and_then(|m| m.get("direction"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let counterparty = unshielded
        .and_then(|m| m.get("recipient"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let amount_atomic = unshielded
        .and_then(|m| m.get("amount_atomic"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let token = unshielded
        .and_then(|m| m.get("token"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let extra = e.extra.as_object();
    let stage = extra
        .and_then(|m| m.get("stage"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let block_hash = extra
        .and_then(|m| m.get("block_hash"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let block_height = extra
        .and_then(|m| m.get("block_height"))
        .and_then(|v| v.as_i64());
    TxHistoryEntryDto {
        tx_hash: e.hash,
        status,
        timestamp_ms: e.timestamp_ms,
        fees_atomic: e.fees.map(|f| f.to_string()),
        direction,
        counterparty,
        amount_atomic,
        token,
        stage,
        block_hash,
        block_height,
    }
}

fn pending_to_dto(e: PendingTransactionEntry) -> PendingTxEntryDto {
    let status = match e.result.as_ref().map(|r| r.status) {
        None => "pending",
        Some(PendingTransactionStatus::Success) => "success",
        Some(PendingTransactionStatus::Failure) => "failure",
        Some(PendingTransactionStatus::PartialSuccess) => "partial_success",
    }
    .to_owned();
    PendingTxEntryDto {
        tx_hash: e.hash,
        creation_time_ms: e.creation_time_ms,
        ttl_secs: e.ttl_secs,
        status,
        segment_ids: e.segment_ids.into_iter().map(i32::from).collect(),
        has_raw_tx: e.raw_tx_hex.is_some(),
    }
}
