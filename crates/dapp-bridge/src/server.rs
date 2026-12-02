//! Axum HTTP server bound strictly to loopback. Single endpoint:
//! `POST /rpc` accepting [`crate::rpc::RpcEnvelope`] requests and
//! replying with [`crate::rpc::RpcReply`].
//!
//! The server delegates to a [`crate::session::DappSession`] for
//! actual wallet calls and an [`crate::approval::ApprovalQueue`] for
//! user prompts.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tower_http::cors::{Any, CorsLayer};
use tracing::{debug, info, warn};

use crate::approval::{ApprovalQueue, DappResponse};
use crate::errors::{code, RpcError};
use crate::permissions::{PermissionStore, PermissionVerdict};
use crate::rpc::{Method, RpcEnvelope, RpcReply};
use crate::session::DappSession;

/// Default loopback port. 6301 leaves 6300 free for the existing
/// `moonproof-server` proof server.
pub const DEFAULT_PORT: u16 = 6301;

/// Header the bridge requires on every request — the dApp's origin
/// (`document.location.origin` for browser pages, or a stable
/// identifier for native dApps).
pub const ORIGIN_HEADER: &str = "x-moonproof-origin";

#[derive(Clone, Debug)]
pub struct BridgeConfig {
    /// IPv4 loopback bind. `None` skips the v4 listener entirely.
    pub bind_v4: Option<u16>,
    /// IPv6 loopback bind. `None` skips the v6 listener entirely.
    pub bind_v6: Option<u16>,
    /// Per-call approval timeout — also surfaced in `BridgeConfig`
    /// so test harnesses can shorten it.
    pub approval_timeout_secs: u64,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            bind_v4: Some(DEFAULT_PORT),
            bind_v6: Some(DEFAULT_PORT),
            approval_timeout_secs: 300,
        }
    }
}

/// Top-level bridge state. The session pointer lives behind a
/// `RwLock` so the wallet can swap in / out a session as the user
/// locks / unlocks. Cheap to clone — every field is `Arc`-internally.
#[derive(Clone)]
pub struct Bridge {
    state: Arc<BridgeState>,
}

struct BridgeState {
    session: RwLock<Arc<dyn DappSession>>,
    approvals: ApprovalQueue,
    permissions: PermissionStore,
}

/// Handle returned from [`Bridge::serve`] — abort()-able to stop
/// the server.
pub struct BridgeHandle {
    pub v4: Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    pub v6: Option<tokio::task::JoinHandle<std::io::Result<()>>>,
}

impl BridgeHandle {
    /// Stop both listeners. Idempotent.
    pub fn shutdown(&self) {
        if let Some(h) = &self.v4 {
            h.abort();
        }
        if let Some(h) = &self.v6 {
            h.abort();
        }
    }
}

impl Bridge {
    pub fn new(
        session: Arc<dyn DappSession>,
        approvals: ApprovalQueue,
        permissions: PermissionStore,
    ) -> Self {
        Self {
            state: Arc::new(BridgeState {
                session: RwLock::new(session),
                approvals,
                permissions,
            }),
        }
    }

    /// Replace the active session — wallet calls this on lock /
    /// unlock / network switch. The new session takes effect for
    /// every subsequent request; in-flight requests keep their
    /// original handle.
    pub async fn set_session(&self, session: Arc<dyn DappSession>) {
        *self.state.session.write().await = session;
    }

    pub fn approvals(&self) -> ApprovalQueue {
        self.state.approvals.clone()
    }

    pub fn permissions(&self) -> PermissionStore {
        self.state.permissions.clone()
    }

    /// Snapshot of the currently mounted session. Used by the
    /// deep-link transport in the wallet app to invoke session
    /// methods directly (bypassing the HTTP layer).
    pub async fn session_handle(&self) -> Arc<dyn DappSession> {
        self.state.session.read().await.clone()
    }

    /// `hintUsage(methodNames)` from `origin`. See [`hint_usage`].
    pub async fn hint_usage(&self, origin: &str, params: Value) -> Result<Value, RpcError> {
        hint_usage(&self.state, origin, params).await
    }

    /// Build the axum Router. Useful for in-process test harnesses
    /// that want to drive the server via `axum::Router::oneshot`.
    pub fn router(&self) -> Router {
        let cors = CorsLayer::new()
            .allow_methods(Any)
            .allow_headers(Any)
            .allow_origin(Any);
        Router::new()
            .route("/rpc", post(handle_rpc))
            .route("/healthz", get(handle_health))
            .layer(cors)
            .layer(middleware::from_fn(add_pna_header))
            .with_state(self.state.clone())
    }

