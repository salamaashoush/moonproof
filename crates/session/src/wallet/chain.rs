//! CLI-level chain plumbing: thin layer over
//! [`moonproof_wallet::session`].
//!
//! The session-level orchestration (network identity, wallet
//! derivation, indexer-driven sync, prove + sign + submit) lives in
//! the wallet crate so the Flutter SDK and integration tests share
//! the same code path. This module keeps the CLI-specific glue:
//! layered config → `NetworkConfig`, disk-backed snapshot
//! persistence, pending-tx + tx-history recording, and the
//! `WaitMode → SubmissionStage` mapping (kept in the CLI layer).
//!
//! Re-exports the session primitives so existing CLI call sites
//! (`crate::wallet::chain::WalletSession`,
//! `crate::wallet::chain::sync_wallet_resumable`, …) keep working.

use anyhow::{anyhow, Context, Result};
use moonproof_node_client::{SubmissionEvent, SubmissionStage};

pub use moonproof_wallet::facade::FacadeState;
pub use moonproof_wallet::session::{
    build_engine_provider, connect_node, derive_wallet, network_id_for_chain_kind,
    sync_wallet_fresh, sync_wallet_resumable, ttl_from, wait_for_dust_balance,
    wait_for_native_balance, NetworkConfig, SubmissionOutcome, WalletSession, INDEXER_SYNC_TIMEOUT,
    TRANSACTION_TTL_SECS,
};

use moonproof_config::resolver;
use moonproof_wallet::UnprovenTransactionRecipe;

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

    NetworkConfig {
        name: network_name,
        indexer_http,
        node_ws,
        proof_server_url: net.proof_server_url.clone(),
        proof_server_remote_url: None,
        network_id,
        chain_kind,
    }
    .authenticated_from_env()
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
        .map_or_else(
            || std::env::current_dir().context("resolving current directory"),
            Ok,
        )?;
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
    private_state_cfg: Option<&moonproof_config::schema::PrivateStateSection>,
) -> Result<FacadeState> {
    use moonproof_contracts::providers::{WalletStore, WalletStoreConfig};
    use moonproof_wallet::WalletSnapshot;

    if private_state_cfg.and_then(|c| c.disabled) == Some(true) {
        return sync_wallet_fresh(session).await;
    }
    let account_id = private_state_cfg
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let db_path = crate::wallet::private_state::resolve_wallet_disk_path(
        project_root,
        private_state_cfg,
        &account_id,
    );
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
            eprintln!(
                "note: wallet snapshot store unavailable ({e}); another moonproof process \
                 may be using this wallet — syncing from genesis without persistence"
            );
            return sync_wallet_fresh(session).await;
        }
    };

    // The chain instance we're talking to right now. Snapshots from a
    // different instance (chain reset behind the same network name)
    // must never be resumed — applied indexes from one chain corrupt
    // state on another, even when every watermark looks plausible.
    let current_chain_id = moonproof_wallet::session::chain_instance_id(session).await;

    // Try to restore the prior facade. Failure here (corrupt
    // snapshot, key material change) reverts to fresh-sync — never
    // block a balance / transfer / deploy on a bad cache.
    let prior_facade = match store.load().await {
        Ok(Some(snap)) => restore_snapshot(session, snap, current_chain_id.as_deref()).await,
        Ok(None) => None,
        Err(e) => {
            tracing::warn!("load wallet snapshot failed: {e}; falling back to fresh sync");
            None
        }
    };

    let mut replayed_from_genesis = prior_facade.is_none();
    let synced = match sync_wallet_resumable(session, prior_facade.clone()).await {
        Ok(s) => s,
        Err(e) if prior_facade.is_some() && is_stale_snapshot_error(&e) => {
            // Snapshot is out of step with chain state (chain reset
            // wiped events the snapshot expects, or dust generation
            // tree shape shifted). Don't crash — drop the prior,
            // re-sync from genesis, and let the post-sync `save`
            // below overwrite the bad row.
            eprintln!(
                "note: wallet snapshot is stale for this chain ({e}); replaying from genesis"
            );
            replayed_from_genesis = true;
            sync_wallet_resumable(session, None).await?
        }
        Err(e) => return Err(e),
    };

    // Persist the updated snapshot. Failure here is logged but does
    // not propagate — the caller already has a valid FacadeState,
    // and the next run will simply re-do the sync from scratch.
    //
    // Guard against checkpoint regression: a partial sync (indexer
    // lagging or mid-restart) must never overwrite a snapshot that is
    // further ahead. A deliberate genesis replay (stale snapshot) is
    // the one case where lower indexes are correct.
    if replayed_from_genesis || !regresses_checkpoint(prior_facade.as_ref(), &synced) {
        if let Ok(snap) = WalletSnapshot::capture_for_chain(&synced, current_chain_id.clone()) {
            if let Err(e) = store.save(&snap).await {
                tracing::warn!("save wallet snapshot failed: {e}");
            }
        }
    } else {
        tracing::warn!(
            "skipping snapshot save: synced state is behind the stored checkpoint \
             (indexer lagging?); keeping the further-ahead snapshot"
        );
    }

    // Reconcile the pending-tx store against the chain while we're
    // already synced — without this, Submitted-stage entries stay
    // "PENDING" forever. Best-effort.
    if let Err(e) = reconcile_pending_transactions(
        session,
        project_root,
        private_state_cfg,
        i64::try_from(synced.chain_tip_ts().to_secs()).unwrap_or(i64::MAX),
    )
    .await
    {
        tracing::debug!("pending-tx reconciliation skipped: {e}");
    }

    Ok(synced)
}

