//! Reactive sync surface — streaming-fold model matching
//! midnight-wallet's `Sync.ts`.
//!
//! Three long-lived indexer subscriptions (unshielded, shielded,
//! dust) multiplex via `tokio::select!`. Each event folds into a
//! single shared [`FacadeState`] the moment it arrives — no
//! drain-to-Vec batches, no global / idle timeouts. The Dart side
//! sees `SyncEvent` ticks (`balances`, `progress`, `status`,
//! `failed`) push live as the chain advances.
//!
//! On any subscription drop or error we close everything, emit
//! `failed` + `status=reconnecting`, back off (1s → 60s cap), and
//! restart the whole setup. Backoff resets on the first event of a
//! fresh run.

use std::time::Duration;

use flutter_rust_bridge::frb;
use futures::StreamExt;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, HttpIndexerClient, PublicDataProvider,
};
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_wallet::dust::SyncProgressUpdate as DustProgressUpdate;
use moonproof_wallet::facade::{
    fetch_chain_parameters, fold_dust_events, fold_shielded_ticks, fold_unshielded_ticks,
};
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    dust_wallet_balance, ChainParameters, DustState, FacadeState, TokenType, UnshieldedState,
};

use super::wallet::Session;
use crate::frb_generated::StreamSink;

/// Flat-shape sync event tagged by `kind`. Variants:
///
/// - `"balances"` — populates `night_atomic` + `dust_atomic`.
/// - `"progress"` — populates the per-sub-wallet applied/highest
///   indexes plus `is_synced` + `is_connected`.
/// - `"status"` — populates `status` (`"online"` | `"offline"` |
///   `"reconnecting"`).
/// - `"failed"` — populates `error`.
/// - `"notice"` — one-time informational message for the UI
///   (populates `error` with the text), e.g. "the on-disk activity
///   store was unreadable and has been set aside".
///
/// One struct (rather than a Rust enum) so flutter_rust_bridge can
/// codegen Dart bindings without freezed.
#[derive(Debug, Clone, Default)]
pub struct SyncEvent {
    pub kind: String,

    pub night_atomic: Option<String>,
    pub dust_atomic: Option<String>,
    /// True when at least one available NIGHT UTxO is registered for
    /// dust generation — the wallet's "dust designation" status. Lets
    /// the UI show "Generating dust" accurately even before any dust
    /// has accrued (matches Lace's `getDesignationTargetType`).
    pub night_registered: Option<bool>,

    pub status: Option<String>,
    pub error: Option<String>,

    pub unshielded_applied: Option<i64>,
    pub unshielded_highest: Option<i64>,
    pub shielded_applied: Option<i64>,
    pub shielded_highest: Option<i64>,
    pub dust_applied: Option<i64>,
    pub dust_highest: Option<i64>,
    pub is_synced: Option<bool>,
    pub is_connected: Option<bool>,
}

impl SyncEvent {
    fn balances(night: u128, dust: u128, night_registered: bool) -> Self {
        Self {
            kind: "balances".to_owned(),
            night_atomic: Some(night.to_string()),
            dust_atomic: Some(dust.to_string()),
            night_registered: Some(night_registered),
            ..Default::default()
        }
    }

    fn progress(facade: &FacadeState) -> Self {
        let p = facade.progress();
        Self {
            kind: "progress".to_owned(),
            unshielded_applied: Some(p.unshielded.applied_index as i64),
            unshielded_highest: Some(p.unshielded.highest_relevant_wallet_index as i64),
            shielded_applied: Some(p.shielded.applied_index as i64),
            shielded_highest: Some(p.shielded.highest_relevant_wallet_index as i64),
            dust_applied: Some(p.dust.applied_index as i64),
            dust_highest: Some(p.dust.highest_relevant_wallet_index as i64),
            is_synced: Some(p.is_strictly_complete()),
            is_connected: Some(p.is_connected()),
            ..Default::default()
        }
    }

    fn status(s: &str) -> Self {
        Self {
            kind: "status".to_owned(),
            status: Some(s.to_owned()),
            ..Default::default()
        }
    }

    fn failed(err: String) -> Self {
        Self {
            kind: "failed".to_owned(),
            error: Some(err),
            ..Default::default()
        }
    }

    fn notice(msg: String) -> Self {
        Self {
            kind: "notice".to_owned(),
            error: Some(msg),
            ..Default::default()
        }
    }
}

