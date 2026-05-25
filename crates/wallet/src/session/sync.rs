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
use crate::runtime::ExponentialBackoff;
use crate::shielded::ShieldedState;
use crate::testing::Wallet;
use crate::{DustState, UnshieldedState};

use super::connect::WalletSession;

/// Hard ceiling for poll-based wait helpers (`wait_for_*_balance`).
/// Acts as a safety belt for non-poll callers so a totally
/// unresponsive indexer can't pin a process.
///
/// 60 s suits local-dev. Public networks override via
/// [`resolve_indexer_sync_timeout`] (env var
/// `MOONPROOF_INDEXER_SYNC_TIMEOUT_SECS`).
pub const INDEXER_SYNC_TIMEOUT: StdDuration = StdDuration::from_secs(60);

/// Resolve the indexer sync ceiling for `network`. Honors the env var
/// `MOONPROOF_INDEXER_SYNC_TIMEOUT_SECS` first; otherwise picks a
/// network-aware default:
///
/// - local-dev (Undeployed): 60 s — fast, shallow history.
/// - preview / preprod: 300 s — public networks with months of
///   history and slower indexer aggregation under load.
/// - mainnet: 600 s — same logic, with extra headroom because the
///   stakes don't allow a balance check to silently truncate.
#[must_use]
pub fn resolve_indexer_sync_timeout(network: &super::network::NetworkConfig) -> StdDuration {
    if let Ok(s) = std::env::var("MOONPROOF_INDEXER_SYNC_TIMEOUT_SECS") {
        if let Ok(secs) = s.parse::<u64>() {
            return StdDuration::from_secs(secs);
        }
    }
    use crate::abstractions::NetworkId;
    match &network.network_id {
        NetworkId::Undeployed => StdDuration::from_secs(60),
        NetworkId::MainNet => StdDuration::from_secs(600),
        _ => StdDuration::from_secs(300),
    }
}

/// Per-message idle timeout for drain loops. Mirrors midnight-wallet's
/// streaming-fold model: indexer streams events live, idle = caught
/// up. Tight enough that fast indexer ticks still drain in one
/// iteration; loose enough that a slow first event doesn't get
/// mistaken for "done".
const DRAIN_IDLE_TIMEOUT: StdDuration = StdDuration::from_secs(2);

/// Maximum consecutive reconnect attempts before a drain gives up and
/// surfaces an error to the caller. Each attempt re-opens the
/// subscription at the last-confirmed watermark, so under transient
/// indexer flakiness this caps total stall time to roughly
/// `MAX_RECONNECTS * MAX_BACKOFF` (~5 * 30 s = 2.5 min) without losing
/// progress already folded into the facade.
const MAX_RECONNECTS: u32 = 5;

/// Sync without touching any disk store — every call replays from
/// genesis. Convenience wrapper around [`sync_wallet_resumable`] with
/// `prior = None`. Returns the [`FacadeState`] with chain-tip
/// timestamp set; callers needing the timestamp call
/// [`FacadeState::chain_tip_ts`].
pub async fn sync_wallet_fresh(session: &WalletSession) -> Result<FacadeState> {
    sync_wallet_resumable(session, None).await
}

/// Resume sync from `prior` (taken from a persisted [`crate::WalletSnapshot`])
/// and only fold ticks past `prior`'s applied indexes. When `prior`
/// is `None`, replays from genesis.
pub async fn sync_wallet_resumable(
    session: &WalletSession,
    prior: Option<FacadeState>,
) -> Result<FacadeState> {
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
    Ok(facade.with_chain_tip_ts(block_ts))
}

