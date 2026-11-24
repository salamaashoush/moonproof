//! Flutter-facing surface of the dApp connectivity bridge.
//!
//! Boots the axum loopback server in `crates/dapp-bridge`, mounts a
//! [`LiveDappSession`] that delegates to the active wallet
//! [`super::wallet::Session`], and exposes the approval pump as a
//! [`StreamSink<DappRequestEvent>`] the Dart side subscribes to.
//!
//! Lifecycle: the wallet calls [`dapp_bridge_start`] from
//! `main.dart` after the user unlocks. Lock / sign-out swap the
//! session inside the running server (no listener restart). The
//! Settings → "Connected dApps" tile reads / mutates the
//! permissions store via the `dapp_bridge_*_permissions_*` fns.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flutter_rust_bridge::frb;
use moonproof_dapp_bridge::approval::{DappRequest, DappResponse};
use moonproof_dapp_bridge::errors::RpcError;
use moonproof_dapp_bridge::permissions::PermissionStore;
use moonproof_dapp_bridge::server::{Bridge, BridgeConfig, BridgeHandle};
use moonproof_dapp_bridge::session::{DappSession, NoSession, SessionConfiguration};
use moonproof_dapp_bridge::ApprovalQueue;
use serde_json::{json, Value};
use tokio::sync::{Mutex, OnceCell};

use crate::frb_generated::StreamSink;
use moonproof_wallet::connector;
use moonproof_wallet::pending_tx::PendingTransactionsStorage as _;
use moonproof_wallet::TransactionHistoryStorage as _;

/// Singleton server state. Held inside a tokio Mutex so calls from
/// the main isolate serialize naturally — every Flutter frb call
/// already runs on the shared tokio runtime.
static STATE: OnceCell<Mutex<BridgeRuntime>> = OnceCell::const_new();

struct BridgeRuntime {
    bridge: Arc<Bridge>,
    handle: Option<BridgeHandle>,
    approvals: ApprovalQueue,
    permissions: PermissionStore,
}

async fn state() -> &'static Mutex<BridgeRuntime> {
    STATE
        .get_or_init(|| async {
            let permissions_path = default_data_dir().join("dapp-permissions.json");
            let permissions = PermissionStore::open(permissions_path)
                .await
                .expect("open dapp-permissions.json");
            let approvals = ApprovalQueue::with_timeout(Duration::from_secs(300));
            let session: Arc<dyn DappSession> = Arc::new(NoSession);
            let bridge = Arc::new(Bridge::new(session, approvals.clone(), permissions.clone()));
            Mutex::new(BridgeRuntime {
                bridge,
                handle: None,
                approvals,
                permissions,
            })
        })
        .await
}

