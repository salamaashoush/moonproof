//! Wallet session surface of the Moonproof Flutter SDK.
//!
//! Wraps `moonproof_wallet::session` — open a wallet from an unlocked
//! keystore, sync the facade state against the indexer, query
//! addresses / balances, send a native NIGHT transfer.
//!
//! The session is an opaque handle on the Dart side. Internally it
//! holds the derived [`Wallet`], the open node WebSocket,
//! the address bundle (computed once during open from the seed), and
//! the most recently synced [`FacadeState`] behind a `RwLock`.

use std::path::PathBuf;
use std::sync::Arc;

use flutter_rust_bridge::frb;
use moonproof_contracts::providers::wallet_disk;
use moonproof_contracts::providers::{
    DiskPendingTransactionsConfig, DiskPendingTransactionsStorage, DiskTransactionHistoryConfig,
    DiskTransactionHistoryStorage, PrivateStoragePassword, WalletStore, WalletStoreConfig,
};
use moonproof_indexer_client::HttpIndexerClient;
use moonproof_keystore::format as ks_format;
use moonproof_keystore::format::KeystoreAddresses;
use moonproof_node_client::PolkadotNodeClient;
use moonproof_node_client::SubmissionStage;
use moonproof_wallet::abstractions::{NetworkId, ProtocolVersion};
use moonproof_wallet::address::UnshieldedAddress;
use moonproof_wallet::connector;
use moonproof_wallet::facade::transfer::{
    CombinedTokenTransfer, TransferOptions, TransferSigningKeys, UnshieldedTokenTransfer,
};
use moonproof_wallet::pending_tx::{
    PendingTransactionEntry, PendingTransactionResult, PendingTransactionStatus,
    PendingTransactionsStorage,
};
use moonproof_wallet::session::{
    self, connect_node, derive_wallet, drain_wallet_sync, prove_signed_recipe, sync_wallet_fresh,
    translate_submission_error, ttl_from, NetworkConfig, ProvingBackend as SessionProvingBackend,
    WalletSession, TRANSACTION_TTL_SECS,
};
use moonproof_wallet::testing::Wallet;
use moonproof_wallet::tx_history::{
    TransactionHistoryEntry, TransactionHistoryStatus, TransactionHistoryStorage,
};
use moonproof_wallet::{
    build_deregistration_recipe, build_facade_transfer_recipe, build_registration_recipe,
    dust_wallet_balance, ended_transaction_result, serialize_finalized, FacadeState,
    FinalizedTransaction, RegistrationParams, SubmissionEnd, SubmissionWatch, TokenType,
    UnprovenTransactionRecipe, WalletSnapshot,
};
use std::sync::Arc as StdArc;
use tokio::sync::RwLock;

// ---------------------------------------------------------------------------
// host-friendly DTOs
// ---------------------------------------------------------------------------

/// Caller-supplied network description. `network_id` follows the
/// Midnight string form (`"mainnet"`, `"testnet"`, `"undeployed"`,
/// …); pass any other value to open a custom network.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NetworkInfo {
    pub name: String,
    pub indexer_http: String,
    pub node_ws: String,
    pub network_id: String,
    pub chain_kind: Option<String>,
    /// Default LOCAL proof-server URL — typically
    /// `http://127.0.0.1:6300` (the dev-loop harness server). Used
    /// when the user picks `LocalProofServer` in Settings.
    pub proof_server_url: Option<String>,
    /// Official REMOTE proof-server URL hosted by the network
    /// operator. `None` for `localdev`. Used when the user picks
    /// `RemoteOfficial` in Settings.
    pub proof_server_remote_url: Option<String>,
}

impl NetworkInfo {
    fn from_preset(p: NetworkConfig) -> Self {
        Self {
            name: p.name,
            indexer_http: p.indexer_http,
            node_ws: p.node_ws,
            network_id: p.network_id.to_string(),
            chain_kind: Some(p.chain_kind),
            proof_server_url: p.proof_server_url,
            proof_server_remote_url: p.proof_server_remote_url,
        }
    }
}

// ---------------------------------------------------------------------------
// network presets — single source of truth in moonproof_wallet::session
// ---------------------------------------------------------------------------

/// Every built-in Midnight network preset, in the order surfaced to
/// the UI (least → most production: localdev, devnet, qanet, preview,
/// testnet, preprod, mainnet). URLs come from
/// `moonproof_wallet::session::presets` — touching a network endpoint
/// requires editing exactly one file.
#[frb(sync)]
#[must_use]
pub fn list_network_presets() -> Vec<NetworkInfo> {
    session::all_presets()
        .into_iter()
        .map(NetworkInfo::from_preset)
        .collect()
}

/// Look up a single preset by name. Accepts the canonical NetworkId
/// strings (`"mainnet"`, `"testnet"`, …) plus the alias `"localdev"`
/// for `"undeployed"`. Returns `None` for unknown names — caller
/// should fall back to a custom NetworkInfo.
#[frb(sync)]
#[must_use]
pub fn network_preset(name: String) -> Option<NetworkInfo> {
    session::preset_by_name(&name).map(NetworkInfo::from_preset)
}

/// Faucet URL for `network_name`, when one is published. Mainnet +
/// preprod + localdev have none; everything else does.
#[frb(sync)]
#[must_use]
pub fn network_faucet_url(network_name: String) -> Option<String> {
    session::faucet_url(&network_name)
}

// ---------------------------------------------------------------------------
// custom networks — user-saved entries persisted alongside keystores
// ---------------------------------------------------------------------------

const CUSTOM_NETWORKS_FILENAME: &str = "custom-networks.json";

/// Read every user-saved custom network from
/// `<data_dir>/custom-networks.json`. Returns an empty list when the
/// file is missing — fresh installs don't have any custom entries
/// until the user adds one.
///
/// `data_dir` defaults to the platform-default keystore dir
/// (matching [`default_keystore_dir`]) so custom networks live next
/// to the keystores they unlock.
#[frb]
pub fn list_custom_networks(data_dir: Option<String>) -> anyhow::Result<Vec<NetworkInfo>> {
    let path = custom_networks_path(data_dir)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes =
        std::fs::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let entries: Vec<NetworkInfo> = serde_json::from_slice(&bytes)
        .map_err(|e| anyhow::anyhow!("parsing custom networks: {e}"))?;
    Ok(entries)
}

/// Add or replace a custom network entry, keyed by `entry.name`.
/// Built-in preset names (`localdev`, `testnet`, …) are rejected to
/// avoid shadowing the canonical URL table — pick a different name
/// for forks.
#[frb]
pub fn save_custom_network(entry: NetworkInfo, data_dir: Option<String>) -> anyhow::Result<()> {
    if session::preset_by_name(&entry.name).is_some() {
        anyhow::bail!(
            "`{}` is a built-in preset; pick a different name for the custom entry",
            entry.name
        );
    }
    let mut all = list_custom_networks(data_dir.clone()).unwrap_or_default();
    all.retain(|n| n.name != entry.name);
    all.push(entry);
    write_custom_networks(&all, data_dir)
}

/// Delete a custom network entry. Built-in presets cannot be
/// deleted (they're compiled into the binary).
#[frb]
pub fn delete_custom_network(name: String, data_dir: Option<String>) -> anyhow::Result<()> {
    let mut all = list_custom_networks(data_dir.clone()).unwrap_or_default();
    let before = all.len();
    all.retain(|n| n.name != name);
    if all.len() == before {
        // Not a hard error — caller may not have known the name was
        // missing. Fall through.
        return Ok(());
    }
    write_custom_networks(&all, data_dir)
}

fn custom_networks_path(data_dir: Option<String>) -> anyhow::Result<std::path::PathBuf> {
    // Metadata lives in the data ROOT, not the keystores subdir.
    let dir = crate::api::data_dir::resolve(data_dir)
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default data dir"))?;
    Ok(dir.join(CUSTOM_NETWORKS_FILENAME))
}

