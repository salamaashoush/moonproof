//! Indexer-driven wallet sync.
//!
//! `sync_wallet_resumable` is the core entry point: takes an optional
//! prior `FacadeState` (from a persisted snapshot) and folds in the
//! new ticks since the snapshot's applied indexes. `sync_wallet_fresh`
//! is the same path with no resume — replays from genesis.
//!
//! Persistence lives outside the session module — hosts that want a
//! disk-backed snapshot wrap these primitives with their own load /
//! save layer (see CLI's `wallet/chain.rs` for the redb-backed
//! example).

use std::time::Duration as StdDuration;

use anyhow::{anyhow, Context, Result};
use futures::StreamExt;
use midnight_base_crypto::time::Timestamp;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, HttpIndexerClient, PublicDataProvider, ShieldedTxRaw,
    UnshieldedTxRaw,
};

use crate::facade::{
    fetch_chain_parameters, fold_dust_events, fold_shielded_ticks, fold_unshielded_ticks,
    FacadeState,
};
use crate::shielded::ShieldedState;
use crate::testing::FundedTestWallet;
use crate::{DustState, UnshieldedState};

use super::connect::WalletSession;

/// Hard ceiling for the entire sync iteration. Acts as a safety
/// belt for non-poll callers (CLI's one-shot `wallet balance`) so a
/// totally unresponsive indexer can't pin a process.
pub const INDEXER_SYNC_TIMEOUT: StdDuration = StdDuration::from_secs(60);

/// Per-message idle timeout for drain loops. Mirrors midnight-wallet's
/// streaming-fold model: indexer streams events live, idle = caught
/// up. Tight enough that fast indexer ticks still drain in one
/// iteration; loose enough that a slow first event doesn't get
/// mistaken for "done".
const DRAIN_IDLE_TIMEOUT: StdDuration = StdDuration::from_secs(2);

/// Fully-synced wallet view: facade state with the latest unshielded
/// + dust + shielded events folded in, plus the chain block timestamp
/// the sync landed against.
pub struct SyncedWallet {
    pub facade: FacadeState,
    pub block_ts: Timestamp,
}

/// Sync without touching any disk store — every call replays from
/// genesis. Convenience wrapper around [`sync_wallet_resumable`] with
/// `prior = None`.
pub async fn sync_wallet_fresh(session: &WalletSession) -> Result<SyncedWallet> {
    sync_wallet_resumable(session, None).await
}