fn default_data_dir() -> PathBuf {
    crate::api::data_dir::resolve(None).unwrap_or_else(|| PathBuf::from(".moonproof"))
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

/// Boot the loopback server (default port 6301) if it isn't already
/// running. Idempotent — subsequent calls are no-ops. Pass `None`
/// for `port` to use the default; pass `Some(0)` to bind an
/// ephemeral port (only useful in tests).
#[frb]
pub async fn dapp_bridge_start(port: Option<u16>) -> anyhow::Result<()> {
    let cell = state().await;
    let mut rt = cell.lock().await;
    if rt.handle.is_some() {
        return Ok(());
    }
    let cfg = BridgeConfig {
        bind_v4: Some(port.unwrap_or(6301)),
        bind_v6: Some(port.unwrap_or(6301)),
        approval_timeout_secs: 300,
    };
    rt.handle = Some(
        rt.bridge
            .serve(cfg)
            .await
            .map_err(|e| anyhow::anyhow!("dapp-bridge bind: {e}"))?,
    );
    Ok(())
}

/// Stop the server. Idempotent.
#[frb]
pub async fn dapp_bridge_stop() -> anyhow::Result<()> {
    let cell = state().await;
    let mut rt = cell.lock().await;
    if let Some(h) = rt.handle.take() {
        h.shutdown();
    }
    Ok(())
}

/// Mount `session` as the live wallet behind the bridge. Called on
/// every successful unlock + every network switch.
///
/// Takes the session **by reference** and clones its inner `Arc` for
/// storage. Taking it by value would make frb dispose the caller's
/// Dart handle — the very one held in `activeSessionProvider` — so
/// every later session call (sync, network switch, lock) would throw
/// `DroppableDisposedException`. Use [`dapp_bridge_clear_session`] to
/// unmount on lock / sign-out.
#[frb]
pub async fn dapp_bridge_set_session(session: &super::wallet::Session) {
    let cell = state().await;
    let rt = cell.lock().await;
    let cloned = super::wallet::Session {
        inner: session.inner.clone(),
        submit_lock: session.submit_lock.clone(),
    };
    let imp: Arc<dyn DappSession> = Arc::new(LiveDappSession {
        inner: Arc::new(cloned),
    });
    rt.bridge.set_session(imp).await;
}

/// Unmount the live session from the bridge — incoming dApp requests
/// then get `NoSession`'s `WALLET_LOCKED` error. Called on lock /
/// sign-out. Separate from [`dapp_bridge_set_session`] so the mount
/// path never has to pass an owned (consumed) opaque.
#[frb]
pub async fn dapp_bridge_clear_session() {
    let cell = state().await;
    let rt = cell.lock().await;
    rt.bridge.set_session(Arc::new(NoSession)).await;
}

// ---------------------------------------------------------------------------
// Approval pump
// ---------------------------------------------------------------------------

/// Mirror of [`DappRequest`] flattened for frb codegen. Same field
/// names so the Dart side reads them directly without an adapter.
#[derive(Debug, Clone)]
pub struct DappRequestEvent {
    pub pending_id: String,
    pub origin: String,
    /// Method name, lowerCamelCase as on the wire (e.g.
    /// `"makeTransfer"`).
    pub method: String,
    /// JSON-encoded params payload. Dart decodes via `jsonDecode`.
    pub params_json: String,
    pub received_at: String,
}

impl From<DappRequest> for DappRequestEvent {
    fn from(r: DappRequest) -> Self {
        let method = serde_json::to_string(&r.method).unwrap_or_default();
        let method = method.trim_matches('"').to_owned();
        Self {
            pending_id: r.pending_id,
            origin: r.origin,
            method,
            params_json: r.params.to_string(),
            received_at: r.received_at,
        }
    }
}

/// Subscribe to incoming approval requests. Long-running stream —
/// the Dart side keeps it open for the lifetime of the unlocked
/// session and drives the ApprovalView modal off each frame.
#[frb]
pub async fn dapp_bridge_subscribe(sink: StreamSink<DappRequestEvent>) -> anyhow::Result<()> {
    let cell = state().await;
    let approvals = cell.lock().await.approvals.clone();
    let mut rx = approvals.subscribe();
    while let Ok(req) = rx.recv().await {
        if sink.add(DappRequestEvent::from(req)).is_err() {
            break;
        }
    }
    Ok(())
}

/// Resolve the pending request with Approve. `params_json` carries
/// the (possibly user-edited) parameters the bridge should hand to
/// the session method. Pass the same JSON string that came in via
/// `DappRequestEvent.params_json` to approve unchanged.
#[frb]
pub async fn dapp_bridge_resolve(pending_id: String, params_json: String) -> anyhow::Result<()> {
    let cell = state().await;
    let approvals = cell.lock().await.approvals.clone();
    let params: Value = serde_json::from_str(&params_json)
        .map_err(|e| anyhow::anyhow!("params_json must be valid JSON: {e}"))?;
    approvals
        .resolve(&pending_id, DappResponse::Approve { params })
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Resolve with Reject. `reason` is shown to the dApp as
/// `error.data.reason`.
#[frb]
pub async fn dapp_bridge_reject(pending_id: String, reason: Option<String>) -> anyhow::Result<()> {
    let cell = state().await;
    let approvals = cell.lock().await.approvals.clone();
    approvals
        .reject(&pending_id, reason)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

// ---------------------------------------------------------------------------
// Permissions surface (Settings → Connected dApps)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DappPermissionEntry {
    pub origin: String,
    pub network_id: String,
    pub connected_at_iso: String,
    pub allowed_methods: Vec<String>,
}

#[frb]
pub async fn dapp_bridge_list_permissions() -> Vec<DappPermissionEntry> {
    let cell = state().await;
    let perms = cell.lock().await.permissions.clone();
    perms
        .list()
        .await
        .into_iter()
        .map(|(origin, p)| DappPermissionEntry {
            origin,
            network_id: p.network_id,
            connected_at_iso: p.connected_at,
            allowed_methods: p.allowed.into_iter().collect(),
        })
        .collect()
}

#[frb]
pub async fn dapp_bridge_revoke_origin(origin: String) -> anyhow::Result<()> {
    let cell = state().await;
    let perms = cell.lock().await.permissions.clone();
    perms
        .revoke_origin(&origin)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

// ---------------------------------------------------------------------------
// Deep-link transport
// ---------------------------------------------------------------------------
//
// URL form (per ADR-0002):
//
//   moonproof://rpc?
//     v=1&
//     id=<request-id>&
//     method=<methodName>&
//     params=<base64url(json)>&
//     origin=<rdns or url>&
//     callback=<base64url(callback-url)>
//
// Reply: the wallet opens
//
//   <callback>?id=<id>&result=<base64url(json)>
//   <callback>?id=<id>&error=<base64url(json)>
//
// Both directions encode JSON as base64url (RFC 4648 §5).

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine as _;

/// Outcome of [`dapp_handle_deep_link`]. The wallet caller (the
/// Flutter app's `app_links` listener) launches `callback_url` so
/// the dApp resumes. `pending_id` lets the UI correlate the modal
/// with the in-flight request — set when approval is needed,
/// `None` when the request resolved synchronously (read-only +
/// already-allowed).
#[derive(Debug, Clone)]
pub struct DeepLinkOutcome {
    /// URL to open so the dApp gets its result. Empty string means
    /// the dApp didn't supply a `callback` param (fire-and-forget
    /// deep link); the caller can ignore it.
    pub callback_url: String,
    pub pending_id: Option<String>,
}

/// Parse + dispatch an incoming `moonproof://...` URL. Reuses the
/// same approval pump + permission store as the loopback transport
/// so the user sees one consistent modal regardless of where the
/// request came from.
///
/// Returns [`DeepLinkOutcome`] whose `callback_url` the Flutter side
/// should launch (typically via `url_launcher`). Returns an error
/// only for malformed URLs — wallet-side errors flow back through
/// `callback_url` so the dApp always gets a structured reply.
#[frb]
pub async fn dapp_handle_deep_link(url: String) -> anyhow::Result<DeepLinkOutcome> {
    let parsed = parse_deep_link(&url)
        .map_err(|e| anyhow::anyhow!("malformed deep link: {e}"))?;

    let cell = state().await;
    let rt = cell.lock().await;
    let bridge = rt.bridge.clone();
    let approvals = rt.approvals.clone();
    let permissions = rt.permissions.clone();
    drop(rt);

    let id = parsed.id.clone();
    let method = parsed.method;
    let origin = parsed.origin.clone();
    let params = parsed.params.clone();
    let callback = parsed.callback.clone();

    // Permission gate (mirrors the loopback dispatch path).
    let verdict = permissions.check(&origin, method).await;

    let mut pending_id_for_ui = None;

    let result_value: Result<Value, RpcError> = match verdict {
        moonproof_dapp_bridge::permissions::PermissionVerdict::NotConnected => {
            Err(RpcError::origin_not_connected(&origin))
        }
        moonproof_dapp_bridge::permissions::PermissionVerdict::Allowed => {
            invoke_method_via_bridge(&bridge, &origin, method, params).await
        }
        moonproof_dapp_bridge::permissions::PermissionVerdict::NeedsConfirmation => {
            // Reuse the approval queue so the deep-link path shows
            // the same modal as loopback. We can't surface
            // `pending_id` until the queue mints it — peek the
            // broadcast to grab it (best-effort).
            let response = approvals
                .enqueue(origin.clone(), method, params)
                .await;
            match response {
                Err(err) => Err(err),
                Ok(DappResponse::Reject { reason }) => {
                    let mut err = RpcError::user_rejected();
                    if let Some(reason) = reason {
                        err = err.with_data(json!({ "reason": reason }));
                    }
                    Err(err)
                }
                Ok(DappResponse::Approve { params }) => {
                    // Persist if this was a connect or read-only allow.
                    use moonproof_dapp_bridge::rpc::Method;
                    if method == Method::Connect
                        || (!method.is_public() && !method.requires_per_call_approval())
                    {
                        let network_id = params
                            .get("networkId")
                            .and_then(|v| v.as_str())
                            .unwrap_or("undeployed");
                        let _ = permissions.allow(&origin, method, network_id).await;
                    }
                    invoke_method_via_bridge(&bridge, &origin, method, params).await
                }
            }
        }
    };

    let callback_url = match callback {
        None => String::new(),
        Some(base) => {
            let mut url = url::Url::parse(&base)
                .map_err(|e| anyhow::anyhow!("invalid callback URL: {e}"))?;
            url.query_pairs_mut().append_pair("id", &id);
            match result_value {
                Ok(value) => {
                    let payload = B64URL.encode(value.to_string().as_bytes());
                    url.query_pairs_mut().append_pair("result", &payload);
                }
                Err(err) => {
                    let payload = B64URL.encode(
                        serde_json::to_vec(&err).unwrap_or_default(),
                    );
                    url.query_pairs_mut().append_pair("error", &payload);
                }
            }
            // pending_id_for_ui is None for the resolve-immediately
            // paths above; unused right now but kept for future
            // multi-step flows.
            let _ = &mut pending_id_for_ui;
            url.to_string()
        }
    };

    Ok(DeepLinkOutcome {
        callback_url,
        pending_id: pending_id_for_ui,
    })
}

/// Internal — parsed deep link payload.
#[derive(Debug)]
struct ParsedDeepLink {
    id: String,
    method: moonproof_dapp_bridge::rpc::Method,
    params: Value,
    origin: String,
    callback: Option<String>,
}

fn parse_deep_link(input: &str) -> Result<ParsedDeepLink, String> {
    let url = url::Url::parse(input).map_err(|e| format!("parse url: {e}"))?;
    if url.scheme() != "moonproof" {
        return Err(format!("expected scheme `moonproof`, got `{}`", url.scheme()));
    }
    if url.host_str() != Some("rpc") {
        return Err(format!(
            "expected host `rpc`, got `{}`",
            url.host_str().unwrap_or("")
        ));
    }
    let mut id = None;
    let mut method_str = None;
    let mut params_b64 = None;
    let mut origin = None;
    let mut callback_b64 = None;
    let mut version = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "v" => version = Some(v.into_owned()),
            "id" => id = Some(v.into_owned()),
            "method" => method_str = Some(v.into_owned()),
            "params" => params_b64 = Some(v.into_owned()),
            "origin" => origin = Some(v.into_owned()),
            "callback" => callback_b64 = Some(v.into_owned()),
            _ => {}
        }
    }
    if version.as_deref() != Some("1") {
        return Err(format!(
            "unsupported version `{}`; expected `1`",
            version.unwrap_or_default()
        ));
    }
    let id = id.ok_or("missing `id`")?;
    let method_str = method_str.ok_or("missing `method`")?;
    let origin = origin.ok_or("missing `origin`")?;
    let method: moonproof_dapp_bridge::rpc::Method =
        serde_json::from_str(&format!("\"{method_str}\""))
            .map_err(|e| format!("unknown method `{method_str}`: {e}"))?;
    let params: Value = match params_b64 {
        None => Value::Object(Default::default()),
        Some(s) => {
            let bytes = B64URL.decode(s.as_bytes()).map_err(|e| format!("params b64: {e}"))?;
            serde_json::from_slice(&bytes).map_err(|e| format!("params json: {e}"))?
        }
    };
    let callback = match callback_b64 {
        None => None,
        Some(s) => {
            let bytes = B64URL.decode(s.as_bytes()).map_err(|e| format!("callback b64: {e}"))?;
            Some(String::from_utf8(bytes).map_err(|e| format!("callback utf8: {e}"))?)
        }
    };
    Ok(ParsedDeepLink { id, method, params, origin, callback })
}

async fn invoke_method_via_bridge(
    bridge: &Arc<Bridge>,
    origin: &str,
    method: moonproof_dapp_bridge::rpc::Method,
    params: Value,
) -> Result<Value, RpcError> {
    use moonproof_dapp_bridge::rpc::Method;
    // The Bridge owns the active session pointer; clone the
    // session-trait Arc out and call directly.
    let session = bridge.session_handle().await;
    match method {
        Method::Connect => {
            let cfg = session.configuration().await?;
            Ok(json!({
                "apiVersion": env!("CARGO_PKG_VERSION"),
                "networkId": cfg.network_id,
            }))
        }
        Method::GetConnectionStatus => match session.configuration().await {
            Ok(cfg) => Ok(json!({"status":"connected","networkId": cfg.network_id})),
            Err(_) => Ok(json!({"status":"disconnected"})),
        },
        Method::GetConfiguration => session
            .configuration()
            .await
            .map(|cfg| serde_json::to_value(cfg).unwrap_or(Value::Null)),
        Method::GetShieldedBalances => session.shielded_balances().await,
        Method::GetUnshieldedBalances => session.unshielded_balances().await,
        Method::GetDustBalance => session.dust_balance().await,
        Method::GetShieldedAddresses => session.shielded_addresses().await,
        Method::GetUnshieldedAddress => session.unshielded_address().await,
        Method::GetDustAddress => session.dust_address().await,
        Method::GetTxHistory => {
            let page = params.get("pageNumber").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let page_size = params.get("pageSize").and_then(|v| v.as_u64()).unwrap_or(50) as u32;
            session.tx_history(page, page_size).await
        }
        Method::MakeTransfer => session.make_transfer(params).await,
        Method::MakeIntent => session.make_intent(params).await,
        Method::BalanceUnsealedTransaction => session.balance_unsealed(params).await,
        Method::BalanceSealedTransaction => session.balance_sealed(params).await,
        Method::SignData => session.sign_data(params).await,
        Method::SubmitTransaction => session.submit_transaction(params).await,
        Method::GetProvingProvider => session.proving_provider(params).await,
        Method::ProvingProviderProve => session.proving_provider_prove(params).await,
        Method::ProvingProviderCheck => session.proving_provider_check(params).await,
        Method::HintUsage => bridge.hint_usage(origin, params).await,
    }
}

#[cfg(test)]
mod deep_link_tests {
    use super::*;

    #[test]
    fn parses_a_well_formed_link() {
        let params = B64URL.encode(b"{}");
        let cb = B64URL.encode(b"https://x.test/cb");
        let url = format!(
            "moonproof://rpc?v=1&id=req-1&method=getUnshieldedAddress&origin=https%3A%2F%2Fx.test&params={params}&callback={cb}"
        );
        let parsed = parse_deep_link(&url).expect("parse ok");
        assert_eq!(parsed.id, "req-1");
        assert_eq!(parsed.origin, "https://x.test");
        assert_eq!(parsed.callback.as_deref(), Some("https://x.test/cb"));
    }

    #[test]
    fn rejects_wrong_scheme() {
        let err = parse_deep_link("https://rpc?v=1&id=1&method=connect&origin=x").unwrap_err();
        assert!(err.contains("scheme"));
    }

    #[test]
    fn rejects_wrong_version() {
        let err = parse_deep_link("moonproof://rpc?v=2&id=1&method=connect&origin=x").unwrap_err();
        assert!(err.contains("version"));
    }
}

// ---------------------------------------------------------------------------
// Live session adapter
// ---------------------------------------------------------------------------

/// Bridge `DappSession` impl backed by the active wallet. The 4.1 wire
/// shapes are decoded by [`connector`]; this adapter reads the session
/// and builds, proves and books transactions.
struct LiveDappSession {
    inner: Arc<super::wallet::Session>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PayFeesOption {
    pay_fees: Option<bool>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MakeTransferParams {
    desired_outputs: Vec<connector::DesiredOutput>,
    options: Option<PayFeesOption>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MakeIntentParams {
    desired_inputs: Vec<connector::DesiredInput>,
    desired_outputs: Vec<connector::DesiredOutput>,
    options: connector::MakeIntentOptions,
}

#[derive(serde::Deserialize)]
struct BalanceParams {
    tx: String,
    options: Option<PayFeesOption>,
}

#[derive(serde::Deserialize)]
struct SignDataParams {
    data: String,
    options: connector::SignDataOptions,
}

fn decode<T: serde::de::DeserializeOwned>(method: &str, params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params)
        .map_err(|e| RpcError::invalid_params(format!("{method} params: {e}")))
}

/// A request the wallet cannot act on as given: a malformed amount,
/// token type or recipient.
fn request_error(method: &str, e: &moonproof_wallet::WalletError) -> RpcError {
    RpcError::invalid_params(format!("{method}: {e}"))
}

fn hex_bytes(method: &str, tx: &str) -> Result<Vec<u8>, RpcError> {
    hex::decode(tx.strip_prefix("0x").unwrap_or(tx))
        .map_err(|e| RpcError::invalid_params(format!("{method}: tx is not hex: {e}")))
}

fn amounts(map: std::collections::BTreeMap<String, u128>) -> Value {
    Value::Object(
        map.into_iter()
            .map(|(token, amount)| (token, Value::String(amount.to_string())))
            .collect(),
    )
}

#[async_trait]
impl DappSession for LiveDappSession {
    async fn configuration(&self) -> Result<SessionConfiguration, RpcError> {
        let state = self.inner.inner.read().await;
        Ok(SessionConfiguration {
            indexer_uri: state.network.indexer_http.clone(),
            // Indexer WebSocket isn't tracked separately — derive
            // from HTTP. dApps use this for subscription endpoints.
            indexer_ws_uri: state
                .network
                .indexer_http
                .replace("http://", "ws://")
                .replace("https://", "wss://"),
            substrate_node_uri: state.network.node_ws.clone(),
            network_id: state.network.network_id.to_string(),
        })
    }

    async fn unshielded_address(&self) -> Result<Value, RpcError> {
        let addrs = super::wallet::session_addresses(self.inner.as_ref()).await;
        Ok(json!({ "unshieldedAddress": addrs.night_bech32 }))
    }

    async fn shielded_addresses(&self) -> Result<Value, RpcError> {
        let addrs = super::wallet::session_addresses(self.inner.as_ref()).await;
        Ok(json!({
            "shieldedAddress": addrs.shielded_bech32,
            "shieldedCoinPublicKey": addrs.coin_pk_hex,
            "shieldedEncryptionPublicKey": addrs.enc_pk_hex,
        }))
    }

    async fn dust_address(&self) -> Result<Value, RpcError> {
        let addrs = super::wallet::session_addresses(self.inner.as_ref()).await;
        Ok(json!({ "dustAddress": addrs.dust_bech32 }))
    }

    async fn shielded_balances(&self) -> Result<Value, RpcError> {
        let Some((facade, _)) = self.inner.last_sync_clone().await else {
            return Ok(json!({}));
        };
        let zswap = self.inner.zswap_keys().await;
        Ok(amounts(connector::shielded_balances(&facade, &zswap)))
    }

    async fn unshielded_balances(&self) -> Result<Value, RpcError> {
        let Some((facade, _)) = self.inner.last_sync_clone().await else {
            return Ok(json!({}));
        };
        connector::unshielded_balances(&facade)
            .map(amounts)
            .map_err(|e| wallet_rpc_error("getUnshieldedBalances", &e))
    }

    async fn dust_balance(&self) -> Result<Value, RpcError> {
        let Some((facade, block_ts)) = self.inner.last_sync_clone().await else {
            return Ok(json!({ "cap": "0", "balance": "0" }));
        };
        let dust = connector::dust_balance(
            &facade,
            moonproof_ledger::base_crypto::time::Timestamp::from_secs(block_ts),
        );
        Ok(json!({ "cap": dust.cap.to_string(), "balance": dust.balance.to_string() }))
    }

    async fn tx_history(&self, page: u32, page_size: u32) -> Result<Value, RpcError> {
        let Some(stores) = self.inner.activity_stores_clone().await else {
            return Ok(json!([]));
        };
        let pending = stores
            .pending
            .get_all()
            .await
            .map_err(|e| RpcError::internal(format!("read pending transactions: {e}")))?;
        let history = stores
            .history
            .get_all()
            .await
            .map_err(|e| RpcError::internal(format!("read tx history: {e}")))?;
        serde_json::to_value(connector::history_page(&pending, &history, page, page_size))
            .map_err(|e| RpcError::internal(format!("encode tx history: {e}")))
    }

    async fn make_transfer(&self, params: Value) -> Result<Value, RpcError> {
        let request: MakeTransferParams = decode("makeTransfer", params)?;
        if request.desired_outputs.is_empty() {
            return Err(RpcError::invalid_params(
                "makeTransfer needs a desired output",
            ));
        }
        let network = self.inner.inner.read().await.network.network_id.clone();
        let outputs = connector::transfer_outputs(&request.desired_outputs, &network)
            .map_err(|e| request_error("makeTransfer", &e))?;
        let pay_fees = request.options.and_then(|o| o.pay_fees).unwrap_or(true);
        let bytes = build_transfer_bytes(self.inner.as_ref(), &outputs, pay_fees)
            .await
            .map_err(|e| anyhow_rpc_error("makeTransfer", &e))?;
        Ok(json!({ "tx": hex::encode(bytes) }))
    }

    async fn make_intent(&self, params: Value) -> Result<Value, RpcError> {
        let request: MakeIntentParams = decode("makeIntent", params)?;
        let network = self.inner.inner.read().await.network.network_id.clone();
        let inputs = connector::swap_inputs(&request.desired_inputs)
            .map_err(|e| request_error("makeIntent", &e))?;
        let outputs = connector::transfer_outputs(&request.desired_outputs, &network)
            .map_err(|e| request_error("makeIntent", &e))?;
        if inputs.shielded.is_empty() && inputs.unshielded.is_empty() && outputs.is_empty() {
            return Err(RpcError::invalid_params(
                "makeIntent needs a desired input or output",
            ));
        }
        let segment = request.options.intent_id.resolve(&mut rand::rngs::OsRng);
        let bytes = build_intent_bytes(
            self.inner.as_ref(),
            &inputs,
            &outputs,
            request.options.pay_fees,
            segment,
        )
        .await
        .map_err(|e| anyhow_rpc_error("makeIntent", &e))?;
        Ok(json!({ "tx": hex::encode(bytes) }))
    }

    async fn balance_unsealed(&self, params: Value) -> Result<Value, RpcError> {
        let request: BalanceParams = decode("balanceUnsealedTransaction", params)?;
        let pay_fees = request.options.and_then(|o| o.pay_fees).unwrap_or(true);
        let bytes = hex_bytes("balanceUnsealedTransaction", &request.tx)?;
        balance_unsealed_bytes(self.inner.as_ref(), &bytes, pay_fees)
            .await
            .map(|tx| json!({ "tx": hex::encode(tx) }))
    }

    async fn balance_sealed(&self, params: Value) -> Result<Value, RpcError> {
        let request: BalanceParams = decode("balanceSealedTransaction", params)?;
        let pay_fees = request.options.and_then(|o| o.pay_fees).unwrap_or(true);
        let bytes = hex_bytes("balanceSealedTransaction", &request.tx)?;
        balance_sealed_bytes(self.inner.as_ref(), &bytes, pay_fees)
            .await
            .map(|tx| json!({ "tx": hex::encode(tx) }))
    }

    async fn sign_data(&self, params: Value) -> Result<Value, RpcError> {
        let request: SignDataParams = decode("signData", params)?;
        let signing_key = self.inner.signing_key().await;
        let out = connector::sign_data(&signing_key, &request.data, &request.options)
            .map_err(|e| request_error("signData", &e))?;
        Ok(json!({
            "data": out.data_hex,
            "signature": out.signature_hex,
            "verifyingKey": out.verifying_key_hex,
            "scheme": out.scheme,
        }))
    }

    async fn submit_transaction(&self, params: Value) -> Result<Value, RpcError> {
        let tx_hex = params
            .get("tx")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("tx is required"))?;
        let bytes = hex_bytes("submitTransaction", tx_hex)?;
        let node = self
            .inner
            .node_client()
            .await
            .ok_or_else(|| RpcError::internal("session is offline; reconnect first"))?;
        let tx = moonproof_ledger::serialize::tagged_deserialize::<
            moonproof_wallet::FinalizedTransaction,
        >(bytes.as_slice())
        .ok();
        let mut watch =
            moonproof_wallet::SubmissionWatch::submit(node.as_ref(), bytes.clone()).await;
        let submitted = watch
            .wait_for(moonproof_node_client::event::SubmissionStage::Submitted)
            .await;
        if watch.settled() == Some(moonproof_wallet::SubmissionEnd::Excluded) {
            self.inner.release(&bytes).await;
        } else if let Some(tx) = tx {
            let recorded = match &submitted {
                Ok(event) => self.record_submission(event, &bytes, &tx).await,
                Err(_) => None,
            };
            self.inner.follow(tx, watch, recorded).await;
        }
        submitted.map_err(|e| RpcError::internal(e.to_string()))?;
        Ok(Value::Null)
    }

    async fn proving_provider(&self, _params: Value) -> Result<Value, RpcError> {
        // The dApp's `keyMaterialProvider` is a JS callback the bridge
        // cannot call back into, so the handle stands for the wallet's
        // prover and each `prove` / `check` carries the key material
        // inline (see `proving_provider_prove`). Built-in zswap and dust
        // keys resolve without it.
        Ok(json!({ "handleId": "moonproof-wallet-prover" }))
    }

    async fn proving_provider_prove(&self, params: Value) -> Result<Value, RpcError> {
        let preimage_b64 = params
            .get("preimage")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("preimage (base64) required"))?;
        let preimage_bytes = base64::engine::general_purpose::STANDARD
            .decode(preimage_b64)
            .map_err(|e| RpcError::invalid_params(format!("preimage base64: {e}")))?;
        // dApp-supplied keys (KeyMaterialProvider over IPC). When
        // present, bypass the BuiltinResolver path so user-defined
        // contract circuits work. Schema:
        //   { proverKey: <b64>, verifierKey: <b64>, zkir: <b64> }
        let key_material = decode_optional_proving_key_material(&params)?;
        let binding_input = decode_optional_fr_le_hex(&params)?;

        let engine = std::sync::Arc::new(
            moonproof_prover::ProverEngine::from_env()
                .map_err(|e| RpcError::internal(format!("init prover: {e}")))?,
        );
        let proof_bytes = engine
            .prove_with_optional_keys(&preimage_bytes, key_material, binding_input)
            .await
            .map_err(|e| RpcError::internal(format!("prove: {e}")))?;
        Ok(json!({
            "proof": base64::engine::general_purpose::STANDARD.encode(&proof_bytes),
        }))
    }

    async fn proving_provider_check(&self, params: Value) -> Result<Value, RpcError> {
        let preimage_b64 = params
            .get("preimage")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("preimage (base64) required"))?;
        let preimage_bytes = base64::engine::general_purpose::STANDARD
            .decode(preimage_b64)
            .map_err(|e| RpcError::invalid_params(format!("preimage base64: {e}")))?;
        let key_material = decode_optional_proving_key_material(&params)?;
        let engine = moonproof_prover::ProverEngine::from_env()
            .map_err(|e| RpcError::internal(format!("init prover: {e}")))?;
        let inputs = engine
            .check_with_optional_keys(&preimage_bytes, key_material)
            .await
            .map_err(|e| RpcError::internal(format!("check: {e}")))?;
        let arr: Vec<Value> = inputs
            .into_iter()
            .map(|opt| match opt {
                Some(s) => Value::String(s),
                None => Value::Null,
            })
            .collect();
        Ok(Value::Array(arr))
    }
}