const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
const OFFLINE_POLL: Duration = Duration::from_secs(2);
/// Refresh chain time on this cadence so dust folds use a recent
/// `current_time` (dust generation math is time-sensitive).
const CHAIN_TS_REFRESH: Duration = Duration::from_secs(15);

/// Drive a long-lived sync loop. Each underlying iteration opens
/// three subscriptions, multiplexes their events into a single
/// fold path, and lives until either the Dart sink drops or one of
/// the streams fails.
#[frb]
pub async fn session_subscribe_sync_events(
    session: &Session,
    sink: StreamSink<SyncEvent>,
) -> anyhow::Result<()> {
    let mut backoff = BACKOFF_INITIAL;
    let mut last_status: Option<&'static str> = None;

    loop {
        // Surface a pending corrupt-store quarantine exactly once —
        // the unreadable wallet.redb was renamed aside (never
        // deleted) when the session opened its activity stores.
        if let Some(quarantined) = session.take_corruption_notice().await {
            let msg = format!(
                "The local activity database could not be read and was set aside as {quarantined}. \
                 Transaction history recorded on this device starts fresh; on-chain funds are unaffected."
            );
            if sink.add(SyncEvent::notice(msg)).is_err() {
                return Ok(());
            }
        }

        if !session.is_online().await {
            if last_status != Some("offline") {
                tracing::info!("sync: waiting for sessionConnect (node WS not open)");
                if sink.add(SyncEvent::status("offline")).is_err() {
                    return Ok(());
                }
                last_status = Some("offline");
            }
            tokio::time::sleep(OFFLINE_POLL).await;
            continue;
        }

        match run_live_sync(session, &sink, &mut last_status).await {
            // Sink dropped — Dart subscriber gone, exit cleanly.
            Ok(SyncOutcome::SinkClosed) => return Ok(()),
            Ok(SyncOutcome::SessionOffline) => {
                // node WS dropped between events; loop back to
                // offline-poll.
                if last_status != Some("offline") {
                    let _ = sink.add(SyncEvent::status("offline"));
                    last_status = Some("offline");
                }
                continue;
            }
            Err(e) => {
                tracing::warn!(error = %e, "sync: live loop failed, reconnecting");
                if last_status != Some("reconnecting") {
                    if sink.add(SyncEvent::status("reconnecting")).is_err() {
                        return Ok(());
                    }
                    last_status = Some("reconnecting");
                }
                if sink.add(SyncEvent::failed(format!("{e}"))).is_err() {
                    return Ok(());
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}

enum SyncOutcome {
    SinkClosed,
    SessionOffline,
}

/// One live-sync run. Opens subscriptions, folds incoming events
/// into the session's facade, emits `SyncEvent`s. Returns
/// `SinkClosed` when the Dart subscriber drops (clean shutdown) or
/// `SessionOffline` when the node WS goes away. Bubbles every
/// other failure to the caller for backoff + restart.
async fn run_live_sync(
    session: &Session,
    sink: &StreamSink<SyncEvent>,
    last_status: &mut Option<&'static str>,
) -> anyhow::Result<SyncOutcome> {
    let Some((session_view, prior)) = session.sync_inputs().await else {
        return Ok(SyncOutcome::SessionOffline);
    };

    tracing::info!(
        indexer = %moonproof_indexer_client::redact_project_id(&session_view.network.indexer_http),
        resume = prior.is_some(),
        "sync: opening live subscriptions"
    );

    let owner_bytes = session_view.wallet.owner_bytes();
    let zswap_keys = session_view.wallet.zswap_secret_keys();
    let dust_sk = session_view.wallet.dust_secret_key();
    let viewing_key = session_view
        .wallet
        .viewing_key_bech32m()
        .map_err(|e| anyhow::anyhow!("encoding shielded viewing key: {e}"))?;
    let bech32_address = session_view.wallet.bech32_address.clone();
    let indexer_http = session_view.network.indexer_http.clone();

    // Initial chain time. Dust folding needs a recent `current_time`
    // for the generation/decay math; we refresh it periodically
    // below.
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .map_err(|e| anyhow::anyhow!("fetch chain parameters: {e}"))?;
    let mut block_ts = Timestamp::from_secs(params.chain_time_secs);
    tracing::info!(
        chain_time_secs = params.chain_time_secs,
        "sync: chain time bootstrap"
    );

    let mut facade = match prior {
        Some(p) => p,
        // No in-session prior — try resuming from the persisted
        // snapshot (now that we have chain dust params + keys to
        // restore it). Falls back to a fresh empty facade (full
        // replay) when there's no snapshot or it's stale.
        None => match session
            .restore_persisted_facade(&zswap_keys, &dust_sk, params.ledger_parameters.dust)
            .await
        {
            Some(restored) => {
                tracing::info!(
                    unshielded_applied = restored.unshielded_progress().applied_index,
                    dust_applied = restored.dust.progress().applied_index,
                    "sync: resumed from persisted snapshot"
                );
                restored
            }
            None => FacadeState::new(
                ShieldedState::init_empty(&zswap_keys, session_view.network.network_id.clone()),
                UnshieldedState::empty(),
                DustState::init_empty(
                    params.ledger_parameters.dust,
                    &dust_sk,
                    session_view.network.network_id.clone(),
                ),
                session_view.network.network_id.clone(),
            ),
        },
    };

    // Builds read the chain time, fee prices and protocol version off
    // the facade, so it carries those of the tip the sync starts from.
    facade = session
        .fold_last_sync(&session_view.network, facade, block_ts.to_secs(), |f| {
            Ok(at_tip(f, &params))
        })
        .await?;

    // Subscriptions resume from `applied + 1`. Fresh state has
    // applied_index = 0 → start = None (full replay).
    let unshielded_start = {
        let p = facade.unshielded_progress().applied_index as i64;
        if p > 0 {
            Some(p + 1)
        } else {
            None
        }
    };
    let shielded_start = facade.shielded.progress().applied_index as i64 + 1;
    let dust_start = {
        let p = facade.dust.progress().applied_index as i64;
        if p > 0 {
            Some(p + 1)
        } else {
            Some(0)
        }
    };

    let mut unshielded_sub =
        subscribe_unshielded_transactions(&indexer_http, &bech32_address, unshielded_start)
            .await
            .map_err(|e| anyhow::anyhow!("subscribe unshielded: {e}"))?;

    let indexer =
        HttpIndexerClient::new(&indexer_http).map_err(|e| anyhow::anyhow!("indexer URL: {e}"))?;
    let session_id = indexer
        .connect(&viewing_key, None)
        .await
        .map_err(|e| anyhow::anyhow!("indexer rejected viewing key: {e}"))?;
    let mut shielded_sub =
        subscribe_shielded_transactions(&indexer_http, &session_id, Some(shielded_start))
            .await
            .map_err(|e| anyhow::anyhow!("subscribe shielded: {e}"))?;

    let mut dust_sub = subscribe_dust_ledger_events(&indexer_http, dust_start)
        .await
        .map_err(|e| anyhow::anyhow!("subscribe dust ledger events: {e}"))?;

    // Initial frame: tell the UI we're online + replay current
    // balances so the home screen flips off the loading spinner
    // immediately.
    if *last_status != Some("online") {
        if sink.add(SyncEvent::status("online")).is_err() {
            return Ok(SyncOutcome::SinkClosed);
        }
        *last_status = Some("online");
    }
    if !emit_balances_and_progress(sink, &facade, block_ts) {
        return Ok(SyncOutcome::SinkClosed);
    }

    let mut chain_ts_refresh = tokio::time::interval(CHAIN_TS_REFRESH);
    chain_ts_refresh.tick().await; // consume first immediate tick

    loop {
        tokio::select! {
            // Periodic chain-time refresh — dust folding's
            // generation/decay calculations are time-sensitive.
            _ = chain_ts_refresh.tick() => {
                match fetch_chain_parameters(&indexer_http).await {
                    Ok(p) => {
                        let new_ts = Timestamp::from_secs(p.chain_time_secs);
                        if new_ts != block_ts {
                            block_ts = new_ts;
                            tracing::debug!(chain_time_secs = p.chain_time_secs, "sync: chain time refreshed");
                        }
                        facade = session
                            .fold_last_sync(&session_view.network, facade, block_ts.to_secs(), |f| {
                                Ok(at_tip(f, &p))
                            })
                            .await?;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "sync: chain-time refresh failed (non-fatal)");
                    }
                }
            }
            // Online check — node WS may have dropped between
            // ticks. Cheap (read-lock).
            _ = tokio::time::sleep(Duration::from_secs(5)) => {
                if !session.is_online().await {
                    return Ok(SyncOutcome::SessionOffline);
                }
            }
            tick = unshielded_sub.next() => {
                match tick {
                    None => anyhow::bail!("unshielded subscription closed"),
                    Some(Err(e)) => anyhow::bail!("unshielded subscription error: {e}"),
                    Some(Ok(t)) => {
                        let id = t.transaction_id;
                        let highest = t.highest_transaction_id;
                        let is_progress = t.is_progress();
                        facade = session
                            .fold_last_sync(&session_view.network, facade, block_ts.to_secs(), |f| {
                                fold_unshielded_ticks(f, owner_bytes, std::iter::once(t))
                                    .map_err(|e| anyhow::anyhow!("fold unshielded tick: {e}"))
                            })
                            .await?;
                        tracing::debug!(
                            id = id.unwrap_or(-1),
                            highest = highest.unwrap_or(-1),
                            is_progress,
                            "sync: unshielded tick"
                        );
                        if !emit_balances_and_progress(sink, &facade, block_ts) {
                            return Ok(SyncOutcome::SinkClosed);
                        }
                    }
                }
            }
            tick = shielded_sub.next() => {
                match tick {
                    None => anyhow::bail!("shielded subscription closed"),
                    Some(Err(e)) => anyhow::bail!("shielded subscription error: {e:?}"),
                    Some(Ok(t)) => {
                        let highest_relevant = t.highest_relevant_zswap_end_index;
                        let is_progress = t.is_progress();
                        facade = session
                            .fold_last_sync(&session_view.network, facade, block_ts.to_secs(), |f| {
                                fold_shielded_ticks(f, &zswap_keys, std::iter::once(t))
                                    .map_err(|e| anyhow::anyhow!("fold shielded tick: {e}"))
                            })
                            .await?;
                        tracing::debug!(
                            highest_relevant = highest_relevant.unwrap_or(-1),
                            is_progress,
                            "sync: shielded tick"
                        );
                        if !emit_balances_and_progress(sink, &facade, block_ts) {
                            return Ok(SyncOutcome::SinkClosed);
                        }
                    }
                }
            }
            ev = dust_sub.next() => {
                match ev {
                    None => anyhow::bail!("dust subscription closed"),
                    Some(Err(e)) => anyhow::bail!("dust subscription error: {e}"),
                    Some(Ok(ev)) => {
                        let id = ev.id;
                        let max_id = ev.max_id;
                        let raw = ev.raw;
                        let mut folded = false;
                        facade = session
                            .fold_last_sync(&session_view.network, facade, block_ts.to_secs(), |f| {
                                if id <= f.dust.progress().applied_index as i64 {
                                    return Ok(f);
                                }
                                folded = true;
                                let (next, _changes) =
                                    fold_dust_events(f, &dust_sk, &[raw], block_ts).map_err(
                                        |e| anyhow::anyhow!("fold dust event {id}: {e}"),
                                    )?;
                                // Advance applied_index past this event so
                                // a reconnect resumes from id+1 instead
                                // of replaying.
                                let advanced_dust = next.dust.clone().update_progress(
                                    DustProgressUpdate::new()
                                        .with_applied_index(id as u64)
                                        .with_highest_relevant_wallet_index(
                                            (max_id.max(id)) as u64,
                                        ),
                                );
                                Ok(next.with_dust(advanced_dust))
                            })
                            .await?;
                        if folded {
                            tracing::debug!(id, max_id, "sync: dust event");
                            if !emit_balances_and_progress(sink, &facade, block_ts) {
                                return Ok(SyncOutcome::SinkClosed);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn emit_balances_and_progress(
    sink: &StreamSink<SyncEvent>,
    facade: &FacadeState,
    block_ts: Timestamp,
) -> bool {
    let native = TokenType::new("native");
    let night = facade.unshielded.available_balance(&native);
    let dust = dust_wallet_balance(&facade.dust, block_ts);
    let night_registered = facade
        .unshielded
        .available()
        .any(|u| u.meta.registered_for_dust_generation);
    if sink
        .add(SyncEvent::balances(night, dust, night_registered))
        .is_err()
    {
        return false;
    }
    if sink.add(SyncEvent::progress(facade)).is_err() {
        return false;
    }
    true
}

/// `facade` at the tip `params` describe.
fn at_tip(facade: FacadeState, params: &ChainParameters) -> FacadeState {
    facade
        .with_chain_tip_ts(Timestamp::from_secs(params.chain_time_secs))
        .with_ledger_parameters(params.ledger_parameters.clone())
        .with_protocol_version(params.protocol_version)
}