fn write_custom_networks(entries: &[NetworkInfo], data_dir: Option<String>) -> anyhow::Result<()> {
    let path = custom_networks_path(data_dir)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("create_dir_all {}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(entries)
        .map_err(|e| anyhow::anyhow!("serializing custom networks: {e}"))?;
    std::fs::write(&path, &bytes)
        .map_err(|e| anyhow::anyhow!("writing {}: {e}", path.display()))?;
    Ok(())
}

/// All bech32m-encoded addresses derived for this wallet, plus the
/// raw 32-byte hex public keys that targeting requires.
#[derive(Debug, Clone)]
pub struct WalletAddresses {
    pub night_bech32: String,
    pub shielded_bech32: Option<String>,
    pub dust_bech32: Option<String>,
    pub coin_pk_hex: String,
    pub enc_pk_hex: String,
}

/// Snapshot of every balance the wallet tracks. Atomic-unit values
/// are passed as decimal strings because frb doesn't carry `u128`
/// natively.
#[derive(Debug, Clone)]
pub struct WalletBalances {
    pub night_available_atomic: String,
    pub dust_available_atomic: String,
    /// True when some available NIGHT is registered for dust generation
    /// (the wallet's dust-designation status) — accurate even before any
    /// dust has accrued.
    pub night_registered: bool,
}

/// Result of submitting a transaction. `block_hash` / `block_height`
/// are populated only when the requested wait stage was `in-block`
/// or `finalized`.
#[derive(Debug, Clone)]
pub struct TransferOutcome {
    pub tx_hash: String,
    pub stage: String,
    pub block_hash: Option<String>,
    pub block_height: Option<i64>,
}

/// Opaque handle to an opened wallet session. Constructed via
/// [`open_session_with_keystore`]; closed via [`session_close`].
#[frb(opaque)]
pub struct Session {
    pub(crate) inner: Arc<RwLock<SessionState>>,
    /// Serializes build→submit→post-state-update of outgoing
    /// transactions against the background sync loop's facade writes
    /// ([`Session::fold_last_sync`] takes the same lock). Without it
    /// a facade snapshot taken for UTXO selection can go stale between
    /// build and submission — the sync loop folds new ticks
    /// concurrently and a second submit could select already-spent
    /// inputs.
    pub(crate) submit_lock: Arc<tokio::sync::Mutex<()>>,
}

pub(crate) struct SessionState {
    /// Network identity + endpoints. Always set; consumed lazily.
    pub(crate) network: NetworkConfig,
    // Note: more fields below remain private to this file by default;
    // crate-internal accessors below expose what the dapp adapter
    // needs without leaking the whole struct.
    /// Derived wallet — available immediately after unlock. Re-derived
    /// in-place when the network switches (Lace pattern: keys are
    /// network-independent, only the bech32 encoding rotates).
    pub(crate) wallet: Wallet,
    /// 64-byte BIP39 seed retained behind the unlocked session so
    /// network switches can re-derive `wallet` + `addresses` under
    /// the new `NetworkId`. Zeroized on session drop.
    seed: zeroize::Zeroizing<Vec<u8>>,
    /// Open node WebSocket. `None` until [`session_connect`] runs;
    /// re-set to `None` when [`session_disconnect`] runs. Sync /
    /// transfer fail with a clear error when this is `None`.
    node: Option<StdArc<PolkadotNodeClient>>,
    addresses: KeystoreAddresses,
    /// Last `(facade, block_ts_secs)` pair from the most recent
    /// successful sync. `None` until [`session_sync_now`] runs and
    /// cleared on every network switch — sync state belongs to one
    /// network, never spans them.
    last_sync: Option<(FacadeState, u64)>,
    /// Caller-supplied keystore directory (the same `data_dir`
    /// argument the session was opened with). Retained so network
    /// switches reopen the activity stores under the same root —
    /// the platform default would diverge from a custom dir set on
    /// `open_session_with_keystore`.
    data_dir: Option<String>,
    /// Per-account redb stores for tx history + pending transactions.
    /// `None` when disk persistence has been disabled (in-memory only)
    /// or when opening the on-disk store failed; in that case every
    /// activity-side operation is a best-effort no-op so the wallet
    /// stays usable. Both stores are scoped under the same
    /// `<owner>:<network_id>` account id and reopened on network
    /// switch — per-network isolation, no cross-network bleed.
    activity: Option<ActivityStores>,
    /// Path the corrupt `wallet.redb` was quarantined to (renamed,
    /// never deleted) during the last store open, if that happened.
    /// Consumed once by the sync loop via
    /// [`Session::take_corruption_notice`] so the UI can show a
    /// one-time "history was reset" notice.
    activity_quarantined: Option<String>,
    /// Per-account redb store holding the serialized [`FacadeState`]
    /// snapshot. Lets the wallet resume sync from the saved cursor on
    /// next launch instead of replaying from genesis. Shares the same
    /// `wallet.redb` file as `activity` (a distinct table, single
    /// shared `redb::Database` handle). `None` when persistence is
    /// disabled / open failed — the wallet still works, just without
    /// cross-launch resume.
    snapshot_store: Option<Arc<WalletStore>>,
    /// Last instant the snapshot was persisted, for write throttling.
    last_snapshot_save: Option<std::time::Instant>,
}

/// Disk-backed activity stores for a single (owner, network_id) pair.
/// Both stores are wrapped in moonproof_wallet's `Watched*Storage`
/// adapters — UIs subscribe via the wrapper's `subscribe()` to
/// react to mutations without polling. Cheap to clone (Arc-shared
/// inner state + Arc-shared broadcast sender).
#[derive(Clone)]
pub(crate) struct ActivityStores {
    pub(crate) pending: Arc<
        moonproof_wallet::pending_tx::WatchedPendingTransactionsStorage<
            DiskPendingTransactionsStorage,
        >,
    >,
    pub(crate) history: Arc<
        moonproof_wallet::tx_history::WatchedTransactionHistoryStorage<
            DiskTransactionHistoryStorage,
        >,
    >,
}

/// Minimum interval between snapshot persistence writes. Mirrors
/// Lace's `STATE_SERIALISATION_THROTTLE_TIME` (5s) so a busy sync
/// loop doesn't hammer redb on every tick — the resume cursor only
/// needs to be roughly current.
const SNAPSHOT_SAVE_THROTTLE: std::time::Duration = std::time::Duration::from_secs(5);

impl Session {
    /// Borrow the active activity stores, if any. Returns `None`
    /// when disk persistence was disabled (no keystore dir, redb
    /// open failure, etc.). Used by [`crate::api::activity`] to
    /// implement subscription streams without exposing internal
    /// session state.
    pub(crate) async fn activity_stores(&self) -> Option<ActivityStores> {
        self.inner.read().await.activity.clone()
    }

    /// Snapshot of `(WalletSession, prior_facade)` used by the
    /// reactive sync loop. Returns `None` when the session is
    /// offline (no node WS) so the caller can wait for a connect
    /// before driving any sync work.
    pub(crate) async fn sync_inputs(&self) -> Option<(WalletSession, Option<FacadeState>)> {
        let s = self.inner.read().await;
        let session_view = s.require_session().ok()?;
        let prior = s.last_sync.as_ref().map(|(f, _)| f.clone());
        Some((session_view, prior))
    }

    /// Fold a sync tick into the facade the session holds now rather
    /// than the one the sync loop last stored: a booking or a release
    /// written between two ticks must survive the second. The loop's
    /// own `started_from` stands in until the session holds a facade.
    /// A fold for a network the session has since left is refused, so
    /// the old network's state is never stored over the new one.
    pub(crate) async fn fold_last_sync<F>(
        &self,
        network: &NetworkConfig,
        started_from: FacadeState,
        block_ts_secs: u64,
        fold: F,
    ) -> anyhow::Result<FacadeState>
    where
        F: FnOnce(FacadeState) -> anyhow::Result<FacadeState>,
    {
        let _submit_guard = self.submit_lock.lock().await;
        if !same_network(&self.inner.read().await.network, network) {
            anyhow::bail!(
                "the session moved off `{}` while syncing it; the sync is dropped",
                network.name
            );
        }
        let current = self
            .last_sync_clone()
            .await
            .map_or(started_from, |(facade, _)| facade);
        let folded = fold(current)?;
        self.store_last_sync_locked(folded.clone(), block_ts_secs)
            .await;
        Ok(folded)
    }

    /// Store the synced facade so UI reads and further syncs resume
    /// from it, and write a snapshot to the on-disk store (throttled to
    /// [`SNAPSHOT_SAVE_THROTTLE`]) so the next launch resumes from the
    /// saved cursor instead of genesis. Call with `submit_lock` held.
    async fn store_last_sync_locked(&self, facade: FacadeState, block_ts_secs: u64) {
        // Decide (under a brief write lock) whether this tick is due to
        // persist, and grab the store handle. The actual save runs
        // without the lock held since it awaits redb I/O.
        let store_to_save = {
            let mut s = self.inner.write().await;
            let now = std::time::Instant::now();
            let due = s
                .last_snapshot_save
                .is_none_or(|t| now.duration_since(t) >= SNAPSHOT_SAVE_THROTTLE);
            if due {
                s.last_snapshot_save = Some(now);
                s.snapshot_store.clone()
            } else {
                None
            }
        };
        if let Some(store) = store_to_save {
            match WalletSnapshot::capture(&facade) {
                Ok(snap) => {
                    if let Err(e) = store.save(&snap).await {
                        tracing::warn!(error = %e, "wallet snapshot save failed (non-fatal)");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "wallet snapshot capture failed (non-fatal)"),
            }
        }

        let mut s = self.inner.write().await;
        s.last_sync = Some((facade, block_ts_secs));
    }

    /// Restore the persisted [`FacadeState`] snapshot, if any. Called
    /// by the sync loop when there's no in-memory prior — restore needs
    /// the wallet's keys plus the chain's dust parameters, which are
    /// only available once a sync attempt has fetched chain params.
    /// A stale / unreadable snapshot demotes to `None` (re-sync from
    /// genesis), never an error.
    pub(crate) async fn restore_persisted_facade(
        &self,
        zswap_keys: &moonproof_ledger::zswap::keys::SecretKeys,
        dust_sk: &moonproof_ledger::ledger::dust::DustSecretKey,
        dust_params: moonproof_ledger::ledger::dust::DustParameters,
    ) -> Option<FacadeState> {
        let store = self.inner.read().await.snapshot_store.clone()?;
        let snap = match store.load().await {
            Ok(Some(s)) => s,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(error = %e, "loading wallet snapshot failed; re-syncing from genesis");
                return None;
            }
        };
        match snap.restore(zswap_keys, dust_sk, dust_params) {
            Ok(facade) => Some(facade),
            Err(e) => {
                tracing::warn!(error = %e, "restoring wallet snapshot failed (stale?); re-syncing from genesis");
                None
            }
        }
    }

    /// Take (and clear) the pending corrupt-store notice, if any —
    /// the quarantine path the unreadable `wallet.redb` was renamed
    /// to. One-shot so the UI shows the notice exactly once.
    pub(crate) async fn take_corruption_notice(&self) -> Option<String> {
        self.inner.write().await.activity_quarantined.take()
    }

    /// Whether the node WebSocket is open.
    pub(crate) async fn is_online(&self) -> bool {
        self.inner.read().await.node.is_some()
    }

    /// Snapshot of the unshielded signing key. Exposed crate-internally
    /// so [`crate::api::dapp`] can honor `signData` requests against
    /// the live session without copying the wallet primitive into the
    /// dApp adapter.
    pub(crate) async fn signing_key(&self) -> moonproof_ledger::signatures::SigningKey {
        self.inner.read().await.wallet.signing_key.clone()
    }

    /// Snapshot of the shielded zswap secret keys. Used by the dApp
    /// adapter to compute shielded balances per token.
    pub(crate) async fn zswap_keys(&self) -> moonproof_ledger::zswap::keys::SecretKeys {
        self.inner.read().await.wallet.zswap_secret_keys()
    }

    /// Snapshot of the active node-client pointer (if connected).
    /// Used by the dApp adapter's `submitTransaction` path.
    pub(crate) async fn node_client(
        &self,
    ) -> Option<std::sync::Arc<moonproof_node_client::PolkadotNodeClient>> {
        self.inner.read().await.node.clone()
    }

    /// Snapshot of the activity stores (tx history + pending tx),
    /// or `None` if disk persistence is disabled.
    pub(crate) async fn activity_stores_clone(&self) -> Option<ActivityStores> {
        self.inner.read().await.activity.clone()
    }

    /// Snapshot of the cached `(facade, block_ts_secs)` last-sync
    /// pair. `None` until first successful sync.
    pub(crate) async fn last_sync_clone(&self) -> Option<(moonproof_wallet::FacadeState, u64)> {
        self.inner.read().await.last_sync.clone()
    }

    /// The synced facade to build an outgoing transaction from, with
    /// `submit_lock` held: whatever the build reserves must be booked
    /// with [`Self::book`] before another build or a sync tick reads it.
    pub(crate) async fn begin_spend(
        &self,
    ) -> anyhow::Result<(tokio::sync::OwnedMutexGuard<()>, FacadeState)> {
        let guard = Arc::clone(&self.submit_lock).lock_owned().await;
        let (facade, _) = self
            .last_sync_clone()
            .await
            .ok_or_else(|| anyhow::anyhow!("session not yet synced; retry after sync"))?;
        Ok((guard, facade))
    }

    /// Replace the cached facade with one that books a just-built
    /// transaction's spends. Call with the guard from
    /// [`Self::begin_spend`] still held.
    pub(crate) async fn book(&self, facade: FacadeState) {
        let mut s = self.inner.write().await;
        if let Some((_, block_ts)) = s.last_sync.take() {
            s.last_sync = Some((facade, block_ts));
        }
    }

    /// Follow a submitted transaction in the background until what it
    /// booked can be settled, then release what the chain did not
    /// spend: everything when no block can hold it, its failed
    /// segments' bookings when it lands as a partial success. A
    /// submission recorded in the activity stores gets the same
    /// outcome. Holds the session only weakly, so a closed session is
    /// not kept alive.
    pub(crate) async fn follow(
        &self,
        tx: FinalizedTransaction,
        watch: SubmissionWatch,
        recorded: Option<RecordedSubmission>,
    ) {
        let network = self.inner.read().await.network.clone();
        let inner = Arc::downgrade(&self.inner);
        let submit_lock = Arc::downgrade(&self.submit_lock);
        tokio::spawn(async move {
            let end = watch.end().await;
            settle(inner, submit_lock, network, tx, end, recorded).await;
        });
    }

    /// Follow again every submission the activity stores still hold as
    /// in flight, as [`Self::follow`] would have had the app stayed
    /// open: a transaction whose outcome arrived while the app was
    /// closed gets its history row, and what it booked is released.
    /// Run on session open and whenever the stores are reopened for
    /// another network.
    pub(crate) async fn refollow_pending(&self) {
        let (stores, network, own) = {
            let s = self.inner.read().await;
            (
                s.activity.clone(),
                s.network.clone(),
                s.wallet.owner_bytes(),
            )
        };
        let Some(stores) = stores else {
            return;
        };
        let in_flight = match stores.pending.get_pending().await {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(error = %e, "reading in-flight submissions failed; none re-followed");
                return;
            }
        };
        for entry in in_flight {
            let Some(raw) = entry.raw_tx_hex.as_deref() else {
                continue;
            };
            let tx = match hex::decode(raw)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    moonproof_ledger::serialize::tagged_deserialize::<FinalizedTransaction>(
                        bytes.as_slice(),
                    )
                    .map_err(|e| e.to_string())
                }) {
                Ok(tx) => tx,
                Err(e) => {
                    tracing::warn!(tx_hash = %entry.hash, error = %e, "an in-flight submission does not decode; not re-followed");
                    continue;
                }
            };
            let recorded = RecordedSubmission::resumed(stores.clone(), &entry, &tx, own, &network);
            tokio::spawn(settle(
                Arc::downgrade(&self.inner),
                Arc::downgrade(&self.submit_lock),
                network.clone(),
                tx,
                SubmissionEnd::Undetermined,
                Some(recorded),
            ));
        }
    }

    /// The proving backend the user selected for the session's network,
    /// in-process when none was saved.
    pub(crate) async fn proving_backend(&self) -> SessionProvingBackend {
        let state = self.inner.read().await;
        let net_id = state.network.network_id.to_string();
        let data_dir = state.data_dir.clone();
        match crate::api::prover::read_proving_backend(net_id, data_dir) {
            Ok(b) => b.to_session(),
            Err(e) => {
                tracing::warn!(error = %e, "could not read proving backend; falling back to in-process");
                SessionProvingBackend::InProcess
            }
        }
    }

    /// Release what a transaction the chain rejected had booked.
    pub(crate) async fn release(&self, transaction_bytes: &[u8]) {
        let _guard = self.submit_lock.lock().await;
        let mut s = self.inner.write().await;
        if let Some((facade, block_ts)) = s.last_sync.take() {
            let released = match facade
                .clone()
                .revert_serialized_transaction(transaction_bytes)
            {
                Ok(released) => released,
                Err(e) => {
                    tracing::warn!(error = %e, "rejected transaction does not decode; nothing to release");
                    facade
                }
            };
            s.last_sync = Some((released, block_ts));
        }
    }
}