/// Open a `shieldedTransactions` subscription against the indexer and
/// drain ticks until the highest-relevant index is exhausted or the
/// sync timeout fires.
async fn drain_shielded_from(
    indexer_http: &str,
    wallet: &Wallet,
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
    let resume = start_index > 0;
    let mut out: Vec<ShieldedTxRaw> = Vec::new();
    let debug = std::env::var("MOONPROOF_SHIELDED_SYNC_DEBUG")
        .ok()
        .as_deref()
        == Some("1");

    // Reconnect-aware watermark — `end_index` of the highest tick we
    // have already folded. On WebSocket drop we re-open the
    // subscription with `cursor + 1` so no fold work is lost.
    let mut cursor: i64 = start_index.max(0).saturating_sub(1);
    let mut backoff = ExponentialBackoff::new();
    let mut reconnects: u32 = 0;

    'outer: loop {
        let resume_idx = (cursor + 1).max(start_index);
        let mut sub =
            match subscribe_shielded_transactions(indexer_http, &session_id, Some(resume_idx))
                .await
            {
                Ok(s) => s,
                Err(e) => {
                    if reconnects >= MAX_RECONNECTS {
                        return Err(anyhow!(
                            "shielded subscription failed to (re)open after {MAX_RECONNECTS} \
                             attempts: {e}"
                        ));
                    }
                    reconnects += 1;
                    let wait = backoff.next_delay();
                    tracing::warn!(
                        attempt = reconnects,
                        delay_ms = wait.as_millis(),
                        "shielded subscription open failed: {e}; retrying after backoff"
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }
            };

        loop {
            match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, sub.next()).await {
                Err(_) => break 'outer,
                Ok(None) => break 'outer,
                Ok(Some(Err(e))) => {
                    if reconnects >= MAX_RECONNECTS {
                        return Err(anyhow!(
                            "shielded subscription dropped after {MAX_RECONNECTS} reconnect \
                             attempts: {e:?}"
                        ));
                    }
                    reconnects += 1;
                    let wait = backoff.next_delay();
                    tracing::warn!(
                        attempt = reconnects,
                        delay_ms = wait.as_millis(),
                        "shielded subscription dropped at cursor={cursor}: {e:?}; reconnecting"
                    );
                    tokio::time::sleep(wait).await;
                    continue 'outer;
                }
                Ok(Some(Ok(tick))) => {
                    backoff.reset();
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
                    if let Some(end_idx) = tick.zswap_end_index {
                        cursor = cursor.max(end_idx);
                    }
                    out.push(tick);
                    if !is_progress {
                        let seen_relevant =
                            out.iter().filter(|t| !t.is_progress()).count() as i64;
                        if highest_relevant > 0 && seen_relevant >= highest_relevant {
                            break 'outer;
                        }
                        continue;
                    }
                    if resume {
                        break 'outer;
                    }
                    let seen_relevant = out.iter().filter(|t| !t.is_progress()).count() as i64;
                    let zero_relevant = highest_relevant == 0;
                    if zero_relevant || seen_relevant >= highest_relevant {
                        break 'outer;
                    }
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
    let mut collected = Vec::new();
    // Resume-aware watermark: when caller passes `start_id = N + 1`
    // (snapshot already applied everything through `N`), the indexer
    // emits a progress tick with `highest_transaction_id = N` and no
    // real ticks. Initialising to `start_id - 1` lets the
    // `last_applied >= highest_seen` break fire on that first
    // progress tick instead of looping until the global deadline.
    let mut last_applied: i64 = (start_id - 1).max(0);
    let mut highest_seen: i64 = 0;

    let mut backoff = ExponentialBackoff::new();
    let mut reconnects: u32 = 0;

    'outer: loop {
        let resume_start = if last_applied > 0 {
            Some(last_applied + 1)
        } else if start_id > 0 {
            Some(start_id)
        } else {
            None
        };
        let mut stream = match subscribe_unshielded_transactions(
            indexer_url,
            bech32_address,
            resume_start,
        )
        .await
        {
            Ok(s) => s,
            Err(e) => {
                if reconnects >= MAX_RECONNECTS {
                    return Err(anyhow!(
                        "unshielded subscription failed to (re)open after \
                         {MAX_RECONNECTS} attempts: {e}"
                    ));
                }
                reconnects += 1;
                let wait = backoff.next_delay();
                tracing::warn!(
                    attempt = reconnects,
                    delay_ms = wait.as_millis(),
                    "unshielded subscription open failed: {e}; retrying after backoff"
                );
                tokio::time::sleep(wait).await;
                continue;
            }
        };

        loop {
            match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, stream.next()).await {
                Err(_) => break 'outer, // idle = caught up
                Ok(None) => break 'outer,
                Ok(Some(Err(e))) => {
                    if reconnects >= MAX_RECONNECTS {
                        return Err(anyhow!(
                            "unshielded subscription dropped after {MAX_RECONNECTS} \
                             reconnect attempts: {e}"
                        ));
                    }
                    reconnects += 1;
                    let wait = backoff.next_delay();
                    tracing::warn!(
                        attempt = reconnects,
                        delay_ms = wait.as_millis(),
                        "unshielded subscription dropped at last_applied={last_applied}: {e}; \
                         reconnecting"
                    );
                    tokio::time::sleep(wait).await;
                    continue 'outer;
                }
                Ok(Some(Ok(tick))) => {
                    backoff.reset();
                    if tick.is_progress() {
                        if let Some(h) = tick.highest_transaction_id {
                            highest_seen = highest_seen.max(h);
                        }
                        collected.push(tick);
                        if last_applied >= highest_seen {
                            break 'outer;
                        }
                        continue;
                    }
                    if let Some(id) = tick.transaction_id {
                        last_applied = last_applied.max(id);
                    }
                    collected.push(tick);
                    if highest_seen > 0 && last_applied >= highest_seen {
                        break 'outer;
                    }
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
    let mut out = Vec::new();
    let mut max_id: i64 = skip_below.saturating_sub(1);

    let mut backoff = ExponentialBackoff::new();
    let mut reconnects: u32 = 0;

    'outer: loop {
        let resume_start = if max_id >= 0 {
            Some(max_id + 1)
        } else if start_id > 0 {
            Some(start_id)
        } else {
            Some(0)
        };
        let mut stream = match subscribe_dust_ledger_events(indexer_url, resume_start).await {
            Ok(s) => s,
            Err(e) => {
                if reconnects >= MAX_RECONNECTS {
                    return Err(anyhow!(
                        "dust subscription failed to (re)open after {MAX_RECONNECTS} \
                         attempts: {e}"
                    ));
                }
                reconnects += 1;
                let wait = backoff.next_delay();
                tracing::warn!(
                    attempt = reconnects,
                    delay_ms = wait.as_millis(),
                    "dust subscription open failed: {e}; retrying after backoff"
                );
                tokio::time::sleep(wait).await;
                continue;
            }
        };

        loop {
            match tokio::time::timeout(DRAIN_IDLE_TIMEOUT, stream.next()).await {
                Err(_) => break 'outer, // idle = caught up
                Ok(None) => break 'outer,
                Ok(Some(Err(e))) => {
                    if reconnects >= MAX_RECONNECTS {
                        return Err(anyhow!(
                            "dust subscription dropped after {MAX_RECONNECTS} \
                             reconnect attempts: {e}"
                        ));
                    }
                    reconnects += 1;
                    let wait = backoff.next_delay();
                    tracing::warn!(
                        attempt = reconnects,
                        delay_ms = wait.as_millis(),
                        "dust subscription dropped at max_id={max_id}: {e}; reconnecting"
                    );
                    tokio::time::sleep(wait).await;
                    continue 'outer;
                }
                Ok(Some(Ok(ev))) => {
                    backoff.reset();
                    if ev.id > max_id {
                        out.push(ev.raw.clone());
                        max_id = ev.id;
                    }
                    if ev.max_id <= ev.id {
                        break 'outer;
                    }
                }
            }
        }
    }
    Ok((out, max_id))
}