impl LiveDappSession {
    /// Record a transaction a dApp submitted in the activity stores, so
    /// it shows in the wallet's history and `getTxHistory`.
    async fn record_submission(
        &self,
        event: &moonproof_node_client::SubmissionEvent,
        bytes: &[u8],
        tx: &moonproof_wallet::FinalizedTransaction,
    ) -> Option<super::wallet::RecordedSubmission> {
        let (own, network) = {
            let state = self.inner.inner.read().await;
            (state.wallet.owner_bytes(), state.network.network_id.clone())
        };
        let version = match self.inner.protocol_version().await {
            Ok(version) => version,
            Err(e) => {
                tracing::warn!(error = %e, "no protocol version for a dApp submission; not recorded");
                return None;
            }
        };
        let send = super::wallet::NativeSend::of(tx, own, &network);
        self.inner
            .record(event, bytes, send.as_ref(), version)
            .await
    }
}

fn decode_optional_proving_key_material(
    params: &Value,
) -> Result<Option<moonproof_ledger::transient_crypto::proofs::ProvingKeyMaterial>, RpcError> {
    use base64::engine::general_purpose::STANDARD as B64;
    let pk = params.get("proverKey").and_then(|v| v.as_str());
    let vk = params.get("verifierKey").and_then(|v| v.as_str());
    let ir = params.get("zkir").and_then(|v| v.as_str());
    match (pk, vk, ir) {
        (None, None, None) => Ok(None),
        (Some(pk), Some(vk), Some(ir)) => {
            let pk_bytes = B64
                .decode(pk)
                .map_err(|e| RpcError::invalid_params(format!("proverKey base64: {e}")))?;
            let vk_bytes = B64
                .decode(vk)
                .map_err(|e| RpcError::invalid_params(format!("verifierKey base64: {e}")))?;
            let ir_bytes = B64
                .decode(ir)
                .map_err(|e| RpcError::invalid_params(format!("zkir base64: {e}")))?;
            Ok(Some(moonproof_ledger::transient_crypto::proofs::ProvingKeyMaterial {
                prover_key: pk_bytes,
                verifier_key: vk_bytes,
                ir_source: ir_bytes,
            }))
        }
        _ => Err(RpcError::invalid_params(
            "if any of `proverKey` / `verifierKey` / `zkir` is supplied, all three are required",
        )),
    }
}

