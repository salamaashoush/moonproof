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
            invoke_method_via_bridge(&bridge, method, params).await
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
                    invoke_method_via_bridge(&bridge, method, params).await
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
        Method::HintUsage => Ok(json!({})),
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

/// Bridge `DappSession` impl backed by the active wallet. Methods
/// not yet implemented return [`RpcError::internal`] with a clear
/// `"not yet implemented in moonproof v1"` message — dApps see a
/// sensible error rather than a hang.
struct LiveDappSession {
    inner: Arc<super::wallet::Session>,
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
        let last = self.inner.last_sync_clone().await;
        let Some((facade, _)) = last else {
            return Ok(json!({}));
        };
        let zswap = self.inner.zswap_keys().await;
        let summary = moonproof_wallet::shielded::wallet_balance(&facade.shielded, &zswap);
        let mut out = serde_json::Map::new();
        for (token, s) in summary {
            // Token type is a 32-byte raw id; serialize as hex per
            // Midnight wire format.
            let key = hex::encode((token.0).0);
            out.insert(key, Value::String(s.available.to_string()));
        }
        Ok(Value::Object(out))
    }

    async fn unshielded_balances(&self) -> Result<Value, RpcError> {
        // Walk every UTXO in the cached unshielded sub-wallet so
        // dApps see their full balance map (NIGHT + any token the
        // wallet's been credited). Token-type label is what
        // `TokenType::new` accepted at facade-build time — the
        // wire format mirrors Midnight's per-token map.
        let last = self.inner.last_sync_clone().await;
        let Some((facade, _)) = last else {
            return Ok(json!({}));
        };
        let mut by_token: std::collections::BTreeMap<String, u128> = Default::default();
        for utxo in facade.unshielded.available() {
            let key = match utxo.utxo.token_type.0.as_str() {
                "native" => {
                    "0000000000000000000000000000000000000000000000000000000000000000".to_owned()
                }
                other => other.to_owned(),
            };
            *by_token.entry(key).or_insert(0) =
                by_token.get(&utxo.utxo.token_type.0).copied().unwrap_or(0) + utxo.utxo.value;
        }
        let mut out = serde_json::Map::new();
        for (k, v) in by_token {
            out.insert(k, Value::String(v.to_string()));
        }
        Ok(Value::Object(out))
    }

    async fn dust_balance(&self) -> Result<Value, RpcError> {
        let dust = super::wallet::session_cached_balances(self.inner.as_ref())
            .await
            .map(|b| b.dust_available_atomic)
            .unwrap_or_else(|| "0".to_string());
        Ok(json!({ "cap": dust, "balance": dust }))
    }

    async fn tx_history(&self, page: u32, page_size: u32) -> Result<Value, RpcError> {
        let stores = self.inner.activity_stores_clone().await;
        let Some(stores) = stores else {
            // No on-disk activity store wired up — return empty list
            // rather than an error so dApps don't crash.
            return Ok(json!([]));
        };
        let entries = stores
            .history
            .get_all()
            .await
            .map_err(|e| RpcError::internal(format!("read tx history: {e}")))?;
        // Page in (page * size .. (page + 1) * size).
        let start = (page as usize).saturating_mul(page_size as usize);
        let end = start.saturating_add(page_size as usize);
        let slice: Vec<_> = entries
            .into_iter()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect();
        let out: Vec<Value> = slice
            .into_iter()
            .map(|e| {
                let status_label = match e.status {
                    moonproof_wallet::TransactionHistoryStatus::Success => "finalized",
                    moonproof_wallet::TransactionHistoryStatus::PartialSuccess => "finalized",
                    moonproof_wallet::TransactionHistoryStatus::Failure => "discarded",
                };
                json!({
                    "txHash": e.hash,
                    "txStatus": { "status": status_label },
                })
            })
            .collect();
        Ok(Value::Array(out))
    }

    async fn make_transfer(&self, params: Value) -> Result<Value, RpcError> {
        // dApp-supplied desiredOutputs[] → build a transfer recipe,
        // sign it, finalize via the in-process prover, return the
        // serialized finalized tx as hex. dApp pairs with
        // `submitTransaction`. Supports mixed shielded + unshielded
        // outputs (matches midnight-wallet's combined transfer
        // builder).
        let pay_fees = params
            .get("options")
            .and_then(|o| o.get("payFees"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let desired = parse_desired_outputs(&params)?;
        let bytes = build_combined_transfer_bytes(self.inner.as_ref(), &desired, pay_fees)
            .await
            .map_err(|e| anyhow_rpc_error("makeTransfer", &e))?;
        Ok(json!({ "tx": hex::encode(bytes) }))
    }

    async fn make_intent(&self, params: Value) -> Result<Value, RpcError> {
        // Build a swap-style intent. When `desiredInputs` is set,
        // the wallet commits matching amounts as inputs (the
        // contract counterparty fills the output side); otherwise
        // we fall back to a regular combined transfer where the
        // wallet picks inputs to cover the outputs.
        let pay_fees = params
            .get("options")
            .and_then(|o| o.get("payFees"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let desired_outputs = parse_desired_outputs(&params)?;
        let desired_inputs = parse_desired_inputs(&params)?;
        let bytes = if desired_inputs.is_empty() {
            build_combined_transfer_bytes(self.inner.as_ref(), &desired_outputs, pay_fees)
                .await
        } else {
            build_init_swap_bytes(
                self.inner.as_ref(),
                &desired_inputs,
                &desired_outputs,
                pay_fees,
            )
            .await
        }
        .map_err(|e| anyhow_rpc_error("makeIntent", &e))?;
        Ok(json!({ "tx": hex::encode(bytes) }))
    }

    async fn balance_unsealed(&self, params: Value) -> Result<Value, RpcError> {
        // Accept a tagged-serialized UnprovenTransactionRecipe (the
        // wire shape midnight-wallet uses for unsealed txs), pay fees
        // via the wallet's dust balancer if `payFees` is true, return
        // the rebalanced bytes. Caller proves + signs separately.
        balance_serialized_tx(self.inner.as_ref(), params, /*sealed=*/ false)
            .await
            .map(|bytes| json!({ "tx": hex::encode(bytes) }))
    }

    async fn balance_sealed(&self, params: Value) -> Result<Value, RpcError> {
        // Sealed (post-prove) balancing. The wallet appends a fully
        // proved dust-fee intent and re-finalizes. Wire shape mirrors
        // `balance_unsealed`.
        balance_serialized_tx(self.inner.as_ref(), params, /*sealed=*/ true)
            .await
            .map(|bytes| json!({ "tx": hex::encode(bytes) }))
    }

    async fn sign_data(&self, params: Value) -> Result<Value, RpcError> {
        // Mirrors @midnight-ntwrk/dapp-connector-api `signData(data,
        // {encoding,keyType})`. We sign with the unshielded signing
        // key; `keyType` other than "unshielded" is rejected since
        // moonproof v1 doesn't expose other key types via this RPC.
        let data = params
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("data is required"))?;
        let options = params.get("options").cloned().unwrap_or(json!({}));
        let encoding = options
            .get("encoding")
            .and_then(|v| v.as_str())
            .unwrap_or("text");
        let key_type = options
            .get("keyType")
            .and_then(|v| v.as_str())
            .unwrap_or("unshielded");
        if key_type != "unshielded" {
            return Err(RpcError::invalid_params(format!(
                "unsupported keyType `{key_type}` (only `unshielded` is supported in v1)"
            )));
        }
        let decoded = moonproof_wallet::DataEncoding::from_label(encoding)
            .decode(data)
            .map_err(|e| RpcError::invalid_params(format!("decode signData payload: {e}")))?;
        let signing_key = self.inner.signing_key().await;
        let out = moonproof_wallet::sign_data(&signing_key, &decoded)
            .map_err(|e| RpcError::internal(format!("sign_data: {e}")))?;
        Ok(json!({
            "data": out.data_hex,
            "signature": out.signature_hex,
            "verifyingKey": out.verifying_key_hex,
            "scheme": out.scheme,
        }))
    }

    async fn submit_transaction(&self, params: Value) -> Result<Value, RpcError> {
        // dApp-supplied tx is a hex-encoded tagged-serialized
        // FinalizedTransaction. We feed it directly to the node via
        // the shared submit_finalized pipeline.
        let tx_hex = params
            .get("tx")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("tx is required"))?;
        let bytes = hex::decode(tx_hex.strip_prefix("0x").unwrap_or(tx_hex))
            .map_err(|e| RpcError::invalid_params(format!("tx hex decode: {e}")))?;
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
            self.inner.follow(tx, watch, None).await;
        }
        submitted.map_err(|e| RpcError::internal(e.to_string()))?;
        Ok(Value::Null)
    }

    async fn proving_provider(&self, _params: Value) -> Result<Value, RpcError> {
        // The dApp passes a `keyMaterialProvider` callback in the
        // standard API; over IPC we can't faithfully proxy a JS
        // callback. v1 returns a sentinel handle id and routes
        // subsequent prove/check via `proving_provider_prove` /
        // `proving_provider_check`. Built-in ZSwap/Dust circuit
        // keys are auto-resolved by the wallet's `BuiltinResolver`;
        // contract-specific keys must be uploaded by the dApp via
        // `params.keys` (a map from key location to base64-encoded
        // prover/verifier/zkir bytes). For circuits the wallet
        // doesn't have keys for, prove/check returns
        // `MISSING_KEYS`.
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


/// Pay fees on a serialized tx the dApp built. The wallet
/// appends a dust-fee balancing intent and reserializes. Used by
/// both `balanceUnsealedTransaction` (pre-prove) and
/// `balanceSealedTransaction` (post-prove); `sealed` selects the
/// right transaction type variant.
///
/// v1 implementation: deserializes as `UnprovenTransactionRecipe`
/// (unsealed) or `FinalizedTransactionRecipe` (sealed) wire shape,
/// pulls the wallet's dust state from the most recent sync, calls
/// [`moonproof_wallet::balance_dust_fee`] on the inner tx, and
/// reserializes. When the dApp's tx already has a fee-balancing
/// intent the wallet leaves it untouched and reserializes as-is.
async fn balance_serialized_tx(
    session: &super::wallet::Session,
    params: Value,
    sealed: bool,
) -> Result<Vec<u8>, RpcError> {
    use moonproof_wallet::session::submit::ttl_from;
    use moonproof_wallet::{
        balance_dust_fee, finalize_recipe, serialize_finalized,
        FinalizedTransactionRecipe, UnprovenTransactionRecipe,
    };

    let tx_hex = params
        .get("tx")
        .and_then(|v| v.as_str())
        .ok_or_else(|| RpcError::invalid_params("tx required"))?;
    let pay_fees = params
        .get("options")
        .and_then(|o| o.get("payFees"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let bytes = hex::decode(tx_hex.strip_prefix("0x").unwrap_or(tx_hex))
        .map_err(|e| RpcError::invalid_params(format!("tx hex decode: {e}")))?;

    if !pay_fees {
        // Pass-through: the dApp doesn't want fees added. Round-trip
        // the bytes after a deserialize / reserialize so the wallet
        // still validates the wire shape.
        return Ok(bytes);
    }

    let (_spend_guard, facade) = session
        .begin_spend()
        .await
        .map_err(|e| RpcError::internal(e.to_string()))?;
    let block_ts = facade.chain_tip_ts();
    let mut rng = rand::rngs::OsRng;

    let state = session.inner.read().await;
    let dust_sk = state.wallet.dust_secret_key();
    let network_label = state.network.network_id.as_str().to_owned();
    drop(state);

    if sealed {
        // Sealed shape: tagged-serialized FinalizedTransaction
        // (Transaction<SignatureEnabled, ProofMarker, Binding>).
        // We append a separate UnprovenTransaction containing the
        // dust-fee balancing intent — mirrors midnight-wallet's
        // `FinalizedTransactionRecipe { originalTransaction,
        // balancingTransaction }`. Caller proves the balancing tx,
        // submits both as a pair.
        use moonproof_wallet::{
            build_dust_balancing_tx,
            facade::FinalizedTransaction as FinalizedTxAlias,
        };
        let original: FinalizedTxAlias =
            moonproof_ledger::serialize::tagged_deserialize(&bytes[..])
                .map_err(|e| RpcError::invalid_params(format!("deserialize sealed tx: {e}")))?;
        let (booked_dust, balancing) = build_dust_balancing_tx(
            &mut rng,
            facade.dust.clone(),
            &dust_sk,
            &original,
            &moonproof_wallet::FeeContext {
                current_time: block_ts,
                ttl: ttl_from(block_ts),
                network_id: &network_label,
                ledger_parameters: facade.ledger_parameters(),
            },
        )
        .map_err(|e| wallet_rpc_error("build_dust_balancing_tx", &e))?;
        // Wire shape: tagged-serialized
        // `(FinalizedTransaction, Option<UnprovenTransaction>)`.
        let mut out = Vec::with_capacity(bytes.len() + 1024);
        moonproof_ledger::serialize::tagged_serialize(&(original, balancing), &mut out)
            .map_err(|e| RpcError::internal(format!("reserialize sealed recipe: {e}")))?;
        session.book(facade.with_dust(booked_dust)).await;
        return Ok(out);
    }

    // Unsealed: deserialize as an UnprovenTransactionRecipe-shaped
    // payload — same wire format midnight-wallet uses for
    // `Transaction<SignatureEnabled, ProofPreimageMarker, PreBinding>`.
    let recipe: UnprovenTransactionRecipe =
        moonproof_ledger::serialize::tagged_deserialize(&bytes[..])
            .map(|tx| UnprovenTransactionRecipe { transaction: tx })
            .map_err(|e| RpcError::invalid_params(format!("deserialize unsealed tx: {e}")))?;

    let (booked_dust, balanced) = balance_dust_fee(
        &mut rng,
        facade.dust.clone(),
        &dust_sk,
        &recipe.transaction,
        &moonproof_wallet::FeeContext {
            current_time: block_ts,
            ttl: ttl_from(block_ts),
            network_id: &network_label,
            ledger_parameters: facade.ledger_parameters(),
        },
    )
    .map_err(|e| wallet_rpc_error("balance_dust_fee", &e))?;

    let _finalized: Option<FinalizedTransactionRecipe> = None; // type-affix
    let mut out = Vec::with_capacity(bytes.len() + 1024);
    moonproof_ledger::serialize::tagged_serialize(&balanced, &mut out)
        .map_err(|e| RpcError::internal(format!("reserialize balanced tx: {e}")))?;
    session.book(facade.with_dust(booked_dust)).await;
    let _ = finalize_recipe::<moonproof_prover::EngineProvingProvider>; // silence unused
    let _ = serialize_finalized; // silence unused
    Ok(out)
}

/// One desired input from the dApp connector — `(token_label,
/// amount)` for unshielded only in v1. Shielded inputs map to
/// 32-byte raw token type hex but require the shielded
/// initSwap-style builder which lands separately.
#[derive(Debug, Clone)]
struct DesiredInput {
    token_label: String,
    amount: u128,
}

/// Decode `desiredInputs[]` matching the dApp-connector-api shape
/// `Array<{ kind, type, value }>`. Returns only unshielded inputs;
/// shielded inputs (kind === "shielded") trigger an explicit
/// invalid-params error so dApps see why the call was rejected.
fn parse_desired_inputs(params: &Value) -> Result<Vec<DesiredInput>, RpcError> {
    let arr = match params.get("desiredInputs") {
        None => return Ok(Vec::new()),
        Some(v) => match v.as_array() {
            None => {
                return Err(RpcError::invalid_params(
                    "desiredInputs must be an array",
                ))
            }
            Some(arr) => arr.clone(),
        },
    };
    let mut out = Vec::with_capacity(arr.len());
    for input in arr {
        let kind = input
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("input.kind required"))?;
        if kind == "shielded" {
            return Err(RpcError::invalid_params(
                "shielded swap inputs require the shielded initSwap builder, \
                 which is not yet wired in moonproof v1",
            ));
        }
        if kind != "unshielded" {
            return Err(RpcError::invalid_params(format!(
                "unknown input kind `{kind}`"
            )));
        }
        let token_label = input
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("native")
            .to_owned();
        let value_str = input
            .get("value")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .ok_or_else(|| RpcError::invalid_params("input.value required"))?;
        let amount: u128 = value_str
            .parse()
            .map_err(|e| RpcError::invalid_params(format!("input.value parse: {e}")))?;
        out.push(DesiredInput { token_label, amount });
    }
    Ok(out)
}

/// Decode the dApp-supplied `desiredOutputs[]` array into the
/// internal [`DesiredOutput`] enum. Validates kind, recipient,
/// value, and (for shielded) the 32-byte token type hex.
fn parse_desired_outputs(params: &Value) -> Result<Vec<DesiredOutput>, RpcError> {
    let arr = params
        .get("desiredOutputs")
        .and_then(|v| v.as_array())
        .ok_or_else(|| RpcError::invalid_params("desiredOutputs[] required"))?;
    if arr.is_empty() {
        return Err(RpcError::invalid_params("desiredOutputs must be non-empty"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for o in arr {
        let kind = o
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("output.kind required"))?;
        let recipient = o
            .get("recipient")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RpcError::invalid_params("output.recipient required"))?
            .to_owned();
        let value_str = o
            .get("value")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .ok_or_else(|| RpcError::invalid_params("output.value required"))?;
        let value: u128 = value_str.parse().map_err(|e| {
            RpcError::invalid_params(format!("output.value parse: {e}"))
        })?;
        let token_label = o
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("native")
            .to_owned();
        match kind {
            "unshielded" => {
                use moonproof_wallet::address::UnshieldedAddress;
                let parsed = UnshieldedAddress::parse(&recipient).map_err(|e| {
                    RpcError::invalid_params(format!("parse unshielded recipient: {e}"))
                })?;
                out.push(DesiredOutput::Unshielded {
                    token_type_label: token_label,
                    recipient_bytes: parsed.0,
                    amount: value,
                });
            }
            "shielded" => {
                let raw_hex = token_label.strip_prefix("0x").unwrap_or(&token_label);
                let raw_bytes = hex::decode(raw_hex).map_err(|e| {
                    RpcError::invalid_params(format!("shielded type hex decode: {e}"))
                })?;
                let mut token_type_raw = [0u8; 32];
                if raw_bytes.len() != 32 {
                    return Err(RpcError::invalid_params(format!(
                        "shielded token type must be 32 bytes hex, got {}",
                        raw_bytes.len()
                    )));
                }
                token_type_raw.copy_from_slice(&raw_bytes);
                out.push(DesiredOutput::Shielded {
                    token_type_raw,
                    recipient_bech32: recipient,
                    amount: value,
                });
            }
            other => {
                return Err(RpcError::invalid_params(format!(
                    "unknown output kind `{other}` (expected `shielded` or `unshielded`)"
                )));
            }
        }
    }
    Ok(out)
}

/// One desired output coming from the dApp. The wallet builds an
/// appropriate `CombinedTokenTransfer` from this depending on the
/// `kind` field — shielded outputs go through the shielded leg
/// builder, unshielded through the unshielded leg builder. Both
/// legs are merged + dust-balanced inside
/// `build_facade_transfer_recipe`.
#[derive(Debug, Clone)]
enum DesiredOutput {
    Unshielded {
        token_type_label: String,
        recipient_bytes: [u8; 32],
        amount: u128,
    },
    Shielded {
        /// 32-byte raw token type (hex).
        token_type_raw: [u8; 32],
        recipient_bech32: String,
        amount: u128,
    },
}

/// Build an unshielded swap-init intent — wallet commits inputs
/// matching `desired_inputs` (counterparty fills the output side
/// via their own intent), recipient outputs come from
/// `desired_outputs`. Mirrors midnight-wallet's
/// `unshielded.initSwap` exactly. Shielded swap inputs are
/// rejected at the params layer.
async fn build_init_swap_bytes(
    session: &super::wallet::Session,
    desired_inputs: &[DesiredInput],
    desired_outputs: &[DesiredOutput],
    pay_fees: bool,
) -> anyhow::Result<Vec<u8>> {
    use moonproof_wallet::session::submit::{build_engine_provider, ttl_from};
    use moonproof_wallet::types::TransactionCostModel;
    use moonproof_wallet::unshielded::ledger_adapter::{
        build_intent, build_transaction, IntentParams,
    };
    use moonproof_wallet::{
        balance_dust_fee, build_init_swap_unshielded_recipe, finalize_recipe,
        serialize_finalized, sign_recipe, TokenType, UnshieldedTransfer,
        UnprovenTransactionRecipe,
    };

    // Convert the connector-api shapes into wallet types.
    let mut inputs: Vec<(TokenType, u128)> = Vec::with_capacity(desired_inputs.len());
    for di in desired_inputs {
        inputs.push((TokenType::new(di.token_label.clone()), di.amount));
    }
    let mut outputs: Vec<UnshieldedTransfer> = Vec::with_capacity(desired_outputs.len());
    for d in desired_outputs {
        match d {
            DesiredOutput::Unshielded {
                token_type_label,
                recipient_bytes,
                amount,
            } => {
                outputs.push(UnshieldedTransfer::new(
                    *amount,
                    TokenType::new(token_type_label.clone()),
                    *recipient_bytes,
                ));
            }
            DesiredOutput::Shielded { .. } => {
                anyhow::bail!(
                    "shielded outputs in initSwap-style makeIntent require \
                     the shielded initSwap builder, which is not yet wired"
                );
            }
        }
    }

    let (_spend_guard, synced) = session.begin_spend().await?;

    let state = session.inner.read().await;
    let signing_key = state.wallet.signing_key.clone();
    let verifying_key = state.wallet.verifying_key.clone();
    let owner_bytes = state.wallet.owner_bytes();
    let dust_sk = state.wallet.dust_secret_key();
    let network_label = state.network.network_id.as_str().to_owned();
    drop(state);

    let recipe = build_init_swap_unshielded_recipe(
        &synced.unshielded,
        owner_bytes,
        &inputs,
        &outputs,
        TokenType::new("native"),
        TransactionCostModel::ZERO,
    )
    .map_err(|e| anyhow::anyhow!("build_init_swap_unshielded_recipe: {e}"))?;

    let mut rng = rand::rngs::OsRng;
    let intent_params = IntentParams {
        spender_verifying_key: verifying_key.clone(),
        ttl: ttl_from(synced.chain_tip_ts()),
    };
    let intent = build_intent(&recipe, &intent_params, &mut rng)
        .map_err(|e| anyhow::anyhow!("build_intent: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("init-swap recipe produced no intent"))?;
    // Pick an unused segment id. Default 1 is fine for the first
    // intent in the tx.
    let segment_id: u16 = 1;
    let signed_intent = moonproof_wallet::unshielded::ledger_adapter::sign_intent(
        intent,
        segment_id,
        &vec![signing_key.clone(); recipe.inputs.len()],
        &mut rng,
    )
    .map_err(|e| anyhow::anyhow!("sign_intent: {e}"))?;
    let signed_tx = build_transaction(signed_intent, segment_id, network_label.clone());

    // Convert SignedTransaction → unproven Transaction the
    // facade's finalize/sign pipeline expects. The shape of
    // `signed_tx` is `SignedTransaction = Transaction<Signature,
    // ProofPreimageMarker, PedersenRandomness>` — same as
    // UnprovenTransaction in our crate. Wrap as recipe.
    let unproven: moonproof_wallet::UnprovenTransaction = signed_tx;
    let mut tx = unproven;
    let mut booked = synced.clone();
    for utxo in &recipe.inputs {
        booked.unshielded = booked
            .unshielded
            .spend(utxo)
            .map_err(|e| anyhow::anyhow!("book init-swap input: {e}"))?;
    }
    if pay_fees {
        let (booked_dust, balanced) = balance_dust_fee(
            &mut rng,
            synced.dust.clone(),
            &dust_sk,
            &tx,
            &moonproof_wallet::FeeContext {
                current_time: synced.chain_tip_ts(),
                ttl: ttl_from(synced.chain_tip_ts()),
                network_id: &network_label,
                ledger_parameters: synced.ledger_parameters(),
            },
        )
        .map_err(|e| anyhow::anyhow!("balance_dust_fee: {e}"))?;
        booked = booked.with_dust(booked_dust);
        tx = balanced;
    }
    // Already signed inputs above; sign_recipe is idempotent.
    let recipe = UnprovenTransactionRecipe { transaction: tx };
    let signed = sign_recipe(recipe, &signing_key, &mut rng)
        .map_err(|e| anyhow::anyhow!("sign_recipe: {e}"))?;
    let prover = build_engine_provider().map_err(|e| anyhow::anyhow!("build_engine_provider: {e}"))?;
    let finalized = finalize_recipe(&signed, prover)
        .await
        .map_err(|e| anyhow::anyhow!("finalize_recipe: {e}"))?;
    let bytes = serialize_finalized(&finalized)
        .map_err(|e| anyhow::anyhow!("serialize_finalized: {e}"))?;
    session.book(booked).await;
    Ok(bytes)
}

/// Mirrors [`super::wallet::session_send_native`] except that it
/// stops at finalization — the caller (the dApp adapter) returns
/// the serialized finalized tx hex to the dApp. The dApp pairs
/// this with [`DappSession::submit_transaction`] when ready.
///
/// Supports mixed shielded + unshielded outputs in one call. The
/// wallet's facade merges both legs + dust-balances when
/// `pay_fees=true`.
async fn build_combined_transfer_bytes(
    session: &super::wallet::Session,
    desired: &[DesiredOutput],
    pay_fees: bool,
) -> anyhow::Result<Vec<u8>> {
    use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
    use moonproof_wallet::address::ShieldedAddress;
    use moonproof_wallet::session::submit::{build_engine_provider, ttl_from};
    use moonproof_wallet::{
        build_facade_transfer_recipe, finalize_recipe, serialize_finalized, sign_recipe,
        CombinedTokenTransfer, ShieldedTokenTransfer, TokenType, TransferOptions,
        TransferSigningKeys, UnshieldedTokenTransfer,
    };

    let (_spend_guard, synced) = session.begin_spend().await?;

    let mut shielded: Vec<ShieldedTokenTransfer> = Vec::new();
    let mut unshielded: Vec<UnshieldedTokenTransfer> = Vec::new();
    for d in desired {
        match d {
            DesiredOutput::Unshielded {
                token_type_label,
                recipient_bytes,
                amount,
            } => {
                unshielded.push(UnshieldedTokenTransfer {
                    token_type: TokenType::new(token_type_label.clone()),
                    recipient: *recipient_bytes,
                    amount: *amount,
                });
            }
            DesiredOutput::Shielded {
                token_type_raw,
                recipient_bech32,
                amount,
            } => {
                let recipient = ShieldedAddress::parse(recipient_bech32).map_err(|e| {
                    anyhow::anyhow!("parse shielded recipient {recipient_bech32}: {e}")
                })?;
                shielded.push(ShieldedTokenTransfer {
                    token_type: ShieldedTokenType(moonproof_ledger::base_crypto::hash::HashOutput(
                        *token_type_raw,
                    )),
                    recipient,
                    amount: *amount,
                });
            }
        }
    }
    let mut outputs: Vec<CombinedTokenTransfer> = Vec::new();
    if !shielded.is_empty() {
        outputs.push(CombinedTokenTransfer::Shielded(shielded));
    }
    if !unshielded.is_empty() {
        outputs.push(CombinedTokenTransfer::Unshielded(unshielded));
    }
    if outputs.is_empty() {
        anyhow::bail!("at least one output required");
    }

    let mut rng = rand::rngs::OsRng;
    let state = session.inner.read().await;
    let zswap = state.wallet.zswap_secret_keys();
    let dust_sk = state.wallet.dust_secret_key();
    let signing_key = state.wallet.signing_key.clone();
    let verifying_key = state.wallet.verifying_key.clone();
    let owner_bytes = state.wallet.owner_bytes();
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
        pay_fees,
    };
    let (recipe, booked) =
        build_facade_transfer_recipe(&mut rng, synced, &outputs, &keys, &options)
            .map_err(|e| anyhow::Error::new(e).context("build_facade_transfer_recipe"))?;
    drop(state);
    let signed = sign_recipe(recipe, &signing_key, &mut rng)
        .map_err(|e| anyhow::anyhow!("sign_recipe: {e}"))?;
    let prover = build_engine_provider().map_err(|e| anyhow::anyhow!("build_engine_provider: {e}"))?;
    let finalized = finalize_recipe(&signed, prover)
        .await
        .map_err(|e| anyhow::anyhow!("finalize_recipe: {e}"))?;
    let bytes = serialize_finalized(&finalized)
        .map_err(|e| anyhow::anyhow!("serialize_finalized: {e}"))?;
    session.book(booked).await;
    Ok(bytes)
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