/// Learn what became of `tx` from the indexer, record it on `recorded`,
/// and release what the chain did not spend. A submission re-followed
/// after a restart can learn its outcome before the session has synced
/// a facade; its release then waits for the first one.
async fn settle(
    inner: std::sync::Weak<RwLock<SessionState>>,
    submit_lock: std::sync::Weak<tokio::sync::Mutex<()>>,
    network: NetworkConfig,
    tx: FinalizedTransaction,
    end: SubmissionEnd,
    recorded: Option<RecordedSubmission>,
) {
    let indexer = match HttpIndexerClient::new(&network.indexer_http) {
        Ok(indexer) => indexer,
        Err(e) => {
            tracing::warn!(error = %e, "indexer unreachable; the transaction's TTL frees its bookings");
            return;
        }
    };
    // Twice the TTL wallet-built transactions carry, so the TTL passes
    // first.
    let follow_limit = std::time::Duration::from_secs(2 * TRANSACTION_TTL_SECS);
    let Some(result) = ended_transaction_result(&indexer, &tx, end, follow_limit).await else {
        tracing::warn!("no result for a submitted transaction; leaving its bookings");
        return;
    };
    if let Some(recorded) = recorded {
        if let Err(e) = recorded.record_outcome(&result).await {
            tracing::warn!(error = %e, "recording a transaction's outcome failed");
        }
    }
    if result.status != PendingTransactionStatus::Success
        && holds_facade_within(&inner, follow_limit).await
    {
        release_ended(&inner, &submit_lock, &network, &tx, &result).await;
    }
}

/// Whether the session holds a synced facade, waiting up to `limit`
/// for its sync to store one. `false` once the session has closed.
async fn holds_facade_within(
    inner: &std::sync::Weak<RwLock<SessionState>>,
    limit: std::time::Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let Some(state) = inner.upgrade() else {
            return false;
        };
        if state.read().await.last_sync.is_some() {
            return true;
        }
        drop(state);
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// Whether two configurations name the same chain behind the same
/// endpoints.
fn same_network(a: &NetworkConfig, b: &NetworkConfig) -> bool {
    a.name == b.name
        && a.network_id == b.network_id
        && a.indexer_http == b.indexer_http
        && a.node_ws == b.node_ws
}

/// Release what `tx` booked and the chain did not spend, in the
/// session's current facade, unless the session has closed or moved to
/// another network since `tx` was submitted.
async fn release_ended(
    inner: &std::sync::Weak<RwLock<SessionState>>,
    submit_lock: &std::sync::Weak<tokio::sync::Mutex<()>>,
    network: &NetworkConfig,
    tx: &FinalizedTransaction,
    result: &PendingTransactionResult,
) {
    let (Some(inner), Some(submit_lock)) = (inner.upgrade(), submit_lock.upgrade()) else {
        return;
    };
    let _guard = submit_lock.lock().await;
    let mut s = inner.write().await;
    if !same_network(&s.network, network) {
        return;
    }
    if let Some((facade, block_ts)) = s.last_sync.take() {
        s.last_sync = Some((facade.release_ended(tx, result), block_ts));
    }
}

impl SessionState {
    pub(crate) fn require_session(&self) -> anyhow::Result<WalletSession> {
        let node = self.node.clone().ok_or_else(|| {
            anyhow::anyhow!("wallet is offline — call sessionConnect(network) before sync / send")
        })?;
        Ok(WalletSession {
            network: self.network.clone(),
            wallet: self.wallet.clone(),
            node,
        })
    }
}

// ---------------------------------------------------------------------------
// open / close
// ---------------------------------------------------------------------------

/// Open a wallet session from an existing keystore. Decrypts the
/// keystore at `<data_dir>/<keystore_name>.json`, derives the
/// in-memory wallet, returns an opaque [`Session`].
///
/// **Does not** open the node WebSocket. Call [`session_connect`]
/// after unlock to bring the session online for sync + send. The
/// split lets the UI land on Home immediately after unlock even when
/// the harness / RPC endpoint is unreachable.
#[frb]
pub async fn open_session_with_keystore(
    keystore_name: String,
    password: String,
    network: NetworkInfo,
    data_dir: Option<String>,
) -> anyhow::Result<Session> {
    // Take ownership of the FFI copy so it's wiped when this call
    // returns, success or error.
    let password = zeroize::Zeroizing::new(password);
    let dir = resolve_keystore_dir(data_dir.clone())?;
    let path =
        ks_format::keystore_path(&dir, &keystore_name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file =
        ks_format::read(&path).map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let seed = ks_format::unlock_encrypted_seed(&file, password.as_bytes())
        .map_err(|e| anyhow::anyhow!("unlocking keystore: {e}"))?;

    let net_cfg = network_info_to_config(&network);

    let wallet = seed.expose(|b| derive_wallet(&b.0, &net_cfg))?;
    let addresses =
        seed.expose(|b| moonproof_wallet::derive_addresses(&b.0, &net_cfg.network_id))?;
    let seed_bytes = zeroize::Zeroizing::new(seed.expose(|b| b.0.to_vec()));

    let (activity, activity_quarantined) =
        open_activity_stores(&wallet, &net_cfg, data_dir.as_deref());
    let snapshot_store = open_snapshot_store(&wallet, &net_cfg, data_dir.as_deref());

    let session = Session {
        inner: Arc::new(RwLock::new(SessionState {
            network: net_cfg,
            wallet,
            seed: seed_bytes,
            node: None,
            addresses,
            last_sync: None,
            data_dir,
            activity,
            activity_quarantined,
            snapshot_store,
            last_snapshot_save: None,
        })),
        submit_lock: Arc::new(tokio::sync::Mutex::new(())),
    };
    session.refollow_pending().await;
    Ok(session)
}

/// Best-effort opener for the activity stores. Opens run inside
/// `catch_unwind` ([`try_open_activity_stores`]) because redb v4
/// panics on consistency mismatches (truncated file, `raw_file_len()
/// >= header.layout().len()`, …) that a process killed mid-grow can
/// leave behind. When the open fails or panics, the unreadable file
/// is **quarantined** — renamed to `wallet.redb.corrupt-<unix-ts>`,
/// > never deleted, so the user's history is recoverable — and a fresh
/// > store is opened in its place. The quarantine path is returned so
/// > the session can surface a one-time notice to the UI.
///
/// Errors at any other step (missing dir, password derivation)
/// demote to `(None, None)` — the UI only loses the Activity tab in
/// that case, never the wallet itself.
fn open_activity_stores(
    wallet: &Wallet,
    network: &NetworkConfig,
    data_dir: Option<&str>,
) -> (Option<ActivityStores>, Option<String>) {
    let dir = match resolve_keystore_dir(data_dir.map(|s| s.to_owned())) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("activity stores disabled — keystore dir: {e}");
            return (None, None);
        }
    };
    let db_path = dir.join(wallet_disk::WALLET_DB_FILENAME);

    let password: Arc<dyn PrivateStoragePassword> = match wallet_disk::derive_password_for(wallet) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("activity stores disabled — derive password: {e}");
            return (None, None);
        }
    };
    let account_id = wallet_disk::default_account_id_for(wallet, network);

    if let Some(stores) =
        try_open_activity_stores(db_path.clone(), account_id.clone(), password.clone())
    {
        return (Some(stores), None);
    }
    let Some(quarantined) = quarantine_corrupt_db(&db_path) else {
        return (None, None);
    };
    tracing::warn!("unreadable wallet.redb quarantined to {quarantined} — reopening a fresh store");
    (
        try_open_activity_stores(db_path, account_id, password),
        Some(quarantined),
    )
}

