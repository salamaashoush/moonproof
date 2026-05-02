//! CLI-level chain plumbing: thin layer over
//! [`moonproof_wallet::session`].
//!
//! The session-level orchestration (network identity, wallet
//! derivation, indexer-driven sync, prove + sign + submit) lives in
//! the wallet crate so the Flutter SDK and integration tests share
//! the same code path. This module keeps the CLI-specific glue:
//! layered config → `NetworkConfig`, disk-backed snapshot
//! persistence, pending-tx + tx-history recording, and the
//! `WaitMode → SubmissionStage` mapping.
//!
//! Re-exports the session primitives so existing CLI call sites
//! (`crate::wallet::chain::WalletSession`,
//! `crate::wallet::chain::sync_wallet_resumable`, …) keep working.

use anyhow::{anyhow, Context, Result};
use moonproof_node_client::{SubmissionEvent, SubmissionStage};

pub use moonproof_wallet::facade::FacadeState;
pub use moonproof_wallet::session::{
    assert_not_mainnet, build_engine_provider, connect_node, derive_wallet,
    network_id_for_chain_kind, sync_wallet_fresh, sync_wallet_resumable, ttl_from,
    wait_for_dust_balance, wait_for_native_balance, NetworkConfig, SubmissionOutcome,
    WalletSession, INDEXER_SYNC_TIMEOUT, TRANSACTION_TTL_SECS,
};

use moonproof_wallet::UnprovenTransactionRecipe;

use crate::cli::WaitMode;
use crate::config::resolver;

/// Resolve a network preset by name (e.g. `--network localdev`) or
/// fall back to `[dev] default_network` from the merged config.
pub fn resolve_network(name: Option<&str>) -> Result<NetworkConfig> {
    let resolved = resolver::resolve().context("loading layered config")?;
    let merged = &resolved.merged;
    let network_name = match name {
        Some(n) => n.to_owned(),
        None => merged
            .dev
            .as_ref()
            .and_then(|d| d.default_network.clone())
            .ok_or_else(|| {
                anyhow!(
                    "no network selected; pass --network <name> or set [dev] default_network in moonproof.toml"
                )
            })?,
    };

    let net = merged.networks.get(&network_name).ok_or_else(|| {
        anyhow!("network preset `{network_name}` is not defined in any config layer")
    })?;

    let indexer_http = net.indexer_http.clone().ok_or_else(|| {
        anyhow!("[networks.{network_name}] is missing `indexer_http`; add the GraphQL endpoint URL")
    })?;
    let node_ws = net.node_ws.clone().ok_or_else(|| {
        anyhow!("[networks.{network_name}] is missing `node_ws`; add the substrate WS URL")
    })?;
    let chain_kind = net
        .chain_kind
        .clone()
        .unwrap_or_else(|| network_name.clone());
    let network_id = network_id_for_chain_kind(&chain_kind, &network_name);

    Ok(NetworkConfig {
        name: network_name,
        indexer_http,
        node_ws,
        proof_server_url: net.proof_server_url.clone(),
        proof_server_remote_url: None,
        network_id,
        chain_kind,
    })
}

/// Drain the indexer subscriptions for `wallet`, fold them into a
/// [`moonproof_wallet::FacadeState`], and return the synced view.
/// Reads `[private_state]` from the merged config and transparently
/// loads / saves the wallet snapshot from the redb store. Set
/// `[private_state] disabled = true` to opt out of persistence.
pub async fn sync_wallet(session: &WalletSession) -> Result<FacadeState> {
    let cfg = resolver::resolve().context("loading layered config for sync")?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));
    let private_state_cfg = cfg.merged.private_state.clone();
    sync_wallet_persisted(session, &project_root, private_state_cfg.as_ref()).await
}