fn decode_optional_fr_le_hex(
    params: &Value,
) -> Result<Option<moonproof_ledger::transient_crypto::curve::Fr>, RpcError> {
    let hex_s = params
        .get("overwriteBindingInput")
        .and_then(|v| v.as_str());
    let Some(hex_s) = hex_s else {
        return Ok(None);
    };
    let raw = hex::decode(hex_s.strip_prefix("0x").unwrap_or(hex_s))
        .map_err(|e| RpcError::invalid_params(format!("overwriteBindingInput hex: {e}")))?;
    moonproof_ledger::transient_crypto::curve::Fr::from_le_bytes(&raw)
        .map(Some)
        .ok_or_else(|| {
            RpcError::invalid_params(
                "overwriteBindingInput must be a valid 32-byte LE Fr scalar (hex)",
            )
        })
}


/// `balanceUnsealedTransaction`: seal a proven, unbound transaction
/// (`Transaction<SignatureEnabled, Proof, PreBinding>`) into one ready
/// for submission, merging in a proven Dust leg that pays its fee when
/// `pay_fees` is set.
async fn balance_unsealed_bytes(
    session: &super::wallet::Session,
    bytes: &[u8],
    pay_fees: bool,
) -> Result<Vec<u8>, RpcError> {
    use moonproof_wallet::session::{build_engine_provider, ttl_from, ProvingBackend};
    use moonproof_wallet::{
        balance_unbound_transaction, serialize_finalized, FinalizedTransactionRecipe,
        ProvenTransaction,
    };

    let base: ProvenTransaction =
        moonproof_ledger::serialize::tagged_deserialize(bytes).map_err(|e| {
            RpcError::invalid_params(format!(
                "balanceUnsealedTransaction: not an unsealed tx: {e}"
            ))
        })?;
    let serialize = |transaction| {
        serialize_finalized(&FinalizedTransactionRecipe { transaction })
            .map_err(|e| RpcError::internal(format!("serialize balanced tx: {e}")))
    };
    if !pay_fees {
        return serialize(base.seal(rand::rngs::OsRng));
    }

    let backend = session.proving_backend().await;
    let (_spend_guard, facade) = session
        .begin_spend()
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?;
    let (dust_sk, network) = {
        let state = session.inner.read().await;
        (
            state.wallet.dust_secret_key(),
            state.network.network_id.as_str().to_owned(),
        )
    };
    let now = facade.chain_tip_ts();
    let balanced = match backend {
        ProvingBackend::InProcess => {
            let prover = build_engine_provider().map_err(|e| RpcError::internal(e.to_string()))?;
            balance_unbound_transaction(
                facade,
                base,
                &dust_sk,
                now,
                ttl_from(now),
                &network,
                prover,
            )
            .await
        }
        ProvingBackend::HttpServer { base_url } => {
            let prover = moonproof_prover::HttpProvingProvider::new(base_url);
            balance_unbound_transaction(
                facade,
                base,
                &dust_sk,
                now,
                ttl_from(now),
                &network,
                prover,
            )
            .await
        }
    };
    let (booked, finalized) =
        balanced.map_err(|e| wallet_rpc_error("balanceUnsealedTransaction", &e))?;
    let out = serialize(finalized)?;
    session.book(booked).await;
    Ok(out)
}