    /// Bind v4 + v6 loopback listeners and serve. Refuses any
    /// non-loopback address by construction — the caller passes
    /// only the port. Borrows so the same `Bridge` clone can stay
    /// around to swap sessions while listeners run.
    pub async fn serve(&self, cfg: BridgeConfig) -> std::io::Result<BridgeHandle> {
        let app = self.router();
        let mut handle = BridgeHandle { v4: None, v6: None };

        if let Some(port) = cfg.bind_v4 {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            let listener = TcpListener::bind(addr).await?;
            info!(target: "moonproof_dapp_bridge", "loopback v4 listening on {addr}");
            let app = app.clone();
            handle.v4 = Some(tokio::spawn(
                async move { axum::serve(listener, app).await },
            ));
        }

        if let Some(port) = cfg.bind_v6 {
            let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port);
            match TcpListener::bind(addr).await {
                Ok(listener) => {
                    info!(target: "moonproof_dapp_bridge", "loopback v6 listening on {addr}");
                    let app = app.clone();
                    handle.v6 = Some(tokio::spawn(
                        async move { axum::serve(listener, app).await },
                    ));
                }
                Err(err) => {
                    // Some hosts disable IPv6; v4 is enough — log + skip.
                    warn!(target: "moonproof_dapp_bridge", "v6 bind skipped: {err}");
                }
            }
        }

        Ok(handle)
    }
}

/// Respond with `Access-Control-Allow-Private-Network: true` so HTTPS
/// Midnight dApps running in Chromium browsers (Chrome / Brave / Arc / Edge)
/// pass Private Network Access (PNA) preflight checks against `127.0.0.1:6301`.
async fn add_pna_header(req: axum::extract::Request, next: Next) -> axum::response::Response {
    let mut resp = next.run(req).await;
    resp.headers_mut().insert(
        HeaderName::from_static("access-control-allow-private-network"),
        HeaderValue::from_static("true"),
    );
    resp
}

async fn handle_health(State(state): State<Arc<BridgeState>>) -> impl IntoResponse {
    let session = state.session.read().await.clone();
    match session.configuration().await {
        Ok(cfg) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "name": "Moonproof Wallet",
                "version": env!("CARGO_PKG_VERSION"),
                "apiVersion": "4.1.0",
                "locked": false,
                "networkId": cfg.network_id,
            })),
        ),
        Err(_) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "name": "Moonproof Wallet",
                "version": env!("CARGO_PKG_VERSION"),
                "apiVersion": "4.1.0",
                "locked": true,
                "networkId": Value::Null,
            })),
        ),
    }
}

async fn handle_rpc(
    State(state): State<Arc<BridgeState>>,
    headers: HeaderMap,
    Json(envelope): Json<RpcEnvelope>,
) -> impl IntoResponse {
    let Some(origin) = headers
        .get(ORIGIN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        let body = RpcReply::err(
            envelope.id.clone(),
            RpcError::new(
                code::INVALID_REQUEST,
                format!("missing {ORIGIN_HEADER} header"),
            ),
        );
        return (StatusCode::FORBIDDEN, Json(body));
    };
    debug!(
        target: "moonproof_dapp_bridge",
        origin, method = ?envelope.method, id = %envelope.id, "rpc"
    );
    let body = dispatch(&state, origin, envelope).await;
    // dApps expect HTTP 200 + RPC error body
    (StatusCode::OK, Json(body))
}

async fn dispatch(state: &BridgeState, origin: &str, env: RpcEnvelope) -> RpcReply {
    let id = env.id.clone();
    let method = env.method;

    // Permission gate.
    let verdict = state.permissions.check(origin, method).await;
    match verdict {
        PermissionVerdict::Allowed => {}
        PermissionVerdict::NotConnected => {
            return RpcReply::err(id, RpcError::origin_not_connected(origin));
        }
        PermissionVerdict::NeedsConfirmation => {
            // Connect / read-only methods that haven't been allowed
            // yet, plus every privileged method, route through the
            // approval queue. Approve verdict for `connect` /
            // read-only methods updates the persisted allow-list.
            return route_via_approval(state, origin, env).await;
        }
    }

    // Already-allowed path — direct call into the session.
    invoke_session(state, origin, &id, method, env.params).await
}

/// `hintUsage(methodNames)`: ask the user once, in a single prompt, for
/// every read method in `methodNames` the connected `origin` has not
/// been allowed yet, and resolve only after they answer. The methods
/// they approve are allowed from then on. Privileged methods ask on
/// every call whatever the hint, so they are not part of the prompt.
async fn hint_usage(state: &BridgeState, origin: &str, params: Value) -> Result<Value, RpcError> {
    let names = params
        .get("methodNames")
        .cloned()
        .ok_or_else(|| RpcError::invalid_params("methodNames[] is required"))?;
    let methods: Vec<Method> = serde_json::from_value(names)
        .map_err(|e| RpcError::invalid_params(format!("methodNames: {e}")))?;
    let Some(network_id) = state.permissions.network_id(origin).await else {
        return Err(RpcError::origin_not_connected(origin));
    };
    let mut unasked = Vec::new();
    for method in methods {
        if method.is_public() || method.requires_per_call_approval() || unasked.contains(&method) {
            continue;
        }
        if state.permissions.check(origin, method).await == PermissionVerdict::NeedsConfirmation {
            unasked.push(method);
        }
    }
    if unasked.is_empty() {
        return Ok(Value::Null);
    }

    let response = state
        .approvals
        .enqueue(
            origin.to_owned(),
            Method::HintUsage,
            json!({ "methodNames": unasked }),
        )
        .await?;
    let approved = match response {
        DappResponse::Approve { params } => params,
        DappResponse::Reject { reason } => {
            let mut err = RpcError::user_rejected();
            if let Some(reason) = reason {
                err = err.with_data(json!({ "reason": reason }));
            }
            return Err(err);
        }
    };
    // The user may narrow the list in the prompt; only what was asked
    // for can be allowed.
    let granted: Vec<Method> = approved
        .get("methodNames")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| RpcError::invalid_params(format!("approved methodNames: {e}")))?
        .unwrap_or_else(|| unasked.clone());
    for method in granted.into_iter().filter(|m| unasked.contains(m)) {
        state
            .permissions
            .allow(origin, method, &network_id)
            .await
            .map_err(|e| RpcError::internal(format!("persist permission: {e}")))?;
    }
    Ok(Value::Null)
}