/// Sync `session` against the indexer, transparently loading any
/// prior wallet snapshot from the disk store and saving the updated
/// snapshot afterwards.
///
/// Pass `None` for `private_state_cfg` to opt out of persistence and
/// fall back to `sync_wallet_fresh`. With a config, the wallet
/// snapshot is keyed by `account_id` (defaulting to
/// `hex(owner_bytes)`) inside the redb file at `private_state.path`.
pub async fn sync_wallet_persisted(
    session: &WalletSession,
    project_root: &std::path::Path,
    private_state_cfg: Option<&crate::config::schema::PrivateStateSection>,
) -> Result<FacadeState> {
    use moonproof_runtime::providers::{WalletStore, WalletStoreConfig};
    use moonproof_wallet::WalletSnapshot;

    if private_state_cfg.map(|c| c.disabled).unwrap_or(None) == Some(true) {
        return sync_wallet_fresh(session).await;
    }
    let db_path =
        crate::wallet::private_state::resolve_wallet_disk_path(project_root, private_state_cfg);
    let account_id = private_state_cfg
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let password = match crate::wallet::private_state::session_password(session) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("wallet snapshot persistence disabled: {e}; falling back to fresh sync");
            return sync_wallet_fresh(session).await;
        }
    };
    let store = match WalletStore::open(WalletStoreConfig {
        db_path,
        account_id,
        password,
    }) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("WalletStore open failed: {e}; falling back to fresh sync");
            return sync_wallet_fresh(session).await;
        }
    };

    // Try to restore the prior facade. Failure here (corrupt
    // snapshot, key material change) reverts to fresh-sync — never
    // block a balance / transfer / deploy on a bad cache.
    let prior_facade = match store.load().await {
        Ok(Some(snap)) => {
            let zswap = session.wallet.zswap_secret_keys();
            let dust_sk = session.wallet.dust_secret_key();
            // Need DustParameters for the restore call. Pull them
            // from chain params — same source as fresh sync.
            match moonproof_wallet::fetch_chain_parameters(&session.network.indexer_http).await {
                Ok(params) => match snap.restore(&zswap, &dust_sk, params.dust.clone()) {
                    Ok(facade) => Some(facade),
                    Err(e) => {
                        tracing::warn!(
                            "restore wallet snapshot failed: {e}; falling back to fresh sync"
                        );
                        None
                    }
                },
                Err(e) => {
                    tracing::warn!(
                        "fetch chain parameters for snapshot restore failed: {e}; \
                         falling back to fresh sync"
                    );
                    None
                }
            }
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("load wallet snapshot failed: {e}; falling back to fresh sync");
            None
        }
    };

    let synced = match sync_wallet_resumable(session, prior_facade.clone()).await {
        Ok(s) => s,
        Err(e) if prior_facade.is_some() && is_stale_snapshot_error(&e) => {
            // Snapshot is out of step with chain state (chain reset
            // wiped events the snapshot expects, or dust generation
            // tree shape shifted). Don't crash — drop the prior,
            // re-sync from genesis, and let the post-sync `save`
            // below overwrite the bad row.
            tracing::warn!(
                "stale snapshot detected ({e}); replaying from genesis and \
                 overwriting the snapshot"
            );
            sync_wallet_resumable(session, None).await?
        }
        Err(e) => return Err(e),
    };

    // Persist the updated snapshot. Failure here is logged but does
    // not propagate — the caller already has a valid FacadeState,
    // and the next run will simply re-do the sync from scratch.
    if let Ok(snap) = WalletSnapshot::capture(&synced) {
        if let Err(e) = store.save(&snap).await {
            tracing::warn!("save wallet snapshot failed: {e}");
        }
    }

    Ok(synced)
}

/// `true` for sync errors that mean "the snapshot's notion of
/// applied indexes / sub-wallet state no longer matches the chain"
/// — the recovery is to drop the snapshot and replay from genesis.
///
/// We match on substrings rather than typed variants because the
/// underlying replay errors (dust tree non-linearity, shielded
/// merkle index mismatch, unshielded UTXO id collision) come back as
/// `WalletError::Serialization`/anyhow-wrapped strings. A future
/// pass should add a typed `WalletError::StaleSnapshot` variant and
/// match on that instead — fix at the source, not here.
fn is_stale_snapshot_error(err: &anyhow::Error) -> bool {
    let s = err.to_string().to_lowercase();
    s.contains("non-linearly")
        || s.contains("non-monotonic")
        || s.contains("inserted") && s.contains("expected to insert")
        || s.contains("merkle tree index mismatch")
        || s.contains("snapshot")
}

/// Convert the user-facing `--wait submitted|in-block|finalized`
/// choice into a node-client [`SubmissionStage`].
#[must_use]
pub fn wait_mode_to_stage(mode: WaitMode) -> SubmissionStage {
    match mode {
        WaitMode::Submitted => SubmissionStage::Submitted,
        WaitMode::InBlock => SubmissionStage::InBlock,
        WaitMode::Finalized => SubmissionStage::Finalized,
    }
}

/// Sign + prove + serialize + submit through
/// [`moonproof_wallet::session::submit_signed_recipe`], then record
/// the submission into the CLI's pending-tx + tx-history stores
/// (best-effort). CLI-flavored entry point — preserves the existing
/// caller signature so commands keep using
/// `crate::wallet::chain::submit_signed_recipe(...)`.
pub async fn submit_signed_recipe(
    session: &WalletSession,
    recipe: UnprovenTransactionRecipe,
    stage: SubmissionStage,
) -> Result<SubmissionEvent> {
    let outcome = moonproof_wallet::session::submit_signed_recipe(session, recipe, stage).await?;
    if let Err(e) = record_submission(session, &outcome.event, &outcome.raw_tx_bytes).await {
        tracing::warn!("recording submission to pending-tx + tx-history failed: {e}");
    }
    Ok(outcome.event)
}