/// `balanceSealedTransaction`: merge a proven, sealed Dust leg that pays
/// the fee of a sealed transaction into it when `pay_fees` is set. The
/// result is ready for submission.
async fn balance_sealed_bytes(
    session: &super::wallet::Session,
    bytes: &[u8],
    pay_fees: bool,
) -> Result<Vec<u8>, RpcError> {
    use moonproof_wallet::session::{finalize_with_backend, ttl_from};
    use moonproof_wallet::{
        build_dust_balancing_tx, serialize_finalized, FeeContext, FinalizedTransaction,
        FinalizedTransactionRecipe, UnprovenTransactionRecipe,
    };

    let original: FinalizedTransaction = moonproof_ledger::serialize::tagged_deserialize(bytes)
        .map_err(|e| {
            RpcError::invalid_params(format!("balanceSealedTransaction: not a sealed tx: {e}"))
        })?;
    if !pay_fees {
        return Ok(bytes.to_vec());
    }

    let backend = session.proving_backend().await;
    let (_spend_guard, facade) = session
        .begin_spend()
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?;
    let (dust_sk, network) = {
        let state = session.inner.read().await;
        (
            state.wallet.dust_secret_key(),
            state.network.network_id.as_str().to_owned(),
        )
    };
    let now = facade.chain_tip_ts();
    let (booked_dust, leg) = build_dust_balancing_tx(
        &mut rand::rngs::OsRng,
        facade.dust.clone(),
        &dust_sk,
        &original,
        &FeeContext {
            current_time: now,
            ttl: ttl_from(now),
            network_id: &network,
            ledger_parameters: facade.ledger_parameters(),
        },
    )
    .map_err(|e| wallet_rpc_error("balanceSealedTransaction", &e))?;
    let balanced = match leg {
        None => original,
        Some(leg) => {
            let leg =
                finalize_with_backend(UnprovenTransactionRecipe { transaction: leg }, &backend)
                    .await
                    .map_err(|e| RpcError::internal(format!("prove the fee leg: {e:#}")))?;
            original
                .merge(&leg.transaction)
                .map_err(|e| RpcError::internal(format!("merge the fee leg: {e:?}")))?
        }
    };
    let out = serialize_finalized(&FinalizedTransactionRecipe {
        transaction: balanced,
    })
    .map_err(|e| RpcError::internal(format!("serialize balanced tx: {e}")))?;
    session.book(facade.with_dust(booked_dust)).await;
    Ok(out)
}

