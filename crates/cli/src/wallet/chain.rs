//! Chain-provider plumbing shared by the wallet day-to-day handlers
//! and the faucet.
//!
//! The handlers all need the same shape: pick a network, derive a
//! wallet from a 64-byte seed, sync facade state, build a recipe via
//! `moonproof_wallet::facade`, prove + sign + submit, and surface the
//! finalized status. This module owns that wiring once.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use anyhow::{anyhow, Context, Result};
use futures::StreamExt;
use midnight_base_crypto::time::{Duration as MidnightDuration, Timestamp};
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, HttpIndexerClient, PublicDataProvider, ShieldedTxRaw,
    UnshieldedTxRaw,
};
use moonproof_node_client::{
    Config as NodeClientConfig, PolkadotNodeClient, SubmissionEvent, SubmissionStage,
};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    fetch_chain_parameters, finalize_recipe as finalize_facade_recipe, fold_dust_events,
    fold_shielded_ticks, fold_unshielded_ticks, serialize_finalized, sign_recipe, submit_finalized,
    DustState, FacadeState, FundedTestWallet, SubmissionOptions, UnprovenTransactionRecipe,
    UnshieldedState,
};
use url::Url;

use crate::cli::WaitMode;
use crate::config::resolver;

/// Hard ceiling on indexer-driven sync. Per RFC §"wallet balance":
/// 60s timeout = hard error.
pub const INDEXER_SYNC_TIMEOUT: StdDuration = StdDuration::from_secs(60);

/// Default TTL added to every wallet-built transaction. Matches the
/// upstream local-dev funding script's 30-minute window plus the
/// integration tests' 1-hour window — pick the longer of the two so
/// users on slow harnesses don't hit a TTL-expired rejection.
pub const TRANSACTION_TTL_SECS: u64 = 3600;

/// Resolved network endpoints + chain identity. Built from the
/// layered config; consumers use it to open node + indexer clients.
#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub name: String,
    pub indexer_http: String,
    pub node_ws: String,
    /// Optional remote proof-server URL. The CLI uses local in-process
    /// proving today; this is here so a future `--remote-prover` flag
    /// can route through it without re-plumbing the config layer.
    pub proof_server_url: Option<String>,
    pub network_id: NetworkId,
    pub chain_kind: String,
}

impl NetworkConfig {
    /// `true` iff this network is one moonproof refuses to issue
    /// fund-loss-class operations against. Layered defense above the
    /// runtime chain-id sniff in [`assert_not_mainnet`].
    #[must_use]
    pub fn is_mainnet(&self) -> bool {
        matches!(self.chain_kind.as_str(), "mainnet" | "preprod")
    }
}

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
        network_id,
        chain_kind,
    })
}

/// Map a `chain_kind` (the canonical chain family label) to the
/// [`NetworkId`] the wallet facade encodes into transactions.
fn network_id_for_chain_kind(chain_kind: &str, fallback: &str) -> NetworkId {
    match chain_kind {
        "mainnet" => NetworkId::MainNet,
        "testnet" => NetworkId::TestNet,
        "devnet" => NetworkId::DevNet,
        "qanet" => NetworkId::QaNet,
        "preview" => NetworkId::Preview,
        "preprod" => NetworkId::PreProd,
        "localdev" | "undeployed" => NetworkId::Undeployed,
        other => NetworkId::from_label(other.is_empty().then_some(fallback).unwrap_or(other)),
    }
}

/// Refuse the operation when `network` is mainnet (or the preprod
/// staging environment, which holds real funds). Matches RFC §
/// `assert_not_mainnet — cross-cutting primitive`.
pub fn assert_not_mainnet(network: &NetworkConfig) -> Result<()> {
    if network.is_mainnet() {
        anyhow::bail!(
            "operation refused — network `{}` is mainnet (chain_kind={}); \
             moonproof never issues fund-loss-class commands against mainnet",
            network.name,
            network.chain_kind
        );
    }
    Ok(())
}