/// Set an unreadable `wallet.redb` aside as
/// `wallet.redb.corrupt-<unix-ts>` so a fresh store can be created
/// without destroying the user's data. Returns the quarantine path,
/// or `None` when there was nothing to rename / the rename failed.
fn quarantine_corrupt_db(db_path: &std::path::Path) -> Option<String> {
    if !db_path.exists() {
        return None;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut renamed = db_path.as_os_str().to_owned();
    renamed.push(format!(".corrupt-{ts}"));
    let renamed = std::path::PathBuf::from(renamed);
    match std::fs::rename(db_path, &renamed) {
        Ok(()) => Some(renamed.display().to_string()),
        Err(e) => {
            tracing::warn!("could not quarantine corrupt {}: {e}", db_path.display());
            None
        }
    }
}

/// Best-effort opener for the per-account wallet snapshot store.
/// Shares the same `wallet.redb` file as the activity stores (a
/// distinct table; `open_or_share_database` returns the same
/// `redb::Database` handle for that path). Opened after the activity
/// stores, which already quarantine a corrupt file, so this rides
/// the now-valid shared handle; `catch_unwind` is defense in depth
/// against a redb panic. Any failure demotes to `None` — the
/// wallet still works, it just won't resume sync across launches.
fn open_snapshot_store(
    wallet: &Wallet,
    network: &NetworkConfig,
    data_dir: Option<&str>,
) -> Option<Arc<WalletStore>> {
    let dir = resolve_keystore_dir(data_dir.map(|s| s.to_owned()))
        .map_err(|e| tracing::warn!("snapshot store disabled — keystore dir: {e}"))
        .ok()?;
    let db_path = dir.join(wallet_disk::WALLET_DB_FILENAME);
    let password: Arc<dyn PrivateStoragePassword> = wallet_disk::derive_password_for(wallet)
        .map_err(|e| tracing::warn!("snapshot store disabled — derive password: {e}"))
        .ok()?;
    let account_id = wallet_disk::default_account_id_for(wallet, network);
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        WalletStore::open(WalletStoreConfig {
            db_path,
            account_id,
            password,
        })
    }));
    match opened {
        Ok(Ok(store)) => Some(Arc::new(store)),
        Ok(Err(e)) => {
            tracing::warn!("snapshot store open failed: {e}");
            None
        }
        Err(_) => {
            tracing::warn!("snapshot store open panicked (redb); disabled");
            None
        }
    }
}

/// Open both activity stores. Wraps each open in `catch_unwind` so
/// redb's internal assertion failures don't tear the isolate down
/// — they surface as `None` for the caller to retry with a fresh
/// file. Returns `Some(stores)` only when both opens succeed
/// without panic + without error.
fn try_open_activity_stores(
    db_path: std::path::PathBuf,
    account_id: String,
    password: Arc<dyn PrivateStoragePassword>,
) -> Option<ActivityStores> {
    let pending_cfg = DiskPendingTransactionsConfig {
        db_path: db_path.clone(),
        account_id: account_id.clone(),
        password: password.clone(),
    };
    let history_cfg = DiskTransactionHistoryConfig {
        db_path,
        account_id,
        password,
    };
    let pending = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        DiskPendingTransactionsStorage::open(pending_cfg)
    })) {
        Ok(Ok(s)) => {
            Arc::new(moonproof_wallet::pending_tx::WatchedPendingTransactionsStorage::new(s))
        }
        Ok(Err(e)) => {
            tracing::warn!("pending-tx store open failed: {e}");
            return None;
        }
        Err(_) => {
            tracing::warn!("pending-tx store open panicked — file likely truncated");
            return None;
        }
    };
    let history = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        DiskTransactionHistoryStorage::open(history_cfg)
    })) {
        Ok(Ok(s)) => {
            Arc::new(moonproof_wallet::tx_history::WatchedTransactionHistoryStorage::new(s))
        }
        Ok(Err(e)) => {
            tracing::warn!("tx-history store open failed: {e}");
            return None;
        }
        Err(_) => {
            tracing::warn!("tx-history store open panicked — file likely truncated");
            return None;
        }
    };
    Some(ActivityStores { pending, history })
}

/// Open the node WebSocket for `session`. Required before any sync
/// or transfer call.
///
/// Re-derives the wallet's bech32 addresses under the new
/// `NetworkId` (Lace pattern: keys are network-independent — same
/// seed yields the same `owner_bytes`, `signing_key`, and zswap /
/// dust secret keys on every network; only the bech32 encoding
/// rotates per network). Drops any cached sync state because each
/// chain has its own ledger.
#[frb]
pub async fn session_connect(
    session: &Session,
    network: Option<NetworkInfo>,
) -> anyhow::Result<()> {
    let (net_cfg, needs_rederive) = {
        let state = session.inner.read().await;
        match network {
            Some(info) => {
                let cfg = network_info_to_config(&info);
                let switching = cfg.network_id != state.network.network_id
                    || cfg.indexer_http != state.network.indexer_http
                    || cfg.node_ws != state.network.node_ws;
                (cfg, switching)
            }
            None => (state.network.clone(), false),
        }
    };
    tracing::info!(
        node_ws = %net_cfg.node_ws,
        network = %net_cfg.network_id,
        "session: connecting node WebSocket"
    );
    let node = connect_node(&net_cfg).await?;
    tracing::info!("session: node WebSocket connected");
    // Under the submit lock so no fold or build straddles the switch:
    // a fold that started on the old network then finds it changed.
    let submit_guard = session.submit_lock.lock().await;
    let mut state = session.inner.write().await;
    if needs_rederive {
        // Re-derive the wallet + addresses under the new
        // NetworkId. The seed is the only source of truth; every
        // other field rotates.
        let new_wallet = derive_wallet(&state.seed[..], &net_cfg)?;
        let new_addresses =
            moonproof_wallet::derive_addresses(&state.seed[..], &net_cfg.network_id)?;
        state.wallet = new_wallet;
        state.addresses = new_addresses;
        // Network changed — sync state from old network is invalid.
        state.last_sync = None;
    }
    if needs_rederive {
        // account_id rolls over with the network. Reopen all stores
        // so subsequent submits land in the right keyspace and the
        // Activity stream reflects the new chain's records.
        let (activity, quarantined) =
            open_activity_stores(&state.wallet, &net_cfg, state.data_dir.as_deref());
        state.activity = activity;
        if quarantined.is_some() {
            state.activity_quarantined = quarantined;
        }
        state.snapshot_store =
            open_snapshot_store(&state.wallet, &net_cfg, state.data_dir.as_deref());
        state.last_snapshot_save = None;
        // Watched* wrappers broadcast their own Cleared/Upserted
        // events on every mutation — no manual notify needed when
        // the new ActivityStores opens.
    }
    state.network = net_cfg;
    state.node = Some(node);
    drop(state);
    drop(submit_guard);
    if needs_rederive {
        session.refollow_pending().await;
    }
    Ok(())
}

/// Close the node WebSocket without dropping the session. Useful
/// when the user wants to switch network or simply go offline.
#[frb]
pub async fn session_disconnect(session: &Session) {
    let mut state = session.inner.write().await;
    state.node = None;
    state.last_sync = None;
}

/// Whether the session has an open node WebSocket. Cheap.
#[frb]
pub async fn session_is_online(session: &Session) -> bool {
    session.inner.read().await.node.is_some()
}

/// Securely tear down the session: zero the BIP39 seed, drop the
/// derived wallet (its `SecretKey` / `SigningKey` fields zeroize on
/// drop), close the node WebSocket, and clear the cached chain
/// snapshot. The opaque is borrowed (not consumed) so frb doesn't
/// panic when sibling Riverpod providers still hold references for
/// the trailing microtask — the secrets are wiped *now*, not when
/// the last reference happens to release.
///
/// After this call the session handle is a husk: every signing or
/// sync attempt will produce data derived from a publicly-known
/// throwaway seed (`Wallet::genesis`) under the same
/// network, never the original keystore. Re-deriving the real
/// wallet requires a fresh `open_session_with_keystore` call with
/// the keystore password.
#[frb]
pub async fn session_close(session: &Session) {
    use zeroize::Zeroize;

    let mut state = session.inner.write().await;
    state.node = None;
    state.last_sync = None;
    state.activity = None;
    // Wipe the seed bytes in place — the underlying `Vec<u8>` is
    // already wrapped in `Zeroizing`, so dropping it would zero
    // eventually; calling `zeroize` forces the wipe right now.
    state.seed.zeroize();
    // Replace the derived wallet with a throwaway. The old value's
    // `SecretKey` / `SigningKey` impls zeroize on drop — at the
    // moment the assignment lands, every byte of user signing key
    // material is overwritten. The placeholder uses the public
    // genesis seed; it cannot sign for the user's address.
    let net = state.network.network_id.clone();
    if let Ok(placeholder) = Wallet::genesis(net) {
        state.wallet = placeholder;
    }
}

// ---------------------------------------------------------------------------
// addresses + balances
// ---------------------------------------------------------------------------

/// Public addresses + keys for this session's wallet. Cheap — reads
/// from the snapshot computed once at `open_session_with_keystore`.
#[frb]
pub async fn session_addresses(session: &Session) -> WalletAddresses {
    let state = session.inner.read().await;
    let addr = &state.addresses;
    WalletAddresses {
        night_bech32: addr
            .night_bech32
            .clone()
            .unwrap_or_else(|| state.wallet.bech32_address.clone()),
        shielded_bech32: addr.shielded_bech32.clone(),
        dust_bech32: addr.dust_bech32.clone(),
        coin_pk_hex: addr.coin_pk_hex.clone(),
        enc_pk_hex: addr.enc_pk_hex.clone(),
    }
}

/// Last cached balances, or `None` if the session has not been
/// synced yet. Cheap — does not hit the indexer.
#[frb]
pub async fn session_cached_balances(session: &Session) -> Option<WalletBalances> {
    let state = session.inner.read().await;
    state
        .last_sync
        .as_ref()
        .map(|(facade, block_ts)| balances_from_facade(facade, *block_ts))
}

/// Force a one-shot sync against the indexer, resuming from the last
/// synced facade so it folds only new ticks rather than replaying from
/// genesis. The ticks fold into the facade the session holds once they
/// are drained, so a spend booked or released during the drain
/// survives. Returns fresh balances. Errors with `wallet is offline`
/// if [`session_connect`] hasn't run.
#[frb]
pub async fn session_sync_now(session: &Session) -> anyhow::Result<WalletBalances> {
    let (session_view, prior) = {
        let state = session.inner.read().await;
        let view = state.require_session()?;
        let prior = state.last_sync.as_ref().map(|(f, _)| f.clone());
        (view, prior)
    };
    let (started_from, drained) = drain_wallet_sync(&session_view, prior).await?;
    let block_ts_secs = drained.chain_time().to_secs();
    let facade = session
        .fold_last_sync(
            &session_view.network,
            started_from,
            block_ts_secs,
            |current| drained.fold_into(current, &session_view.wallet),
        )
        .await?;
    Ok(balances_from_facade(&facade, block_ts_secs))
}