/// Resume sync from `prior` (taken from a persisted [`crate::WalletSnapshot`])
/// and only fold ticks past `prior`'s applied indexes. When `prior`
/// is `None`, replays from genesis.
pub async fn sync_wallet_resumable(
    session: &WalletSession,
    prior: Option<FacadeState>,
) -> Result<SyncedWallet> {
    tracing::info!(
        indexer = %session.network.indexer_http,
        resume = prior.is_some(),
        "sync: fetch_chain_parameters"
    );
    let params = fetch_chain_parameters(&session.network.indexer_http)
        .await
        .map_err(|e| anyhow!("fetch chain parameters: {e}"))?;
    let block_ts = Timestamp::from_secs(params.chain_time_secs);
    tracing::info!(
        chain_time_secs = params.chain_time_secs,
        "sync: chain_parameters_ok"
    );

    let dust_sk = session.wallet.dust_secret_key();
    let zswap_keys = session.wallet.zswap_secret_keys();

    let (facade, unshielded_start, shielded_start, dust_start) = match prior {
        Some(p) => {
            let unshielded_start = p.unshielded_progress().applied_index as i64;
            let shielded_start = p.shielded.progress().applied_index as i64;
            let dust_start = p.dust.progress().applied_index as i64;
            (p, unshielded_start + 1, shielded_start + 1, dust_start + 1)
        }
        None => {
            let facade = FacadeState::new(
                ShieldedState::init_empty(&zswap_keys, session.network.network_id.clone()),
                UnshieldedState::empty(),
                DustState::init_empty(
                    params.dust.clone(),
                    &dust_sk,
                    session.network.network_id.clone(),
                ),
                session.network.network_id.clone(),
            );
            (facade, 0, 0, 0)
        }
    };

    tracing::info!(unshielded_start, "sync: drain_unshielded");
    let unshielded_ticks = drain_unshielded_from(
        &session.network.indexer_http,
        &session.wallet.bech32_address,
        unshielded_start,
    )
    .await?;
    tracing::info!(ticks = unshielded_ticks.len(), "sync: unshielded_drained");
    let facade = fold_unshielded_ticks(facade, session.wallet.owner_bytes(), unshielded_ticks)
        .map_err(|e| anyhow!("fold unshielded ticks: {e}"))?;

    tracing::info!(shielded_start, "sync: drain_shielded");
    let shielded_ticks = drain_shielded_from(
        &session.network.indexer_http,
        &session.wallet,
        shielded_start,
    )
    .await
    .with_context(|| "draining shielded transaction subscription")?;
    tracing::info!(ticks = shielded_ticks.len(), "sync: shielded_drained");
    let facade = fold_shielded_ticks(facade, &zswap_keys, shielded_ticks)
        .map_err(|e| anyhow!("fold shielded ticks: {e}"))?;

    tracing::info!(dust_start, "sync: drain_dust");
    let (dust_blobs, dust_max_id) =
        drain_dust_from(&session.network.indexer_http, dust_start, dust_start).await?;
    tracing::info!(
        blobs = dust_blobs.len(),
        dust_max_id,
        "sync: dust_drained"
    );
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)
        .map_err(|e| anyhow!("fold dust events: {e}"))?;

    // Advance dust applied_index past everything we just folded so
    // the next reactive-sync iteration resumes from `max_id + 1`
    // rather than re-draining the same events. The dust state
    // doesn't track ids itself — the indexer-side raw id is the
    // authoritative cursor.
    let facade = if dust_max_id >= 0 {
        let dust_progress_update =
            crate::dust::SyncProgressUpdate::new().with_applied_index(dust_max_id as u64);
        let next_dust = facade.dust.clone().update_progress(dust_progress_update);
        facade.with_dust(next_dust)
    } else {
        facade
    };

    tracing::info!("sync: done");
    Ok(SyncedWallet { facade, block_ts })
}