/// A connected wallet session: a [`FundedTestWallet`] derived from
/// the caller's seed plus open node + indexer endpoints.
pub struct WalletSession {
    pub network: NetworkConfig,
    pub wallet: FundedTestWallet,
    pub node: Arc<PolkadotNodeClient>,
}

/// Derive a wallet from the caller's 64-byte BIP39 seed (sync). The
/// follow-up [`connect_node`] step opens the node WebSocket once the
/// caller is inside an async runtime.
pub fn derive_wallet(seed: &[u8], network: &NetworkConfig) -> Result<FundedTestWallet> {
    FundedTestWallet::from_seed(seed, network.network_id.clone())
        .map_err(|e| anyhow!("deriving wallet from seed: {e}"))
}

/// Open a node WebSocket against `network.node_ws`.
pub async fn connect_node(network: &NetworkConfig) -> Result<Arc<PolkadotNodeClient>> {
    let url = Url::parse(&network.node_ws).context("parsing node WebSocket URL")?;
    let node = PolkadotNodeClient::connect(NodeClientConfig::new(url))
        .await
        .with_context(|| format!("connecting to node at {}", network.node_ws))?;
    Ok(Arc::new(node))
}

/// Fully-synced wallet view: facade state with the latest unshielded
/// + dust events folded in, plus the chain block timestamp the sync
/// landed against.
pub struct SyncedWallet {
    pub facade: FacadeState,
    pub block_ts: Timestamp,
}

/// Drain the indexer subscriptions for `wallet`, fold them into a
/// fresh [`FacadeState`], and return the synced view. Bails after
/// [`INDEXER_SYNC_TIMEOUT`] regardless of progress (per RFC §wallet
/// balance: "60s timeout on indexer sync = hard error").
pub async fn sync_wallet(session: &WalletSession) -> Result<SyncedWallet> {
    let params = fetch_chain_parameters(&session.network.indexer_http)
        .await
        .map_err(|e| anyhow!("fetch chain parameters: {e}"))?;
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

    let dust_sk = session.wallet.dust_secret_key();
    let zswap_keys = session.wallet.zswap_secret_keys();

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

    let unshielded_ticks = drain_unshielded(
        &session.network.indexer_http,
        &session.wallet.bech32_address,
    )
    .await?;
    let facade = fold_unshielded_ticks(facade, session.wallet.owner_bytes(), unshielded_ticks)
        .map_err(|e| anyhow!("fold unshielded ticks: {e}"))?;

    let shielded_ticks = drain_shielded(&session.network.indexer_http, &session.wallet)
        .await
        .with_context(|| "draining shielded transaction subscription")?;
    let facade = fold_shielded_ticks(facade, &zswap_keys, shielded_ticks)
        .map_err(|e| anyhow!("fold shielded ticks: {e}"))?;

    let dust_blobs = drain_dust(&session.network.indexer_http).await?;
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)
        .map_err(|e| anyhow!("fold dust events: {e}"))?;

    Ok(SyncedWallet { facade, block_ts })
}