// ---------------------------------------------------------------------------
// transfer
// ---------------------------------------------------------------------------

/// Send `amount_atomic` of native NIGHT to `to_bech32`. Re-syncs the
/// facade up front to pick up any inflight changes, builds the
/// transfer recipe, signs + proves + submits it, waits up to the
/// requested stage. Returns the resulting tx hash + block info.
///
/// `wait` must be `"submitted"`, `"in-block"`, or `"finalized"`.
#[frb]
pub async fn session_send_native(
    session: &Session,
    to_bech32: String,
    amount_atomic: String,
    wait: String,
) -> anyhow::Result<TransferOutcome> {
    let amount: u128 = amount_atomic
        .parse()
        .map_err(|e| anyhow::anyhow!("parsing amount: {e}"))?;
    let stage = parse_wait_stage(&wait)?;

    let recipient = UnshieldedAddress::parse(&to_bech32)
        .map_err(|e| anyhow::anyhow!("parsing recipient bech32: {e}"))?;

    let session_view = {
        let state = session.inner.read().await;
        state.require_session()?
    };

    // Critical section: hold the submit lock across facade snapshot →
    // build → submit → post-spend store. `fold_last_sync` (the sync
    // write path) takes the same lock, so the snapshot below
    // cannot be invalidated by a concurrent fold between UTXO
    // selection and submission, and a second submit cannot build
    // against inputs this one is about to spend.
    let _submit_guard = session.submit_lock.lock().await;

    // Build against the most recent synced facade. The reactive sync
    // loop keeps `last_sync` current (it's a consistent snapshot), so a
    // blocking full re-sync here is wasteful — on a long chain it
    // re-folds from genesis and stalls the Send button. Fall back to a
    // one-shot sync only when no sync has run yet this session.
    let synced = match session.last_sync_clone().await {
        Some((facade, _)) => facade,
        None => sync_wallet_fresh(&session_view).await?,
    };

    // Build the recipe under the freshly snapshotted facade. The
    // post-spend facade is stored back only after the submission is
    // accepted — a build or submit failure must not leave the cached
    // state projecting a spend that never happened.
    let (recipe, updated_facade) = {
        // ThreadRng is !Send (internal Rc); use OsRng so the future
        // returned by this fn is Send for frb's wrap_async.
        let mut rng = rand::rngs::OsRng;
        let state = session.inner.read().await;
        let zswap = state.wallet.zswap_secret_keys();
        let dust_sk = state.wallet.dust_secret_key();
        let signing_key = state.wallet.signing_key.clone();
        let verifying_key = state.wallet.verifying_key.clone();
        let owner_bytes = state.wallet.owner_bytes();

        let outputs = vec![CombinedTokenTransfer::Unshielded(vec![
            UnshieldedTokenTransfer {
                token_type: TokenType::new("native"),
                recipient: recipient.0,
                amount,
            },
        ])];

        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust_sk,
            night_signing_key: &signing_key,
            night_verifying_key: &verifying_key,
            sender_owner: owner_bytes,
        };
        let options = TransferOptions {
            ttl: ttl_from(synced.chain_tip_ts()),
            current_time: synced.chain_tip_ts(),
            pay_fees: true,
        };
        build_facade_transfer_recipe(&mut rng, synced.clone(), &outputs, &keys, &options)
            .map_err(|e| anyhow::anyhow!("build transfer recipe: {e}"))?
    };

    let event = submit_booking(
        session,
        &session_view,
        recipe,
        updated_facade,
        synced.chain_tip_ts().to_secs(),
        stage,
        Some(NativeSend {
            recipient_bech32: to_bech32,
            amount_atomic: amount,
        }),
    )
    .await?;
    drop(_submit_guard);

    let block = event.block().map(|(h, n)| (h.to_owned(), n as i64));
    Ok(TransferOutcome {
        tx_hash: event.tx_hash().to_owned(),
        stage: event.stage().as_tag().to_owned(),
        block_hash: block.as_ref().map(|(h, _)| h.clone()),
        block_height: block.map(|(_, n)| n),
    })
}

// ---------------------------------------------------------------------------
// dust designation (register / deregister NIGHT for dust generation)
// ---------------------------------------------------------------------------

/// Designate this wallet's NIGHT for dust generation — registers every
/// available, not-yet-registered NIGHT UTxO against the wallet's own
/// dust address (the Lace "dust designation" flow). Builds + proves +
/// submits the registration tx via the active proving backend. After it
/// lands, dust starts accruing.
#[frb]
pub async fn session_register_dust(session: &Session) -> anyhow::Result<TransferOutcome> {
    dust_designation(session, true).await
}

/// Un-designate this wallet's NIGHT from dust generation — deregisters
/// every currently-registered NIGHT UTxO. The deregistration tx's fee
/// is balanced from already-generated dust (so the wallet needs some
/// spendable DUST first).
#[frb]
pub async fn session_deregister_dust(session: &Session) -> anyhow::Result<TransferOutcome> {
    dust_designation(session, false).await
}

/// Shared register/deregister driver. `register = true` builds a dust
/// registration over unregistered NIGHT; `false` builds a
/// deregistration over registered NIGHT. Mirrors the CLI's
/// `register_dust` / `deregister_dust` and the `session_send_native`
/// submit pipeline.
async fn dust_designation(session: &Session, register: bool) -> anyhow::Result<TransferOutcome> {
    use moonproof_ledger::ledger::dust::DustPublicKey;

    let session_view = {
        let state = session.inner.read().await;
        state.require_session()?
    };

    // Same critical section as `session_send_native`: snapshot →
    // build → submit → post-spend store all under the submit lock so
    // the sync loop (and any concurrent send) can't invalidate the
    // UTXO selection mid-flight.
    let _submit_guard = session.submit_lock.lock().await;

    // Build against the most recent synced facade (the resumable sync
    // loop keeps it current); fall back to a one-shot sync if none yet.
    let synced = match session.last_sync_clone().await {
        Some((facade, _)) => facade,
        None => sync_wallet_fresh(&session_view).await?,
    };

    // register -> select NIGHT not yet generating dust;
    // deregister -> select NIGHT currently generating dust.
    let candidates: Vec<_> = synced
        .unshielded
        .available()
        .filter(|u| u.meta.registered_for_dust_generation != register)
        .cloned()
        .collect();
    if candidates.is_empty() {
        anyhow::bail!(if register {
            "all available NIGHT is already designated for dust generation"
        } else {
            "no NIGHT is currently designated for dust generation"
        });
    }

    let (recipe, updated_facade) = {
        let mut rng = rand::rngs::OsRng;
        let state = session.inner.read().await;
        let dust_sk = state.wallet.dust_secret_key();
        let dust_pk = DustPublicKey::from(dust_sk.clone());
        let block_ts = synced.chain_tip_ts();
        let params = RegistrationParams {
            night_signing_key: &state.wallet.signing_key,
            night_verifying_key: &state.wallet.verifying_key,
            // Only deregistration needs it (to balance its fee from
            // existing dust); registration leaves it `None` and relies
            // on `allow_fee_payment`.
            dust_secret_key: if register { None } else { Some(&dust_sk) },
            ttl: ttl_from(block_ts),
            current_time: block_ts,
        };
        let (signed, updated_facade) = if register {
            build_registration_recipe(&mut rng, synced.clone(), &candidates, dust_pk, &params)
        } else {
            build_deregistration_recipe(&mut rng, synced.clone(), &candidates, &params)
        }
        .map_err(|e| {
            anyhow::anyhow!(
                "build dust {} recipe: {e}",
                if register {
                    "registration"
                } else {
                    "deregistration"
                }
            )
        })?;
        (signed.recipe, updated_facade)
    };

    // Return as soon as the tx is in a block — don't block on finality.
    // On fund-class networks `default_submission_stage` is `Finalized`
    // (minutes), which made "Designate for dust" feel hung. Dust accrues
    // over time regardless; the reactive sync surfaces it. Mirrors Lace,
    // which submits and lets its reactive layer confirm rather than
    // blocking the UI on finalization.
    let stage = SubmissionStage::InBlock;
    let event = submit_booking(
        session,
        &session_view,
        recipe,
        updated_facade,
        synced.chain_tip_ts().to_secs(),
        stage,
        None,
    )
    .await?;
    drop(_submit_guard);

    let block = event.block().map(|(h, n)| (h.to_owned(), n as i64));
    Ok(TransferOutcome {
        tx_hash: event.tx_hash().to_owned(),
        stage: event.stage().as_tag().to_owned(),
        block_hash: block.as_ref().map(|(h, _)| h.clone()),
        block_height: block.map(|(_, n)| n),
    })
}

/// Prove and submit `recipe`, wait for `stage`, and store `post_spend`
/// so UI reads and the next build see its inputs as spent before the
/// indexer confirms, unless the node refused the transaction so that no
/// block can hold it. A `send` that reaches `stage` is recorded as
/// pending in the activity stores. The session then follows the
/// transaction until what it booked is settled and its outcome known.
/// Call with `submit_lock` held; the store is a direct write, not
/// `fold_last_sync`, because that lock is not reentrant.
async fn submit_booking(
    session: &Session,
    session_view: &WalletSession,
    recipe: UnprovenTransactionRecipe,
    post_spend: FacadeState,
    block_ts_secs: u64,
    stage: SubmissionStage,
    send: Option<NativeSend>,
) -> anyhow::Result<moonproof_node_client::SubmissionEvent> {
    let backend = session.proving_backend().await;
    tracing::info!(?backend, "submit: proving backend");
    let finalized = prove_signed_recipe(session_view, recipe, &backend).await?;
    let bytes =
        serialize_finalized(&finalized).map_err(|e| anyhow::anyhow!("serialize_finalized: {e}"))?;
    let mut watch = SubmissionWatch::submit(session_view.node.as_ref(), bytes.clone()).await;
    let reached = watch.wait_for(stage).await;
    if watch.settled() != Some(SubmissionEnd::Excluded) {
        let protocol_version = post_spend.protocol_version();
        {
            let mut state = session.inner.write().await;
            state.last_sync = Some((post_spend, block_ts_secs));
        }
        let recorded = match &reached {
            Ok(event) => {
                session
                    .record(event, &bytes, send.as_ref(), protocol_version)
                    .await
            }
            Err(_) => None,
        };
        session.follow(finalized.transaction, watch, recorded).await;
    }
    reached.map_err(|e| translate_submission_error(&e, &session_view.network.name))
}

/// A native NIGHT transfer as the Activity tab shows it.
pub(crate) struct NativeSend {
    recipient_bech32: String,
    amount_atomic: u128,
}