/// Sign `recipe`, prove it through the session's proving backend, and
/// book `booked`. Call with the guard from `begin_spend` held.
async fn prove_and_book(
    session: &super::wallet::Session,
    recipe: moonproof_wallet::UnprovenTransactionRecipe,
    booked: moonproof_wallet::FacadeState,
) -> anyhow::Result<Vec<u8>> {
    use moonproof_wallet::session::finalize_with_backend;
    use moonproof_wallet::{serialize_finalized, sign_recipe};

    let signing_key = session.signing_key().await;
    let signed = sign_recipe(recipe, &signing_key, &mut rand::rngs::OsRng)
        .map_err(|e| anyhow::anyhow!("sign_recipe: {e}"))?;
    let finalized = finalize_with_backend(signed, &session.proving_backend().await).await?;
    let bytes =
        serialize_finalized(&finalized).map_err(|e| anyhow::anyhow!("serialize_finalized: {e}"))?;
    session.book(booked).await;
    Ok(bytes)
}

/// `makeIntent`: this wallet's half of a swap, with its unshielded
/// intent at `segment`, proven and ready to merge with the
/// counterparty's.
async fn build_intent_bytes(
    session: &super::wallet::Session,
    inputs: &moonproof_wallet::SwapInputs,
    outputs: &[moonproof_wallet::CombinedTokenTransfer],
    pay_fees: bool,
    segment: u16,
) -> anyhow::Result<Vec<u8>> {
    use moonproof_wallet::session::ttl_from;
    use moonproof_wallet::{init_swap, SwapOptions, TransferSigningKeys};

    let (_spend_guard, synced) = session.begin_spend().await?;
    let (recipe, booked) = {
        let state = session.inner.read().await;
        let zswap = state.wallet.zswap_secret_keys();
        let dust_sk = state.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust_sk,
            night_signing_key: &state.wallet.signing_key,
            night_verifying_key: &state.wallet.verifying_key,
            sender_owner: state.wallet.owner_bytes(),
        };
        let now = synced.chain_tip_ts();
        let options = SwapOptions {
            ttl: ttl_from(now),
            current_time: now,
            pay_fees,
        };
        init_swap(
            &mut rand::rngs::OsRng,
            synced,
            inputs,
            outputs,
            &keys,
            &options,
            segment,
        )
        .map_err(|e| anyhow::Error::new(e).context("init_swap"))?
    };
    prove_and_book(session, recipe, booked).await
}