async fn restore_snapshot(
    session: &WalletSession,
    snap: moonproof_wallet::WalletSnapshot,
    current_chain_id: Option<&str>,
) -> Option<FacadeState> {
    let snapshot_chain_mismatch = match (snap.chain_id.as_deref(), current_chain_id) {
        (Some(stored), Some(current)) => stored != current,
        // Legacy snapshot with no chain identity but the node
        // can tell us the current one: unverifiable, so replay
        // once — the re-save after the sync stamps it for good.
        (None, Some(_)) => true,
        _ => false,
    };
    if snapshot_chain_mismatch {
        eprintln!(
            "note: wallet snapshot can't be verified against this chain instance \
             (stored genesis {} vs current {}); replaying from genesis",
            snap.chain_id.as_deref().unwrap_or("unrecorded"),
            current_chain_id.unwrap_or("?")
        );
        None
    } else {
        let zswap = session.wallet.zswap_secret_keys();
        let dust_sk = session.wallet.dust_secret_key();
        // Need DustParameters for the restore call. Pull them
        // from chain params — same source as fresh sync.
        match moonproof_wallet::fetch_chain_parameters(&session.network.indexer_http).await {
            Ok(params) => match snap.restore(&zswap, &dust_sk, params.ledger_parameters.dust) {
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
}

/// Resolve still-pending entries in the disk pending-tx store:
///
/// - found on chain (indexer knows the hash) → mark `Success`;
/// - not found and past its TTL → mark `Failure` (the ledger's
///   replay protection guarantees an expired intent can never land);
/// - otherwise leave it pending.
///
/// Resolved entries get their `raw_tx_hex` payload dropped (it's only
/// useful for re-broadcast while in flight) so the store doesn't grow
/// by tens of KB per transaction forever.
pub async fn reconcile_pending_transactions(
    session: &WalletSession,
    project_root: &std::path::Path,
    private_state_cfg: Option<&moonproof_config::schema::PrivateStateSection>,
    chain_time_secs: i64,
) -> Result<()> {
    use moonproof_contracts::providers::{
        DiskPendingTransactionsConfig, DiskPendingTransactionsStorage,
    };
    use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider, TransactionOffset};
    use moonproof_wallet::pending_tx::{
        PendingTransactionResult, PendingTransactionStatus, PendingTransactionsStorage,
    };

    let account_id = private_state_cfg
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let db_path = crate::wallet::private_state::resolve_wallet_disk_path(
        project_root,
        private_state_cfg,
        &account_id,
    );
    if !db_path.exists() {
        return Ok(());
    }
    let password = crate::wallet::private_state::session_password(session)?;
    let store = DiskPendingTransactionsStorage::open(DiskPendingTransactionsConfig {
        db_path,
        account_id,
        password,
    })
    .map_err(|e| anyhow!("open pending-tx store: {e}"))?;

    let pending = store
        .get_pending()
        .await
        .map_err(|e| anyhow!("read pending entries: {e}"))?;
    if pending.is_empty() {
        return Ok(());
    }

    let indexer = HttpIndexerClient::new(&session.network.indexer_http)
        .map_err(|e| anyhow!("indexer URL parse: {e}"))?;

    for mut entry in pending {
        // The entry's primary hash is the node-reported extrinsic
        // hash, which is NOT what the indexer indexes by — the
        // indexer uses the ledger transaction hash. Derive that (plus
        // the ledger identifiers) from the raw tx bytes we stored at
        // submit time; fall back to the stored hash for entries
        // without raw bytes.
        let ledger_lookup = entry
            .raw_tx_hex
            .as_ref()
            .and_then(|h| hex::decode(h).ok())
            .and_then(|bytes| moonproof_wallet::finalized_tx_handles(&bytes).ok());
        let lookup = match &ledger_lookup {
            Some(handles) => TransactionOffset::Hash(handles.tx_hash.clone()),
            None => TransactionOffset::Hash(entry.hash.trim_start_matches("0x").to_owned()),
        };
        let on_chain = match indexer.transactions(lookup).await {
            Ok(txs) => !txs.is_empty(),
            Err(e) => {
                tracing::debug!(hash = %entry.hash, "pending lookup failed: {e}");
                continue;
            }
        };
        let status = if on_chain {
            Some(PendingTransactionStatus::Success)
        } else if entry.ttl_expired(chain_time_secs) {
            Some(PendingTransactionStatus::Failure)
        } else {
            None
        };
        if let Some(status) = status {
            entry.result = Some(PendingTransactionResult {
                status,
                segments: Vec::new(),
            });
            entry.raw_tx_hex = None;
            store
                .upsert(entry)
                .await
                .map_err(|e| anyhow!("update pending entry: {e}"))?;
        }
    }
    Ok(())
}

/// Persist `facade` into the wallet's snapshot store. Used after a
/// successful submission so the pending spend-markers created by
/// recipe building survive the process — without this, a second
/// transfer issued before the next sync re-selects the same UTXOs
/// and is rejected by the node.
///
/// Best-effort like the rest of snapshot persistence: failures are
/// logged, never propagated.
pub async fn persist_wallet_state(session: &WalletSession, facade: &FacadeState) {
    use moonproof_contracts::providers::{WalletStore, WalletStoreConfig};
    use moonproof_wallet::WalletSnapshot;

    let cfg = match resolver::resolve() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("persist wallet state: resolve config failed: {e}");
            return;
        }
    };
    let private_state_cfg = cfg.merged.private_state.clone();
    if private_state_cfg
        .as_ref()
        .and_then(|c| c.disabled)
        .unwrap_or(false)
    {
        return;
    }
    let Some(project_root) = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
    else {
        return;
    };
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let db_path = crate::wallet::private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
        &account_id,
    );
    let password = match crate::wallet::private_state::session_password(session) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("persist wallet state: session password failed: {e}");
            return;
        }
    };
    let store = match WalletStore::open(WalletStoreConfig {
        db_path,
        account_id,
        password,
    }) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("persist wallet state: store open failed: {e}");
            return;
        }
    };
    let chain_id = moonproof_wallet::session::chain_instance_id(session).await;
    match WalletSnapshot::capture_for_chain(facade, chain_id) {
        Ok(snap) => {
            if let Err(e) = store.save(&snap).await {
                tracing::warn!("persist wallet state: save failed: {e}");
            }
        }
        Err(e) => tracing::warn!("persist wallet state: capture failed: {e}"),
    }
}