impl NativeSend {
    /// The history row's `unshielded` section for this send.
    fn section(&self) -> serde_json::Value {
        serde_json::json!({
            "direction": "sent",
            "recipient": self.recipient_bech32,
            "amount_atomic": self.amount_atomic.to_string(),
            "token": "native",
        })
    }

    /// The send `tx` makes when it pays NIGHT to exactly one owner
    /// other than `own`, the shape of every transfer the wallet builds.
    pub(crate) fn of(
        tx: &FinalizedTransaction,
        own: [u8; 32],
        network: &NetworkId,
    ) -> Option<Self> {
        use moonproof_ledger::coin_structure::coin::NIGHT;
        use moonproof_ledger::ledger::structure::Transaction;
        let Transaction::Standard(stx) = tx else {
            return None;
        };
        let mut paid = stx.intents.iter().flat_map(|entry| {
            let offer = entry.1.guaranteed_unshielded_offer.clone();
            offer
                .map(|offer| {
                    offer
                        .outputs
                        .iter()
                        .map(|o| (*o).clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        let mut others = paid.by_ref().filter(|o| o.owner.0 .0 != own);
        let first = others.next()?;
        if others.next().is_some() || first.type_ != NIGHT {
            return None;
        }
        let recipient_bech32 = UnshieldedAddress(first.owner.0 .0)
            .encode(network)
            .and_then(|repr| repr.to_string())
            .ok()?;
        Some(Self {
            recipient_bech32,
            amount_atomic: first.value,
        })
    }
}

/// The intent segments of `tx`, as its pending entry lists them.
fn intent_segments(tx: &FinalizedTransaction) -> Vec<u16> {
    match tx {
        moonproof_ledger::ledger::structure::Transaction::Standard(stx) => {
            let mut segments: Vec<u16> = stx.intents.keys().collect();
            segments.sort_unstable();
            segments
        }
        moonproof_ledger::ledger::structure::Transaction::ClaimRewards(_) => Vec::new(),
    }
}

/// Where a history row's protocol version comes from.
enum OutcomeVersion {
    /// The synced facade's, when the submission was built.
    Known(ProtocolVersion),
    /// The chain tip's, asked of this indexer when the outcome is
    /// recorded, for a submission re-followed after a restart.
    TipOf(String),
}

/// A submission recorded as pending, holding what its history row shows
/// until the chain's outcome gives that row its status.
pub(crate) struct RecordedSubmission {
    stores: ActivityStores,
    tx_hash: String,
    submitted_at_ms: i64,
    version: OutcomeVersion,
    segment_ids: Vec<u16>,
    unshielded: Option<serde_json::Value>,
    extra: serde_json::Map<String, serde_json::Value>,
}

impl RecordedSubmission {
    /// The record of a submission still pending in `stores` from an
    /// earlier run, whose send details are read back from `tx`.
    fn resumed(
        stores: ActivityStores,
        entry: &PendingTransactionEntry,
        tx: &FinalizedTransaction,
        own: [u8; 32],
        network: &NetworkConfig,
    ) -> Self {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "submitted_at_unix_ms".to_owned(),
            serde_json::Value::Number(entry.creation_time_ms.into()),
        );
        Self {
            stores,
            tx_hash: entry.hash.clone(),
            submitted_at_ms: entry.creation_time_ms,
            version: OutcomeVersion::TipOf(network.indexer_http.clone()),
            segment_ids: entry.segment_ids.clone(),
            unshielded: NativeSend::of(tx, own, &network.network_id).map(|send| send.section()),
            extra,
        }
    }

    /// Write the history row with the status the chain gave the
    /// transaction and what each segment did, then stamp `result` on
    /// the pending entry. In that order a pending entry that has left
    /// flight always has its history row.
    async fn record_outcome(self, result: &PendingTransactionResult) -> anyhow::Result<()> {
        let protocol_version = match &self.version {
            OutcomeVersion::Known(version) => *version,
            OutcomeVersion::TipOf(indexer_http) => {
                moonproof_wallet::fetch_chain_parameters(indexer_http)
                    .await
                    .map_err(|e| anyhow::anyhow!("read the chain's protocol version: {e}"))?
                    .protocol_version
            }
        };
        let mut extra = self.extra;
        let failed_segments: Vec<serde_json::Value> = result
            .segments
            .iter()
            .filter(|segment| !segment.success)
            .map(|segment| serde_json::Value::Number(segment.id.into()))
            .collect();
        if !failed_segments.is_empty() {
            extra.insert(
                "failed_segments".to_owned(),
                serde_json::Value::Array(failed_segments),
            );
        }
        extra.insert(
            connector::EXECUTION_STATUS_KEY.to_owned(),
            serde_json::to_value(connector::execution_status(&self.segment_ids, result))?,
        );
        let history_entry = TransactionHistoryEntry {
            hash: self.tx_hash.clone(),
            protocol_version,
            status: match result.status {
                PendingTransactionStatus::Success => TransactionHistoryStatus::Success,
                PendingTransactionStatus::PartialSuccess => {
                    TransactionHistoryStatus::PartialSuccess
                }
                PendingTransactionStatus::Failure => TransactionHistoryStatus::Failure,
            },
            identifiers: None,
            timestamp_ms: Some(self.submitted_at_ms),
            fees: None,
            shielded: None,
            unshielded: self.unshielded,
            dust: None,
            extra: serde_json::Value::Object(extra),
        };
        self.stores
            .history
            .upsert(history_entry)
            .await
            .map_err(|e| anyhow::anyhow!("upsert tx-history: {e}"))?;
        self.stores
            .pending
            .mark_result(&self.tx_hash, result.clone())
            .await
            .map_err(|e| anyhow::anyhow!("mark pending-tx result: {e}"))
    }
}

impl Session {
    /// The protocol version a history row records: the synced facade's,
    /// or the chain tip's before the first sync.
    pub(crate) async fn protocol_version(&self) -> anyhow::Result<ProtocolVersion> {
        let (synced, indexer_http) = {
            let s = self.inner.read().await;
            (
                s.last_sync
                    .as_ref()
                    .map(|(facade, _)| facade.protocol_version()),
                s.network.indexer_http.clone(),
            )
        };
        match synced {
            Some(version) => Ok(version),
            None => Ok(moonproof_wallet::fetch_chain_parameters(&indexer_http)
                .await
                .map_err(|e| anyhow::anyhow!("read the chain's protocol version: {e}"))?
                .protocol_version),
        }
    }

    /// Record a submission that reached its stage as pending, when the
    /// session keeps activity stores. A failure to write is logged: the
    /// transaction is on its way either way.
    pub(crate) async fn record(
        &self,
        event: &moonproof_node_client::SubmissionEvent,
        tx_bytes: &[u8],
        send: Option<&NativeSend>,
        protocol_version: ProtocolVersion,
    ) -> Option<RecordedSubmission> {
        let stores = self.activity_stores_clone().await?;
        match record_submitted(stores, event, tx_bytes, send, protocol_version).await {
            Ok(recorded) => Some(recorded),
            Err(e) => {
                tracing::warn!("recording submission to pending-tx failed: {e}");
                None
            }
        }
    }
}

/// Record the just-submitted transaction as pending. A native NIGHT
/// transfer keeps its recipient and amount for the history row its
/// outcome writes, so the Activity tab can render `Sent X NIGHT to
/// <addr>` without re-deriving them from raw bytes.
async fn record_submitted(
    stores: ActivityStores,
    event: &moonproof_node_client::SubmissionEvent,
    tx_bytes: &[u8],
    send: Option<&NativeSend>,
    protocol_version: ProtocolVersion,
) -> anyhow::Result<RecordedSubmission> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let tx_hash = event.tx_hash().to_owned();
    let segment_ids =
        moonproof_ledger::serialize::tagged_deserialize::<FinalizedTransaction>(tx_bytes)
            .map(|tx| intent_segments(&tx))
            .unwrap_or_default();

    stores
        .pending
        .upsert(PendingTransactionEntry {
            hash: tx_hash.clone(),
            creation_time_ms: now_ms,
            segment_ids: segment_ids.clone(),
            ttl_secs: Some(TRANSACTION_TTL_SECS as i64),
            raw_tx_hex: Some(hex::encode(tx_bytes)),
            result: None,
        })
        .await
        .map_err(|e| anyhow::anyhow!("upsert pending-tx: {e}"))?;

    let mut extra = serde_json::Map::new();
    extra.insert(
        "stage".to_owned(),
        serde_json::Value::String(event.stage().as_tag().to_owned()),
    );
    if let Some((block_hash, block_height)) = event.block() {
        extra.insert(
            "block_hash".to_owned(),
            serde_json::Value::String(block_hash.to_owned()),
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

    Ok(RecordedSubmission {
        stores,
        tx_hash,
        submitted_at_ms: now_ms,
        version: OutcomeVersion::Known(protocol_version),
        segment_ids,
        unshielded: send.map(NativeSend::section),
        extra,
    })
}

// ---------------------------------------------------------------------------
// internals
// ---------------------------------------------------------------------------

fn resolve_keystore_dir(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    crate::api::data_dir::keystores_dir(data_dir)
        .ok_or_else(|| anyhow::anyhow!("could not resolve a default keystore dir"))
}

fn network_info_to_config(info: &NetworkInfo) -> NetworkConfig {
    let chain_kind = info
        .chain_kind
        .clone()
        .unwrap_or_else(|| info.network_id.clone());
    let network_id = NetworkId::from_label(&info.network_id);
    NetworkConfig {
        name: info.name.clone(),
        indexer_http: info.indexer_http.clone(),
        node_ws: info.node_ws.clone(),
        proof_server_url: info.proof_server_url.clone(),
        proof_server_remote_url: info.proof_server_remote_url.clone(),
        network_id,
        chain_kind,
    }
}

fn parse_wait_stage(s: &str) -> anyhow::Result<SubmissionStage> {
    match s {
        "submitted" => Ok(SubmissionStage::Submitted),
        "in-block" | "in_block" => Ok(SubmissionStage::InBlock),
        "finalized" => Ok(SubmissionStage::Finalized),
        other => Err(anyhow::anyhow!(
            "wait must be `submitted` | `in-block` | `finalized`, got `{other}`"
        )),
    }
}

fn balances_from_facade(facade: &FacadeState, block_ts_secs: u64) -> WalletBalances {
    use moonproof_ledger::base_crypto::time::Timestamp;
    let native = TokenType::new("native");
    let night_avail = facade.unshielded.available_balance(&native);
    let dust_avail = dust_wallet_balance(&facade.dust, Timestamp::from_secs(block_ts_secs));
    WalletBalances {
        night_available_atomic: night_avail.to_string(),
        dust_available_atomic: dust_avail.to_string(),
        night_registered: facade
            .unshielded
            .available()
            .any(|u| u.meta.registered_for_dust_generation),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use moonproof_contracts::providers::StaticPassword;
    use moonproof_indexer_client::{BlockRef, UnshieldedTxRaw, UnshieldedUtxoRaw};
    use moonproof_ledger::base_crypto::time::Duration;
    use moonproof_ledger::ledger::dust::DustParameters;
    use moonproof_node_client::SubmissionEvent;
    use moonproof_wallet::pending_tx::SegmentResult;
    use moonproof_wallet::shielded::ShieldedState;
    use moonproof_wallet::{
        fold_unshielded_ticks, DustState, UnshieldedState, UtxoId, GENESIS_MINT_WALLET_SEED_HEX,
    };

    use super::*;

    const RECIPIENT: &str = "mn_addr_undeployed1recipient";

    pub(crate) fn localdev() -> NetworkConfig {
        session::preset_by_name("localdev").unwrap()
    }

    pub(crate) fn session_on(
        network: NetworkConfig,
        node: Option<StdArc<PolkadotNodeClient>>,
        activity: Option<ActivityStores>,
        data_dir: Option<String>,
    ) -> Session {
        let seed = hex::decode(GENESIS_MINT_WALLET_SEED_HEX).unwrap();
        let wallet = Wallet::from_seed(&seed, network.network_id.clone()).unwrap();
        let addresses = moonproof_wallet::derive_addresses(&seed, &network.network_id).unwrap();
        Session {
            inner: Arc::new(RwLock::new(SessionState {
                network,
                wallet,
                seed: zeroize::Zeroizing::new(seed),
                node,
                addresses,
                last_sync: None,
                data_dir,
                activity,
                activity_quarantined: None,
                snapshot_store: None,
                last_snapshot_save: None,
            })),
            submit_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub(crate) fn activity_stores(dir: &tempfile::TempDir) -> ActivityStores {
        try_open_activity_stores(
            dir.path().join("wallet.redb"),
            "salama:undeployed".to_owned(),
            Arc::new(StaticPassword::new("TheQuickBrownFox-12345!")),
        )
        .expect("open the activity stores")
    }

    fn empty_facade(wallet: &Wallet) -> FacadeState {
        FacadeState::new(
            ShieldedState::init_empty(&wallet.zswap_secret_keys(), NetworkId::Undeployed),
            UnshieldedState::empty(),
            DustState::init_empty(
                DustParameters {
                    night_dust_ratio: 1_000,
                    generation_decay_rate: 1,
                    dust_grace_period: Duration::from_secs(60),
                },
                &wallet.dust_secret_key(),
                NetworkId::Undeployed,
            ),
            NetworkId::Undeployed,
        )
    }

    fn creating(id: i64, intent_byte: u8) -> UnshieldedTxRaw {
        UnshieldedTxRaw {
            kind: "UnshieldedTransaction".to_owned(),
            status: Some("SUCCESS".to_owned()),
            transaction_id: Some(id),
            transaction_hash: Some(format!("{id:064x}")),
            block: Some(BlockRef {
                hash: "00".to_owned(),
                height: id,
            }),
            block_time_secs: Some(1_700_000_000),
            created_utxos: vec![UnshieldedUtxoRaw {
                owner: String::new(),
                token_type: "00".repeat(32),
                value: "1000".to_owned(),
                intent_hash: hex::encode([intent_byte; 32]),
                output_index: 0,
                ctime: Some(1_700_000_000),
                initial_nonce: "cd".to_owned(),
                registered_for_dust_generation: false,
            }],
            spent_utxos: Vec::new(),
            highest_transaction_id: None,
        }
    }

    fn in_block(tx_hash: &str) -> SubmissionEvent {
        SubmissionEvent::InBlock {
            tx: vec![],
            block_hash: "0x02".into(),
            block_height: 5,
            tx_hash: tx_hash.into(),
        }
    }

    pub(crate) fn version() -> ProtocolVersion {
        ProtocolVersion(2_001_100)
    }

    fn send() -> NativeSend {
        NativeSend {
            recipient_bech32: RECIPIENT.to_owned(),
            amount_atomic: 1_000,
        }
    }

    #[tokio::test]
    async fn a_spend_booked_during_a_sync_survives_it() {
        let session = session_on(localdev(), None, None, None);
        let wallet = session.inner.read().await.wallet.clone();
        let owner = wallet.owner_bytes();
        let synced =
            fold_unshielded_ticks(empty_facade(&wallet), owner, [creating(1, 0xA1)]).unwrap();
        session.inner.write().await.last_sync = Some((synced, 1_700_000_000));
        let booked_utxo = UtxoId::new([0xA1; 32], 0);

        let (started_from, _) = session.last_sync_clone().await.unwrap();
        let (guard, facade) = session.begin_spend().await.unwrap();
        let booked = facade.unshielded.clone().spend_by_id(booked_utxo).unwrap();
        session.book(facade.with_unshielded(booked)).await;
        drop(guard);
        let folded = session
            .fold_last_sync(&localdev(), started_from, 1_700_000_100, |current| {
                fold_unshielded_ticks(current, owner, [creating(2, 0xB2)])
                    .map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await
            .unwrap();

        let (stored, block_ts) = session.last_sync_clone().await.unwrap();
        assert_eq!(block_ts, 1_700_000_100);
        for facade in [&folded, &stored] {
            assert!(facade.unshielded.has_pending(&booked_utxo));
            assert!(!facade.unshielded.has_available(&booked_utxo));
            assert!(facade.unshielded.has_available(&UtxoId::new([0xB2; 32], 0)));
        }
    }

    #[tokio::test]
    async fn a_send_stays_pending_until_the_chain_reports_its_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let stores = activity_stores(&dir);

        record_submitted(
            stores.clone(),
            &in_block("0xaa"),
            &[1, 2, 3],
            Some(&send()),
            version(),
        )
        .await
        .unwrap();

        let pending = stores.pending.get("0xaa").await.unwrap().unwrap();
        assert_eq!(pending.result, None);
        assert_eq!(pending.raw_tx_hex.as_deref(), Some("010203"));
        assert!(stores.history.get("0xaa").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn each_outcome_is_recorded_with_its_status() {
        let dir = tempfile::tempdir().unwrap();
        let stores = activity_stores(&dir);
        let session = session_on(localdev(), None, Some(stores.clone()), None);
        let outcomes = [
            ("0x01", PendingTransactionStatus::Success, "success"),
            ("0x02", PendingTransactionStatus::Failure, "failure"),
        ];

        for (hash, status, _) in &outcomes {
            let recorded = record_submitted(
                stores.clone(),
                &in_block(hash),
                &[],
                Some(&send()),
                version(),
            )
            .await
            .unwrap();
            recorded
                .record_outcome(&PendingTransactionResult {
                    status: *status,
                    segments: Vec::new(),
                })
                .await
                .unwrap();
        }

        let history = crate::api::activity::session_list_tx_history(&session)
            .await
            .unwrap();
        let pending = crate::api::activity::session_list_pending_txs(&session)
            .await
            .unwrap();
        for (hash, _, label) in &outcomes {
            let row = history.iter().find(|row| row.tx_hash == *hash).unwrap();
            assert_eq!(row.status, *label);
            assert_eq!(row.counterparty.as_deref(), Some(RECIPIENT));
            assert_eq!(
                row.stage.as_deref(),
                Some(SubmissionStage::InBlock.as_tag())
            );
            let entry = pending.iter().find(|entry| entry.tx_hash == *hash).unwrap();
            assert_eq!(entry.status, *label);
            let stored = stores.history.get(hash).await.unwrap().unwrap();
            assert!(stored.extra.get("failed_segments").is_none());
        }
    }

    #[tokio::test]
    async fn a_partial_success_records_the_segments_that_failed() {
        let dir = tempfile::tempdir().unwrap();
        let stores = activity_stores(&dir);
        let result = PendingTransactionResult {
            status: PendingTransactionStatus::PartialSuccess,
            segments: vec![
                SegmentResult {
                    id: 0,
                    success: true,
                },
                SegmentResult {
                    id: 1,
                    success: false,
                },
                SegmentResult {
                    id: 2,
                    success: false,
                },
            ],
        };

        let recorded = record_submitted(
            stores.clone(),
            &in_block("0xbb"),
            &[],
            Some(&send()),
            version(),
        )
        .await
        .unwrap();
        recorded.record_outcome(&result).await.unwrap();

        let pending = stores.pending.get("0xbb").await.unwrap().unwrap();
        assert_eq!(pending.result, Some(result));
        let history = stores.history.get("0xbb").await.unwrap().unwrap();
        assert_eq!(history.status, TransactionHistoryStatus::PartialSuccess);
        assert_eq!(
            history.extra.get("failed_segments"),
            Some(&serde_json::json!([1, 2]))
        );
    }

    #[tokio::test]
    async fn a_fold_for_a_network_the_session_left_is_refused() {
        let session = session_on(localdev(), None, None, None);
        let wallet = session.inner.read().await.wallet.clone();
        let started_from = empty_facade(&wallet);
        session.inner.write().await.network = session::preset_by_name("preview").unwrap();

        let folded = session
            .fold_last_sync(&localdev(), started_from, 1_700_000_100, Ok)
            .await;

        assert!(folded.is_err());
        assert!(session.last_sync_clone().await.is_none());
    }

    #[tokio::test]
    async fn an_outcome_records_the_protocol_version_and_what_each_segment_did() {
        let dir = tempfile::tempdir().unwrap();
        let stores = activity_stores(&dir);
        let mut recorded =
            record_submitted(stores.clone(), &in_block("0xcc"), &[], None, version())
                .await
                .unwrap();
        recorded.segment_ids = vec![1, 2];

        recorded
            .record_outcome(&PendingTransactionResult {
                status: PendingTransactionStatus::PartialSuccess,
                segments: vec![SegmentResult {
                    id: 2,
                    success: false,
                }],
            })
            .await
            .unwrap();

        let history = stores.history.get("0xcc").await.unwrap().unwrap();
        assert_eq!(history.protocol_version, version());
        assert_eq!(history.unshielded, None);
        assert_eq!(
            history.extra.get(connector::EXECUTION_STATUS_KEY),
            Some(&serde_json::json!({"0": "Success", "1": "Success", "2": "Failure"}))
        );
    }

    const LIVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

    /// The genesis wallet on the local harness, proving through its
    /// proof server, with activity stores under `dir`. `None` when the
    /// harness is not running.
    pub(crate) async fn live_session(dir: &tempfile::TempDir) -> Option<Session> {
        moonproof_test_fixtures::require_local_dev().await?;
        let network = localdev();
        let node = connect_node(&network)
            .await
            .expect("connect the local node");
        let data_dir = dir.path().display().to_string();
        crate::api::prover::write_proving_backend(
            network.network_id.to_string(),
            crate::api::prover::ProvingBackend {
                kind: "local_proof_server".to_owned(),
                url: network.proof_server_url.clone(),
            },
            Some(data_dir.clone()),
        )
        .expect("select the local proof server");
        let stores = activity_stores(dir);
        Some(session_on(
            network,
            Some(node),
            Some(stores),
            Some(data_dir),
        ))
    }

    /// Wait until the pending entry for `tx_hash` carries the chain's
    /// result.
    pub(crate) async fn outcome_of(
        stores: &ActivityStores,
        tx_hash: &str,
    ) -> PendingTransactionResult {
        let deadline = tokio::time::Instant::now() + LIVE_TIMEOUT;
        loop {
            let entry = stores.pending.get(tx_hash).await.unwrap();
            if let Some(result) = entry.and_then(|entry| entry.result) {
                return result;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no outcome recorded for {tx_hash} within {LIVE_TIMEOUT:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn sync_now_keeps_a_spend_booked_while_it_drains() {
        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        session_sync_now(&session).await.expect("first sync");

        let sync_done = std::sync::atomic::AtomicBool::new(false);
        let (synced, (booked_id, booked_mid_sync)) = tokio::join!(
            async {
                let synced = session_sync_now(&session).await;
                sync_done.store(true, std::sync::atomic::Ordering::SeqCst);
                synced
            },
            async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let (guard, facade) = session.begin_spend().await.unwrap();
                let utxo = facade
                    .unshielded
                    .available()
                    .find(|u| u.utxo.token_type.as_str() == "native")
                    .cloned()
                    .expect("the genesis wallet holds NIGHT");
                let booked = facade.unshielded.clone().spend(&utxo).unwrap();
                session.book(facade.with_unshielded(booked)).await;
                drop(guard);
                (
                    utxo.id(),
                    !sync_done.load(std::sync::atomic::Ordering::SeqCst),
                )
            }
        );
        synced.expect("second sync");

        assert!(
            booked_mid_sync,
            "the sync ended before the booking was made"
        );
        let (facade, _) = session.last_sync_clone().await.unwrap();
        assert!(facade.unshielded.has_pending(&booked_id));
        assert!(!facade.unshielded.has_available(&booked_id));
    }

    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn a_native_send_records_success_once_the_indexer_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        let stores = session.activity_stores_clone().await.unwrap();
        session_sync_now(&session).await.expect("sync");
        let recipient = Wallet::from_hex_seed(
            "0000000000000000000000000000000000000000000000000000000000000007",
            NetworkId::Undeployed,
        )
        .unwrap()
        .bech32_address;

        let outcome = session_send_native(
            &session,
            recipient.clone(),
            "1000000".to_owned(),
            "in-block".to_owned(),
        )
        .await
        .expect("the transfer lands");

        let result = outcome_of(&stores, &outcome.tx_hash).await;
        assert_eq!(result.status, PendingTransactionStatus::Success);
        let history = crate::api::activity::session_list_tx_history(&session)
            .await
            .unwrap();
        let row = history
            .iter()
            .find(|row| row.tx_hash == outcome.tx_hash)
            .expect("the outcome wrote a history row");
        assert_eq!(row.status, "success");
        assert_eq!(row.counterparty.as_deref(), Some(recipient.as_str()));
    }

    /// Books one of the genesis wallet's NIGHT UTXOs into the fallible
    /// offer at segment 1 next to a UTXO that does not exist, so the
    /// guaranteed segment pays the fee and segment 1 fails.
    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn a_partial_success_is_recorded_and_releases_its_failed_segment() {
        use moonproof_ledger::base_crypto::hash::HashOutput;
        use moonproof_ledger::coin_structure::coin::{UserAddress, NIGHT};
        use moonproof_ledger::ledger::structure::{
            Intent, IntentHash, UnshieldedOffer, UtxoOutput, UtxoSpend,
        };
        use moonproof_ledger::signatures::Signature;
        use moonproof_wallet::dust::ledger_adapter::sign_dust_intent;
        use moonproof_wallet::unshielded::ledger_adapter::{
            build_transaction, to_ledger_intent_hash,
        };
        use moonproof_wallet::{build_dust_balancing_tx, FeeContext};

        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        let stores = session.activity_stores_clone().await.unwrap();
        session_sync_now(&session).await.expect("sync");
        let session_view = session.inner.read().await.require_session().unwrap();
        let wallet = session_view.wallet.clone();

        let (guard, synced) = session.begin_spend().await.unwrap();
        let booked_utxo = synced
            .unshielded
            .available()
            .filter(|u| u.utxo.token_type.as_str() == "native")
            .min_by_key(|u| u.utxo.value)
            .cloned()
            .expect("the genesis wallet holds NIGHT");
        let mut inputs = vec![
            UtxoSpend {
                value: booked_utxo.utxo.value,
                owner: wallet.verifying_key.clone(),
                type_: NIGHT,
                intent_hash: to_ledger_intent_hash(booked_utxo.utxo.id.intent_hash),
                output_no: booked_utxo.utxo.id.output_no,
            },
            UtxoSpend {
                value: 1,
                owner: wallet.verifying_key.clone(),
                type_: NIGHT,
                intent_hash: IntentHash(HashOutput([0xED; 32])),
                output_no: 0,
            },
        ];
        inputs.sort();
        let fallible = UnshieldedOffer::<Signature, _> {
            inputs: inputs.into(),
            outputs: vec![UtxoOutput {
                value: booked_utxo.utxo.value + 1,
                owner: UserAddress::from(wallet.verifying_key.clone()),
                type_: NIGHT,
            }]
            .into(),
            signatures: Vec::<Signature>::new().into(),
        };
        let now = synced.chain_tip_ts();
        let ttl = now + Duration::from_secs(600);
        let mut rng = rand::rngs::OsRng;
        let intent = Intent::new(
            &mut rng,
            None,
            Some(fallible),
            vec![],
            vec![],
            vec![],
            None,
            ttl,
        );
        let intent =
            sign_dust_intent(intent, 1, &wallet.signing_key, &mut rng).expect("sign intent");
        let network_id = synced.network_id().as_str().to_owned();
        let base = build_transaction(intent, 1, network_id.clone());
        let (dust_after, leg) = build_dust_balancing_tx(
            &mut rng,
            synced.dust.clone(),
            &wallet.dust_secret_key(),
            &base,
            &FeeContext {
                current_time: now,
                ttl,
                network_id: &network_id,
                ledger_parameters: synced.ledger_parameters(),
            },
        )
        .expect("the genesis wallet's Dust covers the fee");
        let unproven = base
            .merge(&leg.expect("a fallible offer pays a fee"))
            .expect("merge the fee leg");
        let booked_unshielded = synced.unshielded.clone().spend(&booked_utxo).unwrap();
        let post_spend = synced
            .clone()
            .with_dust(dust_after)
            .with_unshielded(booked_unshielded);

        let event = submit_booking(
            &session,
            &session_view,
            UnprovenTransactionRecipe {
                transaction: unproven,
            },
            post_spend,
            now.to_secs(),
            SubmissionStage::InBlock,
            Some(send()),
        )
        .await
        .expect("the node includes a transaction whose guaranteed segment applies");
        drop(guard);
        let (booked, _) = session.last_sync_clone().await.unwrap();
        assert!(booked.unshielded.has_pending(&booked_utxo.id()));

        let result = outcome_of(&stores, event.tx_hash()).await;
        assert_eq!(result.status, PendingTransactionStatus::PartialSuccess);
        let history = stores.history.get(event.tx_hash()).await.unwrap().unwrap();
        assert_eq!(history.status, TransactionHistoryStatus::PartialSuccess);
        assert_eq!(
            history.extra.get("failed_segments"),
            Some(&serde_json::json!([1]))
        );
        let (released, _) = session.last_sync_clone().await.unwrap();
        assert!(released.unshielded.has_available(&booked_utxo.id()));
    }

    /// A run that quit before its send's outcome arrived leaves only the
    /// pending entry. Opening the session again follows it to its
    /// outcome and writes its history row.
    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn a_send_left_in_flight_by_an_earlier_run_is_settled_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        let stores = session.activity_stores_clone().await.unwrap();
        session_sync_now(&session).await.expect("sync");
        let session_view = session.inner.read().await.require_session().unwrap();
        let recipient = Wallet::from_hex_seed(
            "0000000000000000000000000000000000000000000000000000000000000009",
            NetworkId::Undeployed,
        )
        .unwrap();

        let (guard, synced) = session.begin_spend().await.unwrap();
        let wallet = &session_view.wallet;
        let now = synced.chain_tip_ts();
        let (recipe, _) = build_facade_transfer_recipe(
            &mut rand::rngs::OsRng,
            synced,
            &[CombinedTokenTransfer::Unshielded(vec![
                UnshieldedTokenTransfer {
                    token_type: TokenType::new("native"),
                    recipient: recipient.owner_bytes(),
                    amount: 1_000_000,
                },
            ])],
            &TransferSigningKeys {
                shielded_secret_keys: &wallet.zswap_secret_keys(),
                dust_secret_key: &wallet.dust_secret_key(),
                night_signing_key: &wallet.signing_key,
                night_verifying_key: &wallet.verifying_key,
                sender_owner: wallet.owner_bytes(),
            },
            &TransferOptions {
                ttl: ttl_from(now),
                current_time: now,
                pay_fees: true,
            },
        )
        .expect("build the send");
        drop(guard);
        let finalized =
            prove_signed_recipe(&session_view, recipe, &session.proving_backend().await)
                .await
                .expect("prove the send");
        let bytes = serialize_finalized(&finalized).unwrap();
        let mut watch = SubmissionWatch::submit(session_view.node.as_ref(), bytes.clone()).await;
        let event = watch
            .wait_for(SubmissionStage::InBlock)
            .await
            .expect("the send lands");
        stores
            .pending
            .upsert(PendingTransactionEntry {
                hash: event.tx_hash().to_owned(),
                creation_time_ms: 1,
                segment_ids: intent_segments(&finalized.transaction),
                ttl_secs: Some(TRANSACTION_TTL_SECS as i64),
                raw_tx_hex: Some(hex::encode(&bytes)),
                result: None,
            })
            .await
            .unwrap();

        let reopened = session_on(
            localdev(),
            Some(session_view.node.clone()),
            Some(stores.clone()),
            None,
        );
        reopened.refollow_pending().await;

        let result = outcome_of(&stores, event.tx_hash()).await;
        assert_eq!(result.status, PendingTransactionStatus::Success);
        let row = stores.history.get(event.tx_hash()).await.unwrap().unwrap();
        assert_eq!(row.status, TransactionHistoryStatus::Success);
        assert_eq!(
            row.unshielded.as_ref().and_then(|u| u.get("recipient")),
            Some(&serde_json::json!(recipient.bech32_address)),
            "the recipient is read back from the transaction"
        );
        let tip = moonproof_wallet::fetch_chain_parameters(&session_view.network.indexer_http)
            .await
            .unwrap();
        assert_eq!(row.protocol_version, tip.protocol_version);
    }
}