/// `makeTransfer`: a transfer of `outputs`, proven and ready to submit.
/// Mixed shielded and unshielded outputs go into one transaction.
async fn build_transfer_bytes(
    session: &super::wallet::Session,
    outputs: &[moonproof_wallet::CombinedTokenTransfer],
    pay_fees: bool,
) -> anyhow::Result<Vec<u8>> {
    use moonproof_wallet::session::ttl_from;
    use moonproof_wallet::{build_facade_transfer_recipe, TransferOptions, TransferSigningKeys};

    let (_spend_guard, synced) = session.begin_spend().await?;
    let (recipe, booked) = {
        let state = session.inner.read().await;
        let zswap = state.wallet.zswap_secret_keys();
        let dust_sk = state.wallet.dust_secret_key();
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust_sk,
            night_signing_key: &state.wallet.signing_key,
            night_verifying_key: &state.wallet.verifying_key,
            sender_owner: state.wallet.owner_bytes(),
        };
        let now = synced.chain_tip_ts();
        let options = TransferOptions {
            ttl: ttl_from(now),
            current_time: now,
            pay_fees,
        };
        build_facade_transfer_recipe(&mut rand::rngs::OsRng, synced, outputs, &keys, &options)
            .map_err(|e| anyhow::Error::new(e).context("build_facade_transfer_recipe"))?
    };
    prove_and_book(session, recipe, booked).await
}

/// dapp-connector-api 4.1 gives an unaffordable request its own error
/// code, distinct from a malformed one.
fn wallet_rpc_error(context: &str, e: &moonproof_wallet::WalletError) -> RpcError {
    match e {
        moonproof_wallet::WalletError::InsufficientFunds { .. } => {
            RpcError::insufficient_funds(format!("{context}: {e}"))
        }
        _ => RpcError::internal(format!("{context}: {e}")),
    }
}

fn anyhow_rpc_error(context: &str, e: &anyhow::Error) -> RpcError {
    let message = format!("{context}: {e:#}");
    let unaffordable = e.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<moonproof_wallet::WalletError>(),
            Some(moonproof_wallet::WalletError::InsufficientFunds { .. })
        )
    });
    if unaffordable {
        RpcError::insufficient_funds(message)
    } else {
        RpcError::internal(message)
    }
}

#[cfg(test)]
mod rpc_error_tests {
    use super::*;

    #[test]
    fn insufficient_funds_keeps_its_own_code_through_context() {
        let e = anyhow::Error::new(moonproof_wallet::WalletError::InsufficientFunds {
            token: "NIGHT".to_owned(),
        })
        .context("build_facade_transfer_recipe");
        assert_eq!(
            anyhow_rpc_error("makeTransfer", &e).code,
            moonproof_dapp_bridge::RpcErrorCode::INSUFFICIENT_FUNDS
        );
        let other = anyhow::anyhow!("node unreachable");
        assert_eq!(
            anyhow_rpc_error("makeTransfer", &other).code,
            moonproof_dapp_bridge::RpcErrorCode::INTERNAL_ERROR
        );
    }
}

#[cfg(test)]
mod live_session_tests {
    use super::*;
    use crate::api::wallet::tests::{activity_stores, live_session, localdev, session_on, version};
    use moonproof_wallet::pending_tx::{
        PendingTransactionEntry, PendingTransactionResult, PendingTransactionStatus,
    };
    use moonproof_wallet::tx_history::{TransactionHistoryEntry, TransactionHistoryStatus};

    fn dapp(session: super::super::wallet::Session) -> LiveDappSession {
        LiveDappSession {
            inner: Arc::new(session),
        }
    }

    #[tokio::test]
    async fn sign_data_signs_with_the_unshielded_key_and_refuses_other_key_types() {
        let session = dapp(session_on(localdev(), None, None, None));
        let signed = session
            .sign_data(json!({
                "data": "hello",
                "options": { "encoding": "text", "keyType": "unshielded" },
            }))
            .await
            .unwrap();
        let wallet_key = session.inner.signing_key().await;
        let expected_vk = moonproof_wallet::sign_data(&wallet_key, b"hello")
            .unwrap()
            .verifying_key_hex;
        assert_eq!(signed["verifyingKey"], json!(expected_vk));
        assert!(moonproof_wallet::verify_data(
            signed["verifyingKey"].as_str().unwrap(),
            b"hello",
            signed["signature"].as_str().unwrap(),
            signed["scheme"].as_str(),
        )
        .unwrap());

        for options in [
            json!({ "encoding": "text", "keyType": "shielded" }),
            json!({ "encoding": "utf16", "keyType": "unshielded" }),
            json!({ "encoding": "text" }),
        ] {
            let err = session
                .sign_data(json!({ "data": "hello", "options": options }))
                .await
                .unwrap_err();
            assert_eq!(
                err.code,
                moonproof_dapp_bridge::RpcErrorCode::INVALID_PARAMS
            );
        }
    }

    #[tokio::test]
    async fn make_intent_refuses_malformed_requests_before_building() {
        let session = dapp(session_on(localdev(), None, None, None));
        for params in [
            json!({ "desiredInputs": [], "desiredOutputs": [] }),
            json!({ "desiredInputs": [], "desiredOutputs": [],
                    "options": { "intentId": 1, "payFees": false } }),
            json!({ "desiredInputs": [{ "kind": "shielded", "type": "ab", "value": "1" }],
                    "desiredOutputs": [], "options": { "intentId": 1, "payFees": false } }),
            json!({ "desiredInputs": [], "desiredOutputs": [],
                    "options": { "intentId": 0, "payFees": false } }),
        ] {
            let err = session.make_intent(params.clone()).await.unwrap_err();
            assert_eq!(
                err.code,
                moonproof_dapp_bridge::RpcErrorCode::INVALID_PARAMS,
                "{params}"
            );
        }
    }