/// `true` when `synced` has a lower applied index than `prior` on any
/// sub-wallet — saving it would regress the on-disk checkpoint.
fn regresses_checkpoint(prior: Option<&FacadeState>, synced: &FacadeState) -> bool {
    let Some(prior) = prior else { return false };
    synced.unshielded_progress().applied_index < prior.unshielded_progress().applied_index
        || synced.shielded.progress().applied_index < prior.shielded.progress().applied_index
        || synced.dust.progress().applied_index < prior.dust.progress().applied_index
}

/// `true` for sync errors that mean "the snapshot's notion of
/// applied indexes / sub-wallet state no longer matches the chain"
/// — the recovery is to drop the snapshot and replay from genesis.
///
/// The drains return a typed [`moonproof_wallet::WalletError::StaleSnapshot`]
/// when the indexer's watermark proves the chain lost events the
/// snapshot already applied. The substring fallbacks cover replay
/// errors that surface from the ledger crates as stringly-typed
/// serialization failures (dust tree non-linearity, shielded merkle
/// index mismatch).
fn is_stale_snapshot_error(err: &anyhow::Error) -> bool {
    if let Some(we) = err.downcast_ref::<moonproof_wallet::error::WalletError>() {
        if matches!(
            we,
            moonproof_wallet::error::WalletError::StaleSnapshot { .. }
        ) {
            return true;
        }
    }
    let s = err.to_string().to_lowercase();
    s.contains("non-linearly")
        || s.contains("non-monotonic")
        || (s.contains("inserted") && s.contains("expected to insert"))
        || s.contains("merkle tree index mismatch")
        || s.contains("stale snapshot")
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

struct SubmissionStore {
    db_path: std::path::PathBuf,
    account_id: String,
    password: std::sync::Arc<dyn moonproof_contracts::providers::PrivateStoragePassword>,
}

fn submission_store(session: &WalletSession) -> Result<Option<SubmissionStore>> {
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
        return Ok(None);
    }
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .map_or_else(
            || std::env::current_dir().context("resolving current directory"),
            Ok,
        )?;
    let account_id = private_state_cfg
        .as_ref()
        .and_then(|c| c.account_id.clone())
        .unwrap_or_else(|| crate::wallet::private_state::default_account_id(session));
    let db_path = crate::wallet::private_state::resolve_wallet_disk_path(
        &project_root,
        private_state_cfg.as_ref(),
        &account_id,
    );
    let password = crate::wallet::private_state::session_password(session)?;
    Ok(Some(SubmissionStore {
        db_path,
        account_id,
        password,
    }))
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
    use moonproof_contracts::providers::{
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

    let Some(SubmissionStore {
        db_path,
        account_id,
        password,
    }) = submission_store(session)?
    else {
        return Ok(());
    };

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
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
        ttl_secs: i64::try_from(TRANSACTION_TTL_SECS).ok(),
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

/// How far ahead a registration may wait for its NIGHT to generate the
/// fee before [`register_unregistered_night`] gives up.
const MAX_GENERATION_WAIT_SECS: u64 = 600;

/// What [`register_unregistered_night`] did.
pub enum DustRegistration {
    /// The registration landed, covering `utxos` NIGHT UTXOs.
    Registered {
        event: SubmissionEvent,
        utxos: usize,
    },
    /// Every available NIGHT UTXO already generates dust.
    NothingToRegister,
}

/// Register `synced`'s unregistered NIGHT UTXOs for dust generation to
/// the session's own dust address, and submit at `stage`.
///
/// A first registration pays its fee from the dust its NIGHT generated
/// since landing, which a just-funded UTXO has not yet generated. When
/// the recipe builder reports when it will have, this waits for the
/// chain to reach that time and builds again, as midnight-wallet's
/// `estimateRegistration` + `waitForGeneratedDust` do.
pub async fn register_unregistered_night(
    session: &WalletSession,
    mut synced: FacadeState,
    stage: SubmissionStage,
) -> Result<DustRegistration> {
    use moonproof_ledger::ledger::dust::DustPublicKey;
    use moonproof_wallet::dust::FeeCoverageEstimate;
    use moonproof_wallet::{build_registration_recipe, RegistrationParams, WalletError};

    let dust_pk = DustPublicKey::from(session.wallet.dust_secret_key());
    loop {
        let candidates: Vec<_> = synced
            .unshielded
            .available()
            .filter(|u| !u.meta.registered_for_dust_generation)
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Ok(DustRegistration::NothingToRegister);
        }
        let block_ts = synced.chain_tip_ts();
        let params = RegistrationParams {
            night_signing_key: &session.wallet.signing_key,
            night_verifying_key: &session.wallet.verifying_key,
            dust_secret_key: None,
            ttl: ttl_from(block_ts),
            current_time: block_ts,
        };
        let mut rng = rand::rngs::OsRng;
        match build_registration_recipe(&mut rng, synced.clone(), &candidates, dust_pk, &params) {
            Ok((signed, _)) => {
                let event = submit_signed_recipe(session, signed.recipe, stage).await?;
                return Ok(DustRegistration::Registered {
                    event,
                    utxos: candidates.len(),
                });
            }
            Err(WalletError::InsufficientDustForFee {
                estimate: FeeCoverageEstimate::Reachable { seconds, at },
                ..
            }) if seconds <= MAX_GENERATION_WAIT_SECS => {
                tracing::info!(
                    "waiting {seconds}s for generated DUST to cover the registration fee"
                );
                while synced.chain_tip_ts() < at {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    synced = sync_wallet_resumable(session, Some(synced)).await?;
                }
            }
            Err(e) => return Err(anyhow!("build_registration_recipe: {e}")),
        }
    }
}