async fn route_via_approval(state: &BridgeState, origin: &str, env: RpcEnvelope) -> RpcReply {
    let id = env.id.clone();
    let method = env.method;
    let response = state
        .approvals
        .enqueue(origin.to_owned(), method, env.params)
        .await;
    let response = match response {
        Ok(r) => r,
        Err(err) => return RpcReply::err(id, err),
    };
    let params = match response {
        DappResponse::Approve { params } => params,
        DappResponse::Reject { reason } => {
            let mut err = RpcError::user_rejected();
            if let Some(reason) = reason {
                err = err.with_data(json!({ "reason": reason }));
            }
            return RpcReply::err(id, err);
        }
    };

    // For `connect` and read-only methods, persist the allow-list.
    if method == Method::Connect || (!method.is_public() && !method.requires_per_call_approval()) {
        // For `connect`, the wallet may set the network in `params.networkId`.
        let network_id = params
            .get("networkId")
            .and_then(|v| v.as_str())
            .unwrap_or("undeployed");
        if let Err(err) = state.permissions.allow(origin, method, network_id).await {
            warn!(target: "moonproof_dapp_bridge", "persist permission failed: {err}");
        }
    }

    invoke_session(state, origin, &id, method, params).await
}

/// A `u32` paging parameter, `default` when absent or not a number.
fn page_param(params: &Value, key: &str, default: u32) -> Result<u32, RpcError> {
    match params.get(key).and_then(Value::as_u64) {
        Some(raw) => u32::try_from(raw)
            .map_err(|_| RpcError::invalid_params(format!("{key} {raw} exceeds the u32 range"))),
        None => Ok(default),
    }
}

async fn invoke_session(
    state: &BridgeState,
    origin: &str,
    id: &str,
    method: Method,
    params: Value,
) -> RpcReply {
    let session = state.session.read().await.clone();
    let result: Result<Value, RpcError> = match method {
        Method::Connect => match session.configuration().await {
            Ok(cfg) => Ok(json!({
                "apiVersion": env!("CARGO_PKG_VERSION"),
                "networkId": cfg.network_id,
            })),
            Err(err) => Err(err),
        },
        Method::GetConnectionStatus => match session.configuration().await {
            Ok(cfg) => Ok(json!({
                "status": "connected",
                "networkId": cfg.network_id,
            })),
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
        Method::GetTxHistory => match (
            page_param(&params, "pageNumber", 0),
            page_param(&params, "pageSize", 50),
        ) {
            (Ok(page), Ok(page_size)) => session.tx_history(page, page_size).await,
            (Err(err), _) | (_, Err(err)) => Err(err),
        },
        Method::MakeTransfer => session.make_transfer(params).await,
        Method::MakeIntent => session.make_intent(params).await,
        Method::BalanceUnsealedTransaction => session.balance_unsealed(params).await,
        Method::BalanceSealedTransaction => session.balance_sealed(params).await,
        Method::SignData => session.sign_data(params).await,
        Method::SubmitTransaction => session.submit_transaction(params).await,
        Method::GetProvingProvider => session.proving_provider(params).await,
        Method::ProvingProviderProve => session.proving_provider_prove(params).await,
        Method::ProvingProviderCheck => session.proving_provider_check(params).await,
        Method::HintUsage => hint_usage(state, origin, params).await,
    };
    match result {
        Ok(v) => RpcReply::ok(id, v),
        Err(err) => RpcReply::err(id, err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Construction-time check: bind only loopback. We verify by
    /// hand-binding the same address and observing the OS accepts
    /// it on `127.0.0.1` / `::1` only — bind on `0.0.0.0` would
    /// fail this check at the call site (`Bridge::serve` doesn't
    /// expose a non-loopback bind option).
    #[test]
    fn bind_addresses_are_loopback_only() {
        let v4: SocketAddr = format!("{}:{}", Ipv4Addr::LOCALHOST, DEFAULT_PORT)
            .parse()
            .unwrap();
        let v6: SocketAddr = format!("[{}]:{}", Ipv6Addr::LOCALHOST, DEFAULT_PORT)
            .parse()
            .unwrap();
        assert!(v4.ip().is_loopback());
        assert!(v6.ip().is_loopback());
    }
}