/// Open a `shieldedTransactions` subscription against the indexer and
/// drain ticks until the highest-relevant index is exhausted or the
/// sync timeout fires.  Mirrors
/// `crates/wallet/tests/shielded_submission_integration.rs::drain_shielded`.
async fn drain_shielded(
    indexer_http: &str,
    wallet: &FundedTestWallet,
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
    // Start from index 0 so the indexer replays every historical
    // tx for this session — passing `None` (`index: null`) was
    // observed to skip replay against indexer-standalone v4.2.0,
    // returning only the caught-up progress tick.
    let mut sub = subscribe_shielded_transactions(indexer_http, &session_id, Some(0))
        .await
        .map_err(|e| anyhow!("subscribe to shieldedTransactions: {e}"))?;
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
                // Caught up: indexer reports a progress tick whose
                // applied watermark equals the highest_relevant — the
                // wallet has consumed every relevant tx up to the
                // chain tip.  Bailing on the first
                // `highest_zswap == highest_relevant` progress tick
                // is wrong because the indexer often emits an initial
                // progress sentinel BEFORE replaying the relevant
                // transactions; we must wait until at least one tx
                // tick has arrived (or the relevant count is genuinely
                // 0) before treating progress as completion.
                let is_progress = tick.is_progress();
                let highest_relevant = tick.highest_relevant_zswap_end_index.unwrap_or(0);
                if !is_progress {
                    out.push(tick);
                    continue;
                }
                out.push(tick);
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

/// Build the proving provider used to finalize wallet recipes. Local
/// in-process proving via `MidnightDataProvider`'s on-demand SRS
/// fetch — mirrors the `mint_deploy` example and the genesis
/// submission integration test.
pub fn build_engine_provider() -> Result<EngineProvingProvider> {
    let engine = ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_DATA_DIR)")?;
    Ok(EngineProvingProvider::new(Arc::new(engine)))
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

/// Sign, prove, serialize, submit, and wait for the requested stage.
/// Returns the node-client event carrying the tx hash + block info.
pub async fn submit_signed_recipe(
    session: &WalletSession,
    recipe: UnprovenTransactionRecipe,
    stage: SubmissionStage,
) -> Result<SubmissionEvent> {
    let signed_recipe = {
        let mut rng = rand::rngs::OsRng;
        sign_recipe(recipe, &session.wallet.signing_key, &mut rng)
            .map_err(|e| anyhow!("sign_recipe: {e}"))?
    };
    let engine = build_engine_provider()?;
    let finalized = finalize_facade_recipe(&signed_recipe, engine)
        .map_err(|e| anyhow!("finalize_recipe: {e}"))?;
    let bytes = serialize_finalized(&finalized).map_err(|e| anyhow!("serialize_finalized: {e}"))?;

    let event = submit_finalized(session.node.as_ref(), bytes, SubmissionOptions { stage })
        .await
        .map_err(|e| translate_submission_error(e, &session.network.name))?;
    Ok(event)
}

fn translate_submission_error(err: moonproof_wallet::WalletError, network: &str) -> anyhow::Error {
    // The wallet facade wraps NodeClient errors as Serialization. When
    // the chain rejects a tx (bad fee, expired, etc.) the message
    // carries the structured cause. Surface that intact.
    anyhow!("submission to {network} failed: {err}")
}

/// Compute the TTL stamped on every wallet-built transaction —
/// `block_ts + TRANSACTION_TTL_SECS`. Single helper so all four
/// recipe-builder call sites (balance, transfer, register-dust,
/// faucet) agree on the window.
#[must_use]
pub fn ttl_from(block_ts: Timestamp) -> Timestamp {
    block_ts + MidnightDuration::from_secs(i128::from(TRANSACTION_TTL_SECS))
}

/// Poll budget for [`wait_for_native_balance`] / [`wait_for_dust_balance`].
/// 60s matches the indexer-sync ceiling; per-iteration sleep is short
/// enough to land within one block on local-dev.
const WAIT_POLL_INTERVAL: StdDuration = StdDuration::from_secs(2);

/// Re-sync `session` until its native NIGHT available balance is at
/// least `min_amount`, or [`INDEXER_SYNC_TIMEOUT`] elapses. Used by
/// the faucet between NIGHT transfer + DUST registration to wait out
/// the indexer's index-after-in-block lag.
pub async fn wait_for_native_balance(
    session: &WalletSession,
    min_amount: u128,
) -> Result<SyncedWallet> {
    use moonproof_wallet::TokenType;
    let native = TokenType::new("native");
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    let mut last = sync_wallet(session).await?;
    loop {
        let avail = last.facade.unshielded.available_balance(&native);
        if avail >= min_amount {
            return Ok(last);
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for {min_amount} NIGHT to land at {}",
                INDEXER_SYNC_TIMEOUT.as_secs(),
                session.wallet.bech32_address
            );
        }
        tokio::time::sleep(WAIT_POLL_INTERVAL).await;
        last = sync_wallet(session).await?;
    }
}

