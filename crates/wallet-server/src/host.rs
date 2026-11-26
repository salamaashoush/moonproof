//! Long-running wallet host: one continuously-synced wallet behind a
//! concurrency-safe handle.
//!
//! ## Reliability model
//!
//! - **Never loses sync.** A background task re-syncs on a fixed
//!   interval, resuming from the in-memory facade (delta drains, not
//!   genesis replays). Sync failures degrade `/ready` and retry with
//!   jittered exponential backoff forever — the loop never exits
//!   until shutdown.
//! - **Never trusts a stale checkpoint.** Snapshots are stamped with
//!   the node's genesis hash; a mismatch (chain reset behind the same
//!   network name) discards the snapshot and replays from genesis.
//!   Mid-run, a typed `StaleSnapshot` sync error triggers the same
//!   recovery automatically.
//! - **Concurrent-safe spending.** All state-mutating operations
//!   (transfer, dust registration) serialize on `submit_lock`, take
//!   the latest facade inside the critical section, and publish the
//!   post-spend state (pending markers included) before releasing
//!   it. Two concurrent transfer requests can never select the same
//!   UTXOs. Reads never block on the lock — they clone the watch
//!   cell.
//! - **Releases what the chain did not spend.** Every submission is
//!   followed past the stage its caller waits for. A transaction no
//!   block can hold releases everything it booked; one included as a
//!   partial success releases what its failed segments booked, once
//!   the indexer reports which those are.
//! - **Crash-safe persistence.** The facade is checkpointed to the
//!   same redb snapshot store the CLI uses (single atomic commit per
//!   save), guarded against checkpoint regression.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use moonproof_contracts::providers::{WalletStore, WalletStoreConfig};
use moonproof_node_client::{SubmissionEvent, SubmissionStage};
use moonproof_wallet::runtime::{ExponentialBackoff, WalletRuntime};
use moonproof_wallet::session::{
    prove_signed_recipe, sync_wallet_resumable, translate_submission_error, ttl_from,
    ProvingBackend, WalletSession, TRANSACTION_TTL_SECS,
};
use moonproof_wallet::{
    build_combined_outputs, build_facade_transfer_recipe, build_registration_recipe,
    ended_transaction_result, serialize_finalized, FacadeState, FinalizedTransaction,
    PendingTransactionStatus, RegistrationParams, SubmissionEnd, SubmissionWatch, TransferOptions,
    TransferSigningKeys, UnprovenTransactionRecipe, WalletSnapshot,
};
use tokio::sync::{Mutex, Notify, RwLock};

/// How long a submitted transaction is followed for its result. Twice
/// the TTL wallet-built transactions carry, so the TTL passes first.
const FOLLOW_LIMIT: Duration = Duration::from_secs(2 * TRANSACTION_TTL_SECS);

/// Liveness/health view served by `/ready`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HostHealth {
    /// `true` once the initial sync completed and the last round
    /// succeeded.
    pub synced: bool,
    /// Milliseconds since the last successful sync round; `null`
    /// before the first one.
    pub last_sync_age_ms: Option<u64>,
    /// Total successful sync rounds since startup.
    pub sync_rounds: u64,
    /// Consecutive failed rounds (0 when healthy).
    pub consecutive_failures: u32,
    /// Render of the last sync error, cleared on recovery.
    pub last_error: Option<String>,
    /// Chain instance identity (node genesis hash).
    pub chain_id: Option<String>,
}

#[derive(Debug)]
struct HealthInner {
    last_sync_at: Option<Instant>,
    sync_rounds: u64,
    consecutive_failures: u32,
    last_error: Option<String>,
}