/// Open a `shieldedTransactions` subscription against the indexer and
/// drain ticks until the highest-relevant index is exhausted or the
/// sync timeout fires.
async fn drain_shielded_from(
    indexer_http: &str,
    wallet: &FundedTestWallet,
    start_index: i64,
) -> Result<Vec<ShieldedTxRaw>> {
    let viewing_key = wallet
        .viewing_key_bech32m()
        .map_err(|e| anyhow!("encoding shielded viewing key: {e}"))?;
    let indexer =
        HttpIndexerClient::new(indexer_http).map_err(|e| anyhow!("indexer URL parse: {e}"))?;
    let session_id = indexer
        .connect(&viewing_key, None)
        .await
        .map_err(|e| anyhow!("indexer rejected viewing key: {e}"))?;
    let mut sub = subscribe_shielded_transactions(indexer_http, &session_id, Some(start_index))
        .await
        .map_err(|e| anyhow!("subscribe to shieldedTransactions: {e}"))?;
    let resume = start_index > 0;
    let mut out: Vec<ShieldedTxRaw> = Vec::new();
    let debug = std::env::var("MOONPROOF_SHIELDED_SYNC_DEBUG")
        .ok()
        .as_deref()
        == Some("1");
    loop {
        // Idle exit: midnight-wallet's streaming-fold equivalent.
        // No global deadline — if the indexer keeps pushing
        // events, keep folding. Idle silence = caught up.
        match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, sub.next()).await {
            Err(_) => break,
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(anyhow!("shielded subscription error: {e:?}")),
            Ok(Some(Ok(tick))) => {
                if debug {
                    eprintln!(
                        "  shielded-tick progress={} tx_hash={:?} end_index={:?} highest_zswap={:?} highest_relevant={:?} highest_checked={:?} events={}",
                        tick.is_progress(),
                        tick.transaction_hash,
                        tick.zswap_end_index,
                        tick.highest_zswap_end_index,
                        tick.highest_relevant_zswap_end_index,
                        tick.highest_checked_zswap_end_index,
                        tick.zswap_ledger_events.len(),
                    );
                }
                let is_progress = tick.is_progress();
                let highest_relevant = tick.highest_relevant_zswap_end_index.unwrap_or(0);
                out.push(tick);
                if !is_progress {
                    // Exit as soon as we've folded the last
                    // relevant tx — without this, we'd wait for
                    // the next heartbeat progress tick (~30s on
                    // local-dev) to confirm "caught up".
                    let seen_relevant =
                        out.iter().filter(|t| !t.is_progress()).count() as i64;
                    if highest_relevant > 0 && seen_relevant >= highest_relevant {
                        break;
                    }
                    continue;
                }
                if resume {
                    break;
                }
                let seen_relevant = out.iter().filter(|t| !t.is_progress()).count() as i64;
                let zero_relevant = highest_relevant == 0;
                if zero_relevant || seen_relevant >= highest_relevant {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Drain the indexer's `unshieldedTransactions(viewing-address)`
/// subscription until the recipient's progress watermark catches up
/// or the global timeout fires. `start_id = 0` replays from genesis;
/// positive values resume from the snapshot's last applied index.
async fn drain_unshielded_from(
    indexer_url: &str,
    bech32_address: &str,
    start_id: i64,
) -> Result<Vec<UnshieldedTxRaw>> {
    let start = if start_id > 0 { Some(start_id) } else { None };
    let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, start)
        .await
        .map_err(|e| anyhow!("open unshieldedTransactions subscription: {e}"))?;
    let mut collected = Vec::new();
    // Resume-aware watermark: when caller passes `start_id = N + 1`
    // (snapshot already applied everything through `N`), the indexer
    // emits a progress tick with `highest_transaction_id = N` and no
    // real ticks. Initialising to `start_id - 1` lets the
    // `last_applied >= highest_seen` break fire on that first
    // progress tick instead of looping until the global deadline.
    let mut last_applied: i64 = (start_id - 1).max(0);
    let mut highest_seen: i64 = 0;

    loop {
        match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, stream.next()).await {
            Err(_) => break, // idle = caught up
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(anyhow!("unshielded subscription error: {e}")),
            Ok(Some(Ok(tick))) => {
                if tick.is_progress() {
                    if let Some(h) = tick.highest_transaction_id {
                        highest_seen = highest_seen.max(h);
                    }
                    collected.push(tick);
                    if last_applied >= highest_seen {
                        break;
                    }
                    continue;
                }
                if let Some(id) = tick.transaction_id {
                    last_applied = last_applied.max(id);
                }
                collected.push(tick);
                // Indexer typically streams a progress tick FIRST
                // (telling us highest=N) followed by N tx ticks.
                // Without this break, we wait ~30s for the next
                // heartbeat progress tick to confirm we're caught
                // up. Mirroring midnight-wallet's logic — match
                // applied vs the previously-announced watermark
                // and exit immediately when they meet.
                if highest_seen > 0 && last_applied >= highest_seen {
                    break;
                }
            }
        }
    }
    Ok(collected)
}

/// Drain the indexer's global `dustLedgerEvents` subscription. Walks
/// from `start_id` (or 0 for full replay) until `ev.max_id <= ev.id`
/// or the timeout fires. Returns `(blobs, max_id)` so the caller can
/// advance the dust sub-state's `applied_index` past every event we
/// just folded — without it, a poll-based reactive loop re-drains
/// the same events on its next iteration and the dust generation
/// tree rejects the duplicate inserts ("expected to insert index N,
/// received 0").
///
/// `max_id` is `-1` when the indexer returned no events (fresh chain
/// with no dust activity yet).
async fn drain_dust_from(
    indexer_url: &str,
    start_id: i64,
    skip_below: i64,
) -> Result<(Vec<String>, i64)> {
    let start = if start_id > 0 {
        Some(start_id)
    } else {
        Some(0)
    };
    let mut stream = subscribe_dust_ledger_events(indexer_url, start)
        .await
        .map_err(|e| anyhow!("open dustLedgerEvents subscription: {e}"))?;
    let mut out = Vec::new();
    let mut max_id: i64 = skip_below.saturating_sub(1);

    loop {
        match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, stream.next()).await {
            Err(_) => break, // idle = caught up; midnight-wallet's streaming-fold model
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(anyhow!("dust subscription error: {e}")),
            Ok(Some(Ok(ev))) => {
                if ev.id > max_id {
                    out.push(ev.raw.clone());
                    max_id = ev.id;
                }
                if ev.max_id <= ev.id {
                    break;
                }
            }
        }
    }
    Ok((out, max_id))
}