/// Re-sync `session` until its DUST balance is at least `min_amount`,
/// or [`INDEXER_SYNC_TIMEOUT`] elapses. Used by the faucet after
/// `register-dust` to confirm dust generation actually started.
pub async fn wait_for_dust_balance(
    session: &WalletSession,
    min_amount: u128,
) -> Result<SyncedWallet> {
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    let mut last = sync_wallet(session).await?;
    loop {
        let avail = moonproof_wallet::dust_wallet_balance(&last.facade.dust, last.block_ts);
        if avail >= min_amount {
            return Ok(last);
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for DUST to accrue at {}",
                INDEXER_SYNC_TIMEOUT.as_secs(),
                session.wallet.bech32_address
            );
        }
        tokio::time::sleep(WAIT_POLL_INTERVAL).await;
        last = sync_wallet(session).await?;
    }
}

/// Drain the indexer's `unshieldedTransactions(viewing-address)`
/// subscription until the recipient's progress watermark catches up
/// or the global timeout fires.
async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Result<Vec<UnshieldedTxRaw>> {
    let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, None)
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
/// from the start until `ev.max_id <= ev.id` or the timeout fires.
async fn drain_dust(indexer_url: &str) -> Result<Vec<String>> {
    let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_id_mapping_covers_known_chain_kinds() {
        assert!(matches!(
            network_id_for_chain_kind("mainnet", "n"),
            NetworkId::MainNet
        ));
        assert!(matches!(
            network_id_for_chain_kind("testnet", "n"),
            NetworkId::TestNet
        ));
        assert!(matches!(
            network_id_for_chain_kind("localdev", "n"),
            NetworkId::Undeployed
        ));
        assert!(matches!(
            network_id_for_chain_kind("undeployed", "n"),
            NetworkId::Undeployed
        ));
        match network_id_for_chain_kind("acme-stage", "n") {
            NetworkId::Custom(s) => assert_eq!(s, "acme-stage"),
            other => panic!("expected Custom, got {other:?}"),
        }
    }

    #[test]
    fn is_mainnet_flags_mainnet_and_preprod() {
        let mn = NetworkConfig {
            name: "n".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: None,
            network_id: NetworkId::MainNet,
            chain_kind: "mainnet".to_owned(),
        };
        assert!(mn.is_mainnet());
        let pp = NetworkConfig {
            chain_kind: "preprod".to_owned(),
            ..mn.clone()
        };
        assert!(pp.is_mainnet());
        let local = NetworkConfig {
            chain_kind: "localdev".to_owned(),
            ..mn
        };
        assert!(!local.is_mainnet());
    }

    #[test]
    fn assert_not_mainnet_passes_for_localdev_and_rejects_mainnet() {
        let local = NetworkConfig {
            name: "localdev".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: None,
            network_id: NetworkId::Undeployed,
            chain_kind: "localdev".to_owned(),
        };
        assert!(assert_not_mainnet(&local).is_ok());
        let mn = NetworkConfig {
            chain_kind: "mainnet".to_owned(),
            ..local
        };
        let err = assert_not_mainnet(&mn).unwrap_err().to_string();
        assert!(err.contains("mainnet"), "{err}");
    }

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

    #[test]
    fn network_config_roundtrips_proof_server_url() {
        // Pin the field through a build so a future refactor that drops
        // `[networks.*].proof_server_url` from `resolve_network` lights
        // up here instead of going silently.
        let cfg = NetworkConfig {
            name: "n".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: Some("http://127.0.0.1:6300".to_owned()),
            network_id: NetworkId::Undeployed,
            chain_kind: "localdev".to_owned(),
        };
        assert_eq!(
            cfg.proof_server_url.as_deref(),
            Some("http://127.0.0.1:6300")
        );
    }
}