/// One hosted wallet: session + live state + sync loop + stores.
pub struct WalletHost {
    /// Swapped on chain-reset recovery (the node connection and the
    /// chain identity both change); take a clone via
    /// [`WalletHost::session`].
    session: RwLock<Arc<WalletSession>>,
    pub runtime: WalletRuntime,
    /// Serializes every spend (build → submit → publish post-spend
    /// state) and each sync round's read-drain-publish cycle.
    submit_lock: Mutex<()>,
    store: Option<WalletStore>,
    chain_id: RwLock<Option<String>>,
    health: RwLock<HealthInner>,
    sync_interval: Duration,
    /// Poked by `/v1/sync/now` to cut the inter-round sleep short.
    sync_now: Notify,
}

/// How the host persists wallet snapshots.
pub struct HostPersistence {
    pub db_path: std::path::PathBuf,
    pub account_id: String,
    pub password: Arc<dyn moonproof_contracts::providers::PrivateStoragePassword>,
}

impl WalletHost {
    /// Connect, restore (or replay), and return a ready host. Spawn
    /// [`WalletHost::run_sync_loop`] on the returned `Arc` to keep it
    /// synced.
    pub async fn bootstrap(
        session: WalletSession,
        persistence: Option<HostPersistence>,
        sync_interval: Duration,
    ) -> Result<Arc<Self>> {
        let chain_id = moonproof_wallet::session::chain_instance_id(&session).await;

        let store = match persistence {
            Some(p) => Some(
                WalletStore::open(WalletStoreConfig {
                    db_path: p.db_path,
                    account_id: p.account_id,
                    password: p.password,
                })
                .map_err(|e| anyhow!("open wallet snapshot store: {e}"))?,
            ),
            None => None,
        };

        // Restore the prior snapshot when it verifiably belongs to
        // this chain instance; otherwise replay from genesis.
        let prior: Option<FacadeState> = match &store {
            Some(store) => match store.load().await {
                Ok(Some(snap)) => {
                    let verified = match (&snap.chain_id, &chain_id) {
                        (Some(stored), Some(current)) => stored == current,
                        (_, None) => true,
                        (None, Some(_)) => false,
                    };
                    if verified {
                        let zswap = session.wallet.zswap_secret_keys();
                        let dust_sk = session.wallet.dust_secret_key();
                        let params =
                            moonproof_wallet::fetch_chain_parameters(&session.network.indexer_http)
                                .await
                                .map_err(|e| anyhow!("fetch chain parameters: {e}"))?;
                        match snap.restore(&zswap, &dust_sk, params.ledger_parameters.dust) {
                            Ok(facade) => Some(facade),
                            Err(e) => {
                                tracing::warn!(
                                    "snapshot restore failed: {e}; replaying from genesis"
                                );
                                None
                            }
                        }
                    } else {
                        tracing::warn!(
                            stored = snap.chain_id.as_deref().unwrap_or("unrecorded"),
                            current = chain_id.as_deref().unwrap_or("?"),
                            "snapshot belongs to a different chain instance; replaying from genesis"
                        );
                        None
                    }
                }
                Ok(None) => None,
                Err(e) => {
                    tracing::warn!("snapshot load failed: {e}; replaying from genesis");
                    None
                }
            },
            None => None,
        };

        let resumed = prior.is_some();
        let initial = match sync_wallet_resumable(&session, prior).await {
            Ok(s) => s,
            Err(e) if resumed && is_stale_snapshot_error(&e) => {
                tracing::warn!(
                    "stale snapshot detected at bootstrap ({e}); replaying from genesis"
                );
                sync_wallet_resumable(&session, None).await?
            }
            Err(e) => return Err(e).context("initial wallet sync"),
        };

        let host = Arc::new(Self {
            session: RwLock::new(Arc::new(session)),
            runtime: WalletRuntime::new(initial.clone()),
            submit_lock: Mutex::new(()),
            store,
            chain_id: RwLock::new(chain_id),
            health: RwLock::new(HealthInner {
                last_sync_at: Some(Instant::now()),
                sync_rounds: 1,
                consecutive_failures: 0,
                last_error: None,
            }),
            sync_interval,
            sync_now: Notify::new(),
        });
        host.persist(&initial).await;
        Ok(host)
    }

