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

/// Hard ceiling on indexer-driven sync. Per RFC §"wallet balance":
/// 60s timeout = hard error.
pub const INDEXER_SYNC_TIMEOUT: StdDuration = StdDuration::from_secs(60);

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
    let params = fetch_chain_parameters(&session.network.indexer_http)
        .await
        .map_err(|e| anyhow!("fetch chain parameters: {e}"))?;
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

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

    let unshielded_ticks = drain_unshielded_from(
        &session.network.indexer_http,
        &session.wallet.bech32_address,
        unshielded_start,
    )
    .await?;
    let facade = fold_unshielded_ticks(facade, session.wallet.owner_bytes(), unshielded_ticks)
        .map_err(|e| anyhow!("fold unshielded ticks: {e}"))?;

    let shielded_ticks =
        drain_shielded_from(&session.network.indexer_http, &session.wallet, shielded_start)
            .await
            .with_context(|| "draining shielded transaction subscription")?;
    let facade = fold_shielded_ticks(facade, &zswap_keys, shielded_ticks)
        .map_err(|e| anyhow!("fold shielded ticks: {e}"))?;

    let dust_blobs = drain_dust_from(&session.network.indexer_http, dust_start).await?;
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)
        .map_err(|e| anyhow!("fold dust events: {e}"))?;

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
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, sub.next()).await {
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
                if !is_progress {
                    out.push(tick);
                    continue;
                }
                out.push(tick);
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
    let mut last_applied: i64 = 0;
    let mut highest_seen: i64 = 0;
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;

    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for the indexer to drain unshielded transactions for {bech32_address}",
                INDEXER_SYNC_TIMEOUT.as_secs()
            );
        }
        let remaining = deadline.saturating_duration_since(now);
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) => {
                anyhow::bail!(
                    "timed out after {}s waiting for the indexer to drain unshielded transactions for {bech32_address}",
                    INDEXER_SYNC_TIMEOUT.as_secs()
                );
            }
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
            }
        }
    }
    Ok(collected)
}

/// Drain the indexer's global `dustLedgerEvents` subscription. Walks
/// from `start_id` (or 0 for full replay) until `ev.max_id <= ev.id`
/// or the timeout fires.
async fn drain_dust_from(indexer_url: &str, start_id: i64) -> Result<Vec<String>> {
    let start = if start_id > 0 { Some(start_id) } else { Some(0) };
    let mut stream = subscribe_dust_ledger_events(indexer_url, start)
        .await
        .map_err(|e| anyhow!("open dustLedgerEvents subscription: {e}"))?;
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    let mut max_id: i64 = -1;

    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for the indexer to drain dust events",
                INDEXER_SYNC_TIMEOUT.as_secs()
            );
        }
        let remaining = deadline.saturating_duration_since(now);
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) => {
                anyhow::bail!(
                    "timed out after {}s waiting for the indexer to drain dust events",
                    INDEXER_SYNC_TIMEOUT.as_secs()
                );
            }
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
    Ok(out)
}
