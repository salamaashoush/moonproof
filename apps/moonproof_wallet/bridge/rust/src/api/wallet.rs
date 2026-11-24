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
use moonproof_indexer_client::HttpIndexerClient;
use moonproof_keystore::format as ks_format;
use moonproof_keystore::format::KeystoreAddresses;
use moonproof_node_client::PolkadotNodeClient;
use moonproof_node_client::SubmissionStage;
use moonproof_contracts::providers::wallet_disk;
use moonproof_contracts::providers::{
    DiskPendingTransactionsConfig, DiskPendingTransactionsStorage, DiskTransactionHistoryConfig,
    DiskTransactionHistoryStorage, PrivateStoragePassword, WalletStore, WalletStoreConfig,
};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::address::UnshieldedAddress;
use moonproof_wallet::facade::transfer::{
    CombinedTokenTransfer, TransferOptions, TransferSigningKeys, UnshieldedTokenTransfer,
};
use moonproof_wallet::pending_tx::{
    PendingTransactionEntry, PendingTransactionResult, PendingTransactionStatus,
    PendingTransactionsStorage,
};
use moonproof_wallet::session::{
    self, connect_node, derive_wallet, prove_signed_recipe, sync_wallet_fresh,
    sync_wallet_resumable, translate_submission_error, ttl_from, NetworkConfig,
    ProvingBackend as SessionProvingBackend, WalletSession, TRANSACTION_TTL_SECS,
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
    /// ([`Session::store_last_sync`] takes the same lock). Without it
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

    /// Persist the freshly-synced facade back into the session so
    /// subsequent calls (UI reads + further sync iterations) can
    /// resume from it. Also writes a serialized snapshot to the
    /// on-disk store (throttled to [`SNAPSHOT_SAVE_THROTTLE`]) so the
    /// next launch resumes from the saved cursor instead of genesis.
    pub(crate) async fn store_last_sync(&self, facade: FacadeState, block_ts_secs: u64) {
        // Serialize against an in-flight submit: a transfer holds
        // `submit_lock` across build→submit→post-spend-store, and a
        // sync tick must not interleave a facade write inside that
        // critical section (the submit path re-reads `last_sync`
        // under the same lock).
        let _submit_guard = self.submit_lock.lock().await;
        self.store_last_sync_locked(facade, block_ts_secs).await;
    }

    /// Fold a sync tick into the facade the session holds now rather
    /// than the one the sync loop last stored: a booking or a release
    /// written between two ticks must survive the second. The loop's
    /// own `started_from` stands in until the session holds a facade.
    pub(crate) async fn fold_last_sync<F>(
        &self,
        started_from: FacadeState,
        block_ts_secs: u64,
        fold: F,
    ) -> anyhow::Result<FacadeState>
    where
        F: FnOnce(FacadeState) -> anyhow::Result<FacadeState>,
    {
        let _submit_guard = self.submit_lock.lock().await;
        let current = self
            .last_sync_clone()
            .await
            .map_or(started_from, |(facade, _)| facade);
        let folded = fold(current)?;
        self.store_last_sync_locked(folded.clone(), block_ts_secs)
            .await;
        Ok(folded)
    }

    /// [`Self::store_last_sync`] for a caller already holding
    /// `submit_lock`.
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
    pub(crate) async fn zswap_keys(
        &self,
    ) -> moonproof_ledger::zswap::keys::SecretKeys {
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
    pub(crate) async fn last_sync_clone(
        &self,
    ) -> Option<(moonproof_wallet::FacadeState, u64)> {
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
    /// segments' bookings when it lands as a partial success. Holds
    /// the session only weakly, so a closed session is not kept alive.
    pub(crate) async fn follow(&self, tx: FinalizedTransaction, watch: SubmissionWatch) {
        let network = self.inner.read().await.network.clone();
        let inner = Arc::downgrade(&self.inner);
        let submit_lock = Arc::downgrade(&self.submit_lock);
        tokio::spawn(async move {
            let end = watch.end().await;
            let indexer = match HttpIndexerClient::new(&network.indexer_http) {
                Ok(indexer) => indexer,
                Err(e) => {
                    tracing::warn!(error = %e, "indexer unreachable; the transaction's TTL frees its bookings");
                    return;
                }
            };
            // Twice the TTL wallet-built transactions carry, so the TTL
            // passes first.
            let follow_limit = std::time::Duration::from_secs(2 * TRANSACTION_TTL_SECS);
            let Some(result) = ended_transaction_result(&indexer, &tx, end, follow_limit).await
            else {
                tracing::warn!("no result for a submitted transaction; leaving its bookings");
                return;
            };
            if result.status == PendingTransactionStatus::Success {
                return;
            }
            let (Some(inner), Some(submit_lock)) = (inner.upgrade(), submit_lock.upgrade()) else {
                return;
            };
            let _guard = submit_lock.lock().await;
            let mut s = inner.write().await;
            if s.network.name != network.name || s.network.network_id != network.network_id {
                return;
            }
            if let Some((facade, block_ts)) = s.last_sync.take() {
                s.last_sync = Some((facade.release_ended(&tx, &result), block_ts));
            }
        });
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

    Ok(Session {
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
    })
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
    tracing::warn!(
        "unreadable wallet.redb quarantined to {quarantined} — reopening a fresh store"
    );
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
            tracing::warn!(
                "could not quarantine corrupt {}: {e}",
                db_path.display()
            );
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
        Ok(Ok(s)) => Arc::new(
            moonproof_wallet::pending_tx::WatchedPendingTransactionsStorage::new(s),
        ),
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
        Ok(Ok(s)) => Arc::new(
            moonproof_wallet::tx_history::WatchedTransactionHistoryStorage::new(s),
        ),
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
/// synced facade (or persisted snapshot) so it folds only new ticks
/// rather than replaying from genesis. Updates the cached facade and
/// returns fresh balances. Errors with `wallet is offline` if
/// [`session_connect`] hasn't run.
#[frb]
pub async fn session_sync_now(session: &Session) -> anyhow::Result<WalletBalances> {
    let (session_view, prior) = {
        let state = session.inner.read().await;
        let view = state.require_session()?;
        let prior = state.last_sync.as_ref().map(|(f, _)| f.clone());
        (view, prior)
    };
    let facade = sync_wallet_resumable(&session_view, prior).await?;
    let block_ts_secs = facade.chain_tip_ts().to_secs();
    let balances = balances_from_facade(&facade, block_ts_secs);
    // Route through store_last_sync so the snapshot is persisted too.
    session.store_last_sync(facade, block_ts_secs).await;
    Ok(balances)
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
    // build → submit → post-spend store. `store_last_sync` (the sync
    // loop's write path) takes the same lock, so the snapshot below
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

    // Resolve the persisted proving backend for the active network
    // (in-process by default; user can flip to a local or remote
    // proof server in Settings → Configure Midnight Nodes).
    let backend = {
        let state = session.inner.read().await;
        let net_id = state.network.network_id.to_string();
        let data_dir = state.data_dir.clone();
        match crate::api::prover::read_proving_backend(net_id, data_dir) {
            Ok(b) => b.to_session(),
            Err(e) => {
                tracing::warn!(error = %e, "could not read proving backend; falling back to in-process");
                SessionProvingBackend::InProcess
            }
        }
    };
    tracing::info!(?backend, "send: proving backend");
    let (event, raw_tx_bytes) = submit_booking(
        session,
        &session_view,
        recipe,
        updated_facade,
        synced.chain_tip_ts().to_secs(),
        stage,
        &backend,
    )
    .await?;
    drop(_submit_guard);

    let activity = {
        let state = session.inner.read().await;
        state.activity.clone()
    };
    if let Some(stores) = activity.as_ref() {
        if let Err(e) = record_native_send(stores, &event, &raw_tx_bytes, &to_bech32, amount).await
        {
            tracing::warn!("recording submission to pending-tx + tx-history failed: {e}");
        }
    }
    // No manual notify — the Watched* storage wrappers used inside
    // the activity recorder broadcast Upserted events automatically
    // after each pending/history write.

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
                if register { "registration" } else { "deregistration" }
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
    let backend = {
        let state = session.inner.read().await;
        let net_id = state.network.network_id.to_string();
        let data_dir = state.data_dir.clone();
        match crate::api::prover::read_proving_backend(net_id, data_dir) {
            Ok(b) => b.to_session(),
            Err(e) => {
                tracing::warn!(error = %e, "could not read proving backend; falling back to in-process");
                SessionProvingBackend::InProcess
            }
        }
    };
    let (event, _) = submit_booking(
        session,
        &session_view,
        recipe,
        updated_facade,
        synced.chain_tip_ts().to_secs(),
        stage,
        &backend,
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
/// block can hold it. The session then follows the transaction until
/// what it booked is settled. Call with `submit_lock` held; the store
/// is a direct write, not `store_last_sync`, because that lock is not
/// reentrant. Returns the event and the submitted bytes.
async fn submit_booking(
    session: &Session,
    session_view: &WalletSession,
    recipe: UnprovenTransactionRecipe,
    post_spend: FacadeState,
    block_ts_secs: u64,
    stage: SubmissionStage,
    backend: &SessionProvingBackend,
) -> anyhow::Result<(moonproof_node_client::SubmissionEvent, Vec<u8>)> {
    let finalized = prove_signed_recipe(session_view, recipe, backend).await?;
    let bytes =
        serialize_finalized(&finalized).map_err(|e| anyhow::anyhow!("serialize_finalized: {e}"))?;
    let mut watch = SubmissionWatch::submit(session_view.node.as_ref(), bytes.clone()).await;
    let reached = watch.wait_for(stage).await;
    if watch.settled() != Some(SubmissionEnd::Excluded) {
        {
            let mut state = session.inner.write().await;
            state.last_sync = Some((post_spend, block_ts_secs));
        }
        session.follow(finalized.transaction, watch).await;
    }
    let event = reached.map_err(|e| translate_submission_error(e, &session_view.network.name))?;
    Ok((event, bytes))
}

/// Persist the just-submitted native NIGHT transfer into the
/// pending-tx + tx-history disk stores. Mirrors CLI's
/// `record_submission` but adds the recipient + amount under the
/// history entry's `unshielded` section so the Activity tab can
/// render `Sent X NIGHT to <addr>` without re-deriving from raw
/// bytes.
async fn record_native_send(
    stores: &ActivityStores,
    event: &moonproof_node_client::SubmissionEvent,
    tx_bytes: &[u8],
    recipient_bech32: &str,
    amount_atomic: u128,
) -> anyhow::Result<()> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let tx_hash = event.tx_hash().to_owned();
    let stage = event.stage();
    let block = event.block().map(|(h, n)| (h.to_owned(), n));

    let pending_entry = PendingTransactionEntry {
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
    stores
        .pending
        .upsert(pending_entry)
        .await
        .map_err(|e| anyhow::anyhow!("upsert pending-tx: {e}"))?;

    if matches!(stage, SubmissionStage::InBlock | SubmissionStage::Finalized) {
        let mut unshielded = serde_json::Map::new();
        unshielded.insert(
            "direction".to_owned(),
            serde_json::Value::String("sent".to_owned()),
        );
        unshielded.insert(
            "recipient".to_owned(),
            serde_json::Value::String(recipient_bech32.to_owned()),
        );
        unshielded.insert(
            "amount_atomic".to_owned(),
            serde_json::Value::String(amount_atomic.to_string()),
        );
        unshielded.insert(
            "token".to_owned(),
            serde_json::Value::String("native".to_owned()),
        );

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

        let history_entry = TransactionHistoryEntry {
            hash: tx_hash,
            protocol_version: moonproof_wallet::ProtocolVersion(8),
            status: TransactionHistoryStatus::Success,
            identifiers: None,
            timestamp_ms: Some(now_ms),
            fees: None,
            shielded: None,
            unshielded: Some(serde_json::Value::Object(unshielded)),
            dust: None,
            extra: serde_json::Value::Object(extra),
        };
        stores
            .history
            .upsert(history_entry)
            .await
            .map_err(|e| anyhow::anyhow!("upsert tx-history: {e}"))?;
    }
    Ok(())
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