    /// Perpetual sync loop. Never returns until the runtime's cancel
    /// token fires; failures degrade health and back off, they never
    /// kill the loop.
    pub async fn run_sync_loop(self: Arc<Self>) {
        let cancel = self.runtime.cancel_token();
        let mut backoff = ExponentialBackoff::new()
            .with_initial(Duration::from_secs(1))
            .with_max(Duration::from_secs(120))
            .with_jitter();

        let mut round: u64 = 0;
        while !cancel.is_cancelled() {
            round += 1;
            tracing::debug!(round, "host sync round start");
            match self.sync_round().await {
                Ok(()) => {
                    tracing::debug!(round, "host sync round ok");
                    backoff.reset();
                    let mut h = self.health.write().await;
                    h.last_sync_at = Some(Instant::now());
                    h.sync_rounds += 1;
                    h.consecutive_failures = 0;
                    h.last_error = None;
                    drop(h);
                    tokio::select! {
                        () = tokio::time::sleep(self.sync_interval) => {}
                        () = self.sync_now.notified() => {}
                        () = cancel.cancelled() => {}
                    }
                }
                Err(e) => {
                    let wait = backoff.next_delay();
                    {
                        let mut h = self.health.write().await;
                        h.consecutive_failures += 1;
                        h.last_error = Some(format!("{e:#}"));
                    }
                    tracing::warn!(
                        delay_ms = wait.as_millis(),
                        "sync round failed: {e:#}; backing off"
                    );
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = cancel.cancelled() => {}
                    }
                }
            }
        }
    }

    /// Snapshot of the current session handle.
    pub async fn session(&self) -> Arc<WalletSession> {
        self.session.read().await.clone()
    }

    /// One delta sync: resume from the live facade, fold new ticks,
    /// publish, checkpoint. Holds `submit_lock` so a concurrent
    /// transfer can't interleave between the state read and the
    /// publish.
    async fn sync_round(&self) -> Result<()> {
        let _guard = self.submit_lock.lock().await;
        let session = self.session().await;
        let current = self.runtime.current().await;
        let next = match sync_wallet_resumable(&session, Some(current)).await {
            Ok(s) => s,
            Err(e) if is_stale_snapshot_error(&e) => {
                tracing::warn!("stale state detected mid-run ({e}); replaying from genesis");
                self.refresh_chain_identity().await;
                let session = self.session().await;
                sync_wallet_resumable(&session, None).await?
            }
            Err(e) => return Err(e),
        };
        self.runtime.set(next.clone()).await;
        self.persist(&next).await;
        Ok(())
    }

    /// After a chain reset the old node WebSocket and the recorded
    /// genesis hash both describe a chain that no longer exists.
    /// Reconnect and re-stamp; failures are logged and retried on
    /// the next stale detection.
    async fn refresh_chain_identity(&self) {
        let current = self.session().await;
        match moonproof_wallet::session::connect_node(&current.network).await {
            Ok(node) => {
                let fresh = Arc::new(WalletSession {
                    network: current.network.clone(),
                    wallet: current.wallet.clone(),
                    node,
                });
                let new_id = moonproof_wallet::session::chain_instance_id(&fresh).await;
                *self.session.write().await = fresh;
                *self.chain_id.write().await = new_id;
            }
            Err(e) => tracing::warn!("node reconnect after chain reset failed: {e}"),
        }
    }

    /// Ask the sync loop to run a round immediately.
    pub fn sync_soon(&self) {
        self.sync_now.notify_one();
    }

    /// Best-effort checkpoint, chain-identity stamped.
    async fn persist(&self, facade: &FacadeState) {
        let Some(store) = &self.store else { return };
        let chain_id = self.chain_id.read().await.clone();
        match WalletSnapshot::capture_for_chain(facade, chain_id) {
            Ok(snap) => {
                if let Err(e) = store.save(&snap).await {
                    tracing::warn!("snapshot save failed: {e}");
                }
            }
            Err(e) => tracing::warn!("snapshot capture failed: {e}"),
        }
    }

    pub async fn health(&self) -> HostHealth {
        let h = self.health.read().await;
        HostHealth {
            synced: h.consecutive_failures == 0 && h.sync_rounds > 0,
            last_sync_age_ms: h
                .last_sync_at
                .map(|t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)),
            sync_rounds: h.sync_rounds,
            consecutive_failures: h.consecutive_failures,
            last_error: h.last_error.clone(),
            chain_id: self.chain_id.read().await.clone(),
        }
    }

    /// Build, prove, sign, and submit a transfer. Serialized against
    /// other spends and against sync rounds; publishes the post-spend
    /// facade (pending markers) before releasing the lock, unless the
    /// node refused the transaction so that no block can hold it.
    pub async fn transfer(
        self: &Arc<Self>,
        recipient: &str,
        amount: u128,
        token: &str,
        stage: SubmissionStage,
    ) -> Result<SubmissionEvent> {
        let _guard = self.submit_lock.lock().await;
        let session = self.session().await;
        let facade = self.runtime.current().await;

        let outputs = build_combined_outputs(recipient, amount, token)
            .map_err(|e| anyhow!("invalid transfer request: {e}"))?;
        let zswap_keys = session.wallet.zswap_secret_keys();
        let dust_sk = session.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap_keys,
            dust_secret_key: &dust_sk,
            night_signing_key: &session.wallet.signing_key,
            night_verifying_key: &session.wallet.verifying_key,
            sender_owner: session.wallet.owner_bytes(),
        };
        let block_ts = facade.chain_tip_ts();
        let options = TransferOptions {
            ttl: ttl_from(block_ts),
            current_time: block_ts,
            pay_fees: true,
        };
        let mut rng = rand::rngs::OsRng;
        let (recipe, post_spend) =
            build_facade_transfer_recipe(&mut rng, facade, &outputs, &keys, &options)
                .map_err(|e| anyhow!("build transfer: {e}"))?;

        Box::pin(self.submit_built(&session, recipe, post_spend, stage)).await
    }

    /// Register every unregistered NIGHT UTXO for dust generation.
    pub async fn register_dust(
        self: &Arc<Self>,
        stage: SubmissionStage,
    ) -> Result<SubmissionEvent> {
        let _guard = self.submit_lock.lock().await;
        let session = self.session().await;
        let facade = self.runtime.current().await;

        let candidates: Vec<_> = facade
            .unshielded
            .available()
            .filter(|u| !u.meta.registered_for_dust_generation)
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Err(anyhow!("no unregistered NIGHT UTXOs to register"));
        }
        let dust_secret = session.wallet.dust_secret_key();
        let dust_pk = moonproof_ledger::ledger::dust::DustPublicKey::from(dust_secret);
        let block_ts = facade.chain_tip_ts();
        let params = RegistrationParams {
            night_signing_key: &session.wallet.signing_key,
            night_verifying_key: &session.wallet.verifying_key,
            dust_secret_key: None,
            ttl: ttl_from(block_ts),
            current_time: block_ts,
        };
        let mut rng = rand::rngs::OsRng;
        let (signed, post) =
            build_registration_recipe(&mut rng, facade, &candidates, dust_pk, &params)
                .map_err(|e| anyhow!("build dust registration: {e}"))?;

        Box::pin(self.submit_built(&session, signed.recipe, post, stage)).await
    }

    /// Prove and submit a recipe built from the live facade under
    /// `submit_lock`, publish `post_spend` unless no block can hold the
    /// transaction, and follow it until what it booked is settled.
    async fn submit_built(
        self: &Arc<Self>,
        session: &WalletSession,
        recipe: UnprovenTransactionRecipe,
        post_spend: FacadeState,
        stage: SubmissionStage,
    ) -> Result<SubmissionEvent> {
        let finalized = prove_signed_recipe(session, recipe, &ProvingBackend::InProcess).await?;
        let bytes =
            serialize_finalized(&finalized).map_err(|e| anyhow!("serialize_finalized: {e}"))?;
        let mut watch = SubmissionWatch::submit(session.node.as_ref(), bytes).await;
        let reached = tokio::time::timeout(
            Duration::from_secs(TRANSACTION_TTL_SECS),
            watch.wait_for(stage),
        )
        .await;
        if watch.settled() == Some(SubmissionEnd::Excluded) {
            return Err(match reached {
                Ok(Err(e)) => translate_submission_error(&e, &session.network.name),
                _ => anyhow!("the node refused the transaction"),
            });
        }

        self.runtime.set(post_spend.clone()).await;
        self.persist(&post_spend).await;
        self.follow(finalized.transaction, watch);
        self.sync_soon();
        match reached {
            Ok(Ok(event)) => Ok(event),
            Ok(Err(e)) => Err(translate_submission_error(&e, &session.network.name)),
            Err(_) => Err(anyhow!(
                "transaction did not reach the requested stage within {TRANSACTION_TTL_SECS}s; \
                 it may still land — check /v1/sync and retry only after it resolves"
            )),
        }
    }

    /// `balanceTx` — balance a proven, unbound transaction the caller
    /// built (a contract deploy/call from midnight-js-contracts or our
    /// own runtime) and return the sealed, submittable bytes.
    ///
    /// This is the wallet-host's implementation of the midnight-js
    /// `WalletProvider.balanceTx(UnboundTransaction, ttl)` interface:
    /// the contract layer builds + proves the tx, hands the proven
    /// bytes here, the host closes its shielded and unshielded
    /// imbalances, adds the dust fee and seals against its live,
    /// continuously-synced state, and returns finalized bytes the
    /// caller submits via [`Self::submit_finalized_tx`].
    ///
    /// Serialized on `submit_lock` against transfers and sync rounds,
    /// and publishes the post-spend facade (coins and dust pending)
    /// before releasing — so concurrent balanceTx calls never reserve
    /// the same coins or dust.
    pub async fn balance_tx(&self, proven_tx_bytes: &[u8], ttl_ms: Option<i64>) -> Result<Vec<u8>> {
        use moonproof_ledger::serialize::tagged_deserialize;

        let _guard = self.submit_lock.lock().await;
        let session = self.session().await;
        let state = self.runtime.current().await;

        let base: moonproof_wallet::ProvenTransaction = tagged_deserialize(proven_tx_bytes)
            .map_err(|e| anyhow!("deserialize proven tx for balanceTx: {e}"))?;
        let zswap = session.wallet.zswap_secret_keys();
        let dust_sk = session.wallet.dust_secret_key();
        let keys = moonproof_wallet::TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust_sk,
            night_signing_key: &session.wallet.signing_key,
            night_verifying_key: &session.wallet.verifying_key,
            sender_owner: session.wallet.owner_bytes(),
        };
        let block_ts = state.chain_tip_ts();
        let ttl = ttl_ms
            .and_then(|ms| u64::try_from(ms).ok())
            .filter(|&ms| ms > 0)
            .map_or_else(
                || ttl_from(block_ts),
                |ms| moonproof_ledger::base_crypto::time::Timestamp::from_secs(ms / 1000),
            );
        let options = moonproof_wallet::TransferOptions {
            ttl,
            current_time: block_ts,
            pay_fees: true,
        };

        let prover = moonproof_wallet::session::build_engine_provider()
            .map_err(|e| anyhow!("init prover for balanceTx: {e}"))?;
        let (post, finalized) =
            moonproof_wallet::balance_unbound_transaction(state, base, &keys, &options, prover)
                .await
                .map_err(|e| anyhow!("balanceTx: {e}"))?;

        let bytes =
            moonproof_wallet::serialize_finalized(&moonproof_wallet::FinalizedTransactionRecipe {
                transaction: finalized,
            })
            .map_err(|e| anyhow!("serialize balanced tx: {e}"))?;

        self.runtime.set(post.clone()).await;
        self.persist(&post).await;
        Ok(bytes)
    }

    /// `submitTx` — submit a finalized (balanced + sealed) transaction
    /// and wait for `stage`. Pairs with [`Self::balance_tx`]. Not
    /// serialized on `submit_lock`: the spend was already reserved at
    /// balance time, so submits pipeline.
    ///
    /// A transaction no block can hold releases what `balance_tx`
    /// reserved for it at once. Any other is followed until its end is
    /// known: a partial success then releases what its failed segments
    /// reserved, and a transaction past its TTL in no block releases
    /// everything.
    pub async fn submit_finalized_tx(
        self: &Arc<Self>,
        finalized_bytes: Vec<u8>,
        stage: SubmissionStage,
    ) -> Result<SubmissionEvent> {
        let tx: FinalizedTransaction =
            moonproof_ledger::serialize::tagged_deserialize(finalized_bytes.as_slice())
                .map_err(|e| anyhow!("submitTx: not a finalized transaction: {e}"))?;
        let session = self.session().await;
        let mut watch = SubmissionWatch::submit(session.node.as_ref(), finalized_bytes).await;
        let reached = tokio::time::timeout(
            Duration::from_secs(TRANSACTION_TTL_SECS),
            watch.wait_for(stage),
        )
        .await;
        if watch.settled() == Some(SubmissionEnd::Excluded) {
            self.release_ended(
                &tx,
                &moonproof_wallet::PendingTransactionResult {
                    status: PendingTransactionStatus::Failure,
                    segments: Vec::new(),
                },
            )
            .await;
        } else {
            self.follow(tx, watch);
        }
        self.sync_soon();
        match reached {
            Ok(Ok(event)) => Ok(event),
            Ok(Err(e)) => Err(anyhow!(
                "submitTx: {}",
                translate_submission_error(&e, &session.network.name)
            )),
            Err(_) => Err(anyhow!(
                "submitTx did not reach the requested stage in time"
            )),
        }
    }

    /// Follow a submitted transaction in the background until what it
    /// booked can be settled, then release what the chain did not
    /// spend. Stops with the sync loop.
    fn follow(self: &Arc<Self>, tx: FinalizedTransaction, watch: SubmissionWatch) {
        let host = Arc::clone(self);
        let cancel = self.runtime.cancel_token();
        tokio::spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => {}
                () = host.release_when_ended(tx, watch) => {}
            }
        });
    }

    async fn release_when_ended(&self, tx: FinalizedTransaction, watch: SubmissionWatch) {
        let end = watch.end().await;
        let indexer_http = self.session().await.network.indexer_http.clone();
        let indexer = match moonproof_indexer_client::HttpIndexerClient::new(&indexer_http) {
            Ok(indexer) => indexer,
            Err(e) => {
                tracing::warn!(error = %e, "indexer unreachable; the transaction's TTL frees its bookings");
                return;
            }
        };
        if let Some(result) = ended_transaction_result(&indexer, &tx, end, FOLLOW_LIMIT).await {
            self.release_ended(&tx, &result).await;
        } else {
            tracing::warn!("no result for a submitted transaction; leaving its bookings");
        }
    }

    /// Release what `tx` booked and the chain did not spend.
    async fn release_ended(
        &self,
        tx: &FinalizedTransaction,
        result: &moonproof_wallet::PendingTransactionResult,
    ) {
        if result.status == PendingTransactionStatus::Success {
            return;
        }
        let _guard = self.submit_lock.lock().await;
        let released = self.runtime.current().await.release_ended(tx, result);
        self.runtime.set(released.clone()).await;
        self.persist(&released).await;
    }

    /// Graceful shutdown: stop the sync loop and checkpoint the final
    /// state.
    pub async fn shutdown(&self) {
        self.runtime.shutdown();
        let state = self.runtime.current().await;
        self.persist(&state).await;
    }
}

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