    #[tokio::test]
    async fn tx_history_pages_the_activity_stores() {
        let dir = tempfile::tempdir().unwrap();
        let stores = activity_stores(&dir);
        stores
            .pending
            .upsert(PendingTransactionEntry {
                hash: "aa".to_owned(),
                creation_time_ms: 10,
                segment_ids: vec![1],
                ttl_secs: None,
                raw_tx_hex: None,
                result: None,
            })
            .await
            .unwrap();
        stores
            .history
            .upsert(TransactionHistoryEntry {
                hash: "bb".to_owned(),
                protocol_version: version(),
                status: TransactionHistoryStatus::Success,
                identifiers: None,
                timestamp_ms: Some(5),
                fees: None,
                shielded: None,
                unshielded: None,
                dust: None,
                extra: json!({ "execution_status": { "0": "Success", "1": "Success" } }),
            })
            .await
            .unwrap();
        let session = dapp(session_on(localdev(), None, Some(stores), None));

        let page = session.tx_history(0, 10).await.unwrap();

        assert_eq!(
            page,
            json!([
                { "txHash": "aa", "txStatus": { "status": "pending" } },
                { "txHash": "bb", "txStatus": { "status": "finalized",
                    "executionStatus": { "0": "Success", "1": "Success" } } },
            ])
        );
        assert_eq!(session.tx_history(1, 1).await.unwrap(), json!([page[1]]));
    }

    /// Poll `getTxHistory` until the one transaction in fresh stores has
    /// an outcome.
    async fn settled_history(session: &LiveDappSession) -> Value {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(180);
        loop {
            let page = session.tx_history(0, 10).await.unwrap();
            if page[0]["txStatus"]["status"] != json!("pending") && page[0] != Value::Null {
                return page;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no outcome in {page}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn a_dapp_transfer_lands_and_shows_in_its_history() {
        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        crate::api::wallet::session_sync_now(&session)
            .await
            .expect("sync");
        let session = dapp(session);
        let recipient = moonproof_wallet::Wallet::from_hex_seed(
            "000000000000000000000000000000000000000000000000000000000000000b",
            moonproof_wallet::NetworkId::Undeployed,
        )
        .unwrap()
        .bech32_address;

        let made = session
            .make_transfer(json!({
                "desiredOutputs": [{
                    "kind": "unshielded",
                    "type": "00".repeat(32),
                    "value": "1000000",
                    "recipient": recipient,
                }],
            }))
            .await
            .expect("makeTransfer");
        session
            .submit_transaction(json!({ "tx": made["tx"] }))
            .await
            .expect("submitTransaction");

        let page = settled_history(&session).await;
        assert_eq!(page[0]["txStatus"]["status"], json!("finalized"), "{page}");
        assert!(page[0]["txStatus"]["executionStatus"]
            .as_object()
            .unwrap()
            .values()
            .all(|s| s == "Success"));
    }

    /// The wallet offers a shielded token with `makeIntent`; a fresh
    /// wallet's half asks for it. The merged halves are paid for with
    /// `balanceSealedTransaction` and sent with `submitTransaction`.
    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    async fn a_shielded_make_intent_settles_once_merged_and_balanced() {
        use moonproof_wallet::session::{build_engine_provider, ttl_from};
        use moonproof_wallet::shielded::{own_shielded_address, wallet_balance, ShieldedState};
        use moonproof_wallet::{
            finalize_recipe, init_swap, CombinedTokenTransfer, DustState, FacadeState,
            FinalizedTransaction, ShieldedTokenTransfer, SwapInputs, SwapOptions,
            TransferSigningKeys, UnshieldedState,
        };

        let dir = tempfile::tempdir().unwrap();
        let Some(session) = live_session(&dir).await else {
            return;
        };
        crate::api::wallet::session_sync_now(&session)
            .await
            .expect("sync");
        let session = dapp(session);
        let (synced, _) = session.inner.last_sync_clone().await.unwrap();
        let (token, held) = wallet_balance(&synced.shielded, &session.inner.zswap_keys().await)
            .into_iter()
            .map(|(token, summary)| (token, summary.available))
            .max_by_key(|(_, available)| *available)
            .expect("the genesis wallet holds shielded tokens");
        let amount = held.min(500);

        let offer = session
            .make_intent(json!({
                "desiredInputs": [{
                    "kind": "shielded",
                    "type": hex::encode(token.0 .0),
                    "value": amount.to_string(),
                }],
                "desiredOutputs": [],
                "options": { "intentId": "random", "payFees": false },
            }))
            .await
            .expect("makeIntent");
        let offer: FinalizedTransaction = moonproof_ledger::serialize::tagged_deserialize(
            hex::decode(offer["tx"].as_str().unwrap())
                .unwrap()
                .as_slice(),
        )
        .unwrap();

        let taker =
            moonproof_wallet::Wallet::from_seed(&[0x5A; 32], synced.network_id().clone()).unwrap();
        let taker_keys = taker.zswap_secret_keys();
        let taker_dust = taker.dust_secret_key();
        let network = synced.network_id().clone();
        let taker_state = FacadeState::new(
            ShieldedState::init_empty(&taker_keys, network.clone()),
            UnshieldedState::empty(),
            DustState::init_empty(
                synced.ledger_parameters().dust,
                &taker_dust,
                network.clone(),
            ),
            network.clone(),
        );
        let now = synced.chain_tip_ts();
        let (take, _) = init_swap(
            &mut rand::rngs::OsRng,
            taker_state,
            &SwapInputs::default(),
            &[CombinedTokenTransfer::Shielded(vec![
                ShieldedTokenTransfer {
                    token_type: token,
                    recipient: own_shielded_address(&ShieldedState::init_empty(
                        &taker_keys,
                        network.clone(),
                    ))
                    .unwrap(),
                    amount,
                },
            ])],
            &TransferSigningKeys {
                shielded_secret_keys: &taker_keys,
                dust_secret_key: &taker_dust,
                night_signing_key: &taker.signing_key,
                night_verifying_key: &taker.verifying_key,
                sender_owner: taker.owner_bytes(),
            },
            &SwapOptions {
                ttl: ttl_from(now),
                current_time: now,
                pay_fees: false,
            },
            2,
        )
        .expect("the taker's half");
        let take = finalize_recipe(&take, build_engine_provider().unwrap())
            .await
            .expect("prove the taker's half")
            .transaction;
        let merged = offer.merge(&take).expect("the halves merge");
        let mut merged_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&merged, &mut merged_bytes).unwrap();

        let paid = session
            .balance_sealed(json!({ "tx": hex::encode(merged_bytes) }))
            .await
            .expect("balanceSealedTransaction");
        session
            .submit_transaction(json!({ "tx": paid["tx"] }))
            .await
            .expect("submitTransaction");

        let page = settled_history(&session).await;
        assert_eq!(page[0]["txStatus"]["status"], json!("finalized"), "{page}");
        let stores = session.inner.activity_stores_clone().await.unwrap();
        let pending = stores.pending.get_all().await.unwrap();
        assert_eq!(
            pending[0].result,
            Some(PendingTransactionResult {
                status: PendingTransactionStatus::Success,
                segments: Vec::new(),
            })
        );
    }
}