/// Record `event` into the wallet's pending-tx + tx-history stores
/// (when the disk private-state config is enabled). Best-effort: any
/// failure to open the store, encrypt, or write is logged by the
/// caller but never propagated.
async fn record_submission(
    session: &WalletSession,
    event: &SubmissionEvent,
    tx_bytes: &[u8],
) -> Result<()> {
    use moonproof_runtime::providers::{
        DiskPendingTransactionsConfig, DiskPendingTransactionsStorage,
        DiskTransactionHistoryConfig, DiskTransactionHistoryStorage,
    };
    use moonproof_wallet::pending_tx::{
        PendingTransactionEntry, PendingTransactionResult, PendingTransactionStatus,
        PendingTransactionsStorage,
    };
    use moonproof_wallet::tx_history::{
        TransactionHistoryEntry, TransactionHistoryStatus, TransactionHistoryStorage,
    };

    let cfg = match resolver::resolve() {
        Ok(c) => c,
        Err(e) => {
            return Err(anyhow!("resolve config: {e}"));
        }
    };
    let private_state_cfg = cfg.merged.private_state.clone();
    if private_state_cfg
        .as_ref()
        .and_then(|c| c.disabled)
        .unwrap_or(false)
    {
        return Ok(());
    }
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));
    let db_path = crate::wallet::private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
    );
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let password = crate::wallet::private_state::session_password(session)?;

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let tx_hash = event.tx_hash().to_owned();
    let stage = event.stage();
    let block = event.block().map(|(h, n)| (h.to_owned(), n));

    // Pending-tx entry. Mark Success when the chain has reported the
    // tx in a block (InBlock or Finalized). Submitted-only events
    // stay pending until a future sync observes the block.
    let pending = DiskPendingTransactionsStorage::open(DiskPendingTransactionsConfig {
        db_path: db_path.clone(),
        account_id: account_id.clone(),
        password: password.clone(),
    })
    .map_err(|e| anyhow!("open pending-tx store: {e}"))?;
    let entry = PendingTransactionEntry {
        hash: tx_hash.clone(),
        creation_time_ms: now_ms,
        segment_ids: Vec::new(),
        ttl_secs: Some(TRANSACTION_TTL_SECS as i64),
        raw_tx_hex: Some(hex::encode(tx_bytes)),
        result: match stage {
            SubmissionStage::Submitted => None,
            SubmissionStage::InBlock | SubmissionStage::Finalized => {
                Some(PendingTransactionResult {
                    status: PendingTransactionStatus::Success,
                    segments: Vec::new(),
                })
            }
        },
    };
    pending
        .upsert(entry)
        .await
        .map_err(|e| anyhow!("upsert pending-tx: {e}"))?;

    // Tx-history entry. Only write once we've observed the block —
    // history is "what happened on chain", and a Submitted-only
    // event hasn't crossed that line yet.
    if matches!(stage, SubmissionStage::InBlock | SubmissionStage::Finalized) {
        let history = DiskTransactionHistoryStorage::open(DiskTransactionHistoryConfig {
            db_path,
            account_id,
            password,
        })
        .map_err(|e| anyhow!("open tx-history store: {e}"))?;
        let mut extra = serde_json::Map::new();
        extra.insert(
            "stage".to_owned(),
            serde_json::Value::String(stage.as_tag().to_owned()),
        );
        if let Some((block_hash, block_height)) = block {
            extra.insert(
                "block_hash".to_owned(),
                serde_json::Value::String(block_hash),
            );
            extra.insert(
                "block_height".to_owned(),
                serde_json::Value::Number(block_height.into()),
            );
        }
        extra.insert(
            "submitted_at_unix_ms".to_owned(),
            serde_json::Value::Number(now_ms.into()),
        );
        let entry = TransactionHistoryEntry {
            hash: tx_hash,
            protocol_version: moonproof_wallet::ProtocolVersion(8),
            status: TransactionHistoryStatus::Success,
            identifiers: None,
            timestamp_ms: Some(now_ms),
            fees: None,
            shielded: None,
            unshielded: None,
            dust: None,
            extra: serde_json::Value::Object(extra),
        };
        history
            .upsert(entry)
            .await
            .map_err(|e| anyhow!("upsert tx-history: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_mode_to_stage_preserves_user_choice() {
        assert_eq!(
            wait_mode_to_stage(WaitMode::Submitted),
            SubmissionStage::Submitted
        );
        assert_eq!(
            wait_mode_to_stage(WaitMode::InBlock),
            SubmissionStage::InBlock
        );
        assert_eq!(
            wait_mode_to_stage(WaitMode::Finalized),
            SubmissionStage::Finalized
        );
    }
}
