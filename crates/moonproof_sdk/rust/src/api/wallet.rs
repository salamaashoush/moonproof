//! Wallet session surface of the Moonproof Flutter SDK.
//!
//! Wraps `moonproof_wallet::session` — open a wallet from an unlocked
//! keystore, sync the facade state against the indexer, query
//! addresses / balances, send a native NIGHT transfer.
//!
//! The session is an opaque handle on the Dart side. Internally it
//! holds the derived [`FundedTestWallet`], the open node WebSocket,
//! the address bundle (computed once during open from the seed), and
//! the most recently synced [`FacadeState`] behind a `RwLock`.

use std::path::PathBuf;
use std::sync::Arc;

use flutter_rust_bridge::frb;
use moonproof_keystore::format as ks_format;
use moonproof_keystore::format::KeystoreAddresses;
use moonproof_node_client::SubmissionStage;
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::address::UnshieldedAddress;
use moonproof_wallet::facade::transfer::{
    CombinedTokenTransfer, TransferOptions, TransferSigningKeys, UnshieldedTokenTransfer,
};
use moonproof_node_client::PolkadotNodeClient;
use moonproof_wallet::session::{
    self, connect_node, derive_wallet, submit_signed_recipe, sync_wallet_fresh, ttl_from,
    NetworkConfig, SyncedWallet, WalletSession,
};
use moonproof_wallet::testing::FundedTestWallet;
use moonproof_wallet::{build_facade_transfer_recipe, dust_wallet_balance, FacadeState, TokenType};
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
    pub proof_server_url: Option<String>,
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
    let bytes = std::fs::read(&path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let entries: Vec<NetworkInfo> = serde_json::from_slice(&bytes)
        .map_err(|e| anyhow::anyhow!("parsing custom networks: {e}"))?;
    Ok(entries)
}

/// Add or replace a custom network entry, keyed by `entry.name`.
/// Built-in preset names (`localdev`, `testnet`, …) are rejected to
/// avoid shadowing the canonical URL table — pick a different name
/// for forks.
#[frb]
pub fn save_custom_network(
    entry: NetworkInfo,
    data_dir: Option<String>,
) -> anyhow::Result<()> {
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
    let dir = resolve_keystore_dir(data_dir)?;
    Ok(dir.join(CUSTOM_NETWORKS_FILENAME))
}

fn write_custom_networks(
    entries: &[NetworkInfo],
    data_dir: Option<String>,
) -> anyhow::Result<()> {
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
    inner: Arc<RwLock<SessionState>>,
}

struct SessionState {
    /// Network identity + endpoints. Always set; consumed lazily.
    network: NetworkConfig,
    /// Derived wallet — available immediately after unlock. Re-derived
    /// in-place when the network switches (Lace pattern: keys are
    /// network-independent, only the bech32 encoding rotates).
    wallet: FundedTestWallet,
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
}

impl SessionState {
    fn require_session(&self) -> anyhow::Result<WalletSession> {
        let node = self.node.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "wallet is offline — call sessionConnect(network) before sync / send"
            )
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
    let dir = resolve_keystore_dir(data_dir)?;
    let path = ks_format::keystore_path(&dir, &keystore_name)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let file = ks_format::read(&path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let seed = ks_format::unlock_encrypted_seed(&file, password.as_bytes())
        .map_err(|e| anyhow::anyhow!("unlocking keystore: {e}"))?;

    let net_cfg = network_info_to_config(&network);

    let wallet = seed.expose(|b| derive_wallet(&b.0, &net_cfg))?;
    let addresses =
        seed.expose(|b| moonproof_wallet::derive_addresses(&b.0, &net_cfg.network_id))?;
    let seed_bytes =
        zeroize::Zeroizing::new(seed.expose(|b| b.0.to_vec()));

    Ok(Session {
        inner: Arc::new(RwLock::new(SessionState {
            network: net_cfg,
            wallet,
            seed: seed_bytes,
            node: None,
            addresses,
            last_sync: None,
        })),
    })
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
    let node = connect_node(&net_cfg).await?;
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

/// Drop the session. The handle becomes inert; the underlying node
/// WebSocket closes when the last reference falls.
#[frb]
pub fn session_close(_session: Session) {
    // Move-by-value drops the Arc<RwLock<SessionState>>; the
    // node-client closes its WebSocket on Drop.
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

/// Force a sync against the indexer (replays from genesis — no
/// persistence). Updates the cached facade state and returns the
/// fresh balances. Errors with `wallet is offline` if
/// [`session_connect`] hasn't run.
#[frb]
pub async fn session_sync_now(session: &Session) -> anyhow::Result<WalletBalances> {
    let session_view = {
        let state = session.inner.read().await;
        state.require_session()?
    };
    let SyncedWallet { facade, block_ts } = sync_wallet_fresh(&session_view).await?;
    let block_ts_secs = block_ts.to_secs();
    let balances = balances_from_facade(&facade, block_ts_secs);
    let mut state = session.inner.write().await;
    state.last_sync = Some((facade, block_ts_secs));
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

    // Re-sync up front so we build the recipe against current state.
    let synced = sync_wallet_fresh(&session_view).await?;

    // Build the recipe under the freshly synced facade snapshot.
    let recipe = {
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
            ttl: ttl_from(synced.block_ts),
            current_time: synced.block_ts,
            pay_fees: true,
        };
        let (recipe, updated_facade) =
            build_facade_transfer_recipe(&mut rng, synced.facade.clone(), &outputs, &keys, &options)
                .map_err(|e| anyhow::anyhow!("build transfer recipe: {e}"))?;
        // Keep the projected facade so subsequent UI reads see the
        // pending spend even before the next sync confirms it.
        drop(state);
        let mut state = session.inner.write().await;
        state.last_sync = Some((updated_facade, synced.block_ts.to_secs()));
        recipe
    };

    let outcome = submit_signed_recipe(&session_view, recipe, stage).await?;

    let event = outcome.event;
    let block = event.block().map(|(h, n)| (h.to_owned(), n as i64));
    Ok(TransferOutcome {
        tx_hash: event.tx_hash().to_owned(),
        stage: event.stage().as_tag().to_owned(),
        block_hash: block.as_ref().map(|(h, _)| h.clone()),
        block_height: block.map(|(_, n)| n),
    })
}

// ---------------------------------------------------------------------------
// internals
// ---------------------------------------------------------------------------

fn resolve_keystore_dir(data_dir: Option<String>) -> anyhow::Result<PathBuf> {
    match data_dir {
        Some(s) => Ok(PathBuf::from(s)),
        None => dirs::config_dir()
            .map(|p| p.join("moonproof").join("keystores"))
            .ok_or_else(|| anyhow::anyhow!("could not resolve a default keystore dir")),
    }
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
    use midnight_base_crypto::time::Timestamp;
    let native = TokenType::new("native");
    let night_avail = facade.unshielded.available_balance(&native);
    let dust_avail = dust_wallet_balance(&facade.dust, Timestamp::from_secs(block_ts_secs));
    WalletBalances {
        night_available_atomic: night_avail.to_string(),
        dust_available_atomic: dust_avail.to_string(),
    }
}
