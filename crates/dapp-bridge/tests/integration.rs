//! End-to-end HTTP integration tests against a running bridge.
//!
//! These tests bind ephemeral ports (`bind_v4 = Some(0)`) so they
//! can run in parallel without colliding with a real wallet on
//! 6301.

use std::sync::Arc;
use std::time::Duration;

use moonproof_dapp_bridge::approval::{ApprovalQueue, DappResponse};
use moonproof_dapp_bridge::errors::code;
use moonproof_dapp_bridge::permissions::PermissionStore;
use moonproof_dapp_bridge::rpc::{Method, RpcEnvelope, RpcReply};
use moonproof_dapp_bridge::server::{Bridge, BridgeConfig, ORIGIN_HEADER};
use moonproof_dapp_bridge::session::{DappSession, NoSession, SessionConfiguration};
use serde_json::{json, Value};

struct StubSession;

#[async_trait::async_trait]
impl DappSession for StubSession {
    async fn configuration(
        &self,
    ) -> Result<SessionConfiguration, moonproof_dapp_bridge::errors::RpcError> {
        Ok(SessionConfiguration {
            indexer_uri: "https://indexer.test".into(),
            indexer_ws_uri: "wss://indexer.test".into(),
            substrate_node_uri: "wss://node.test".into(),
            network_id: "undeployed".into(),
        })
    }
    async fn shielded_balances(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({}))
    }
    async fn unshielded_balances(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({}))
    }
    async fn dust_balance(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"cap":"0","balance":"0"}))
    }
    async fn shielded_addresses(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({}))
    }
    async fn unshielded_address(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"unshieldedAddress":"mn_addr_undeployed1example"}))
    }
    async fn dust_address(&self) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"dustAddress":"mn_dust_undeployed1example"}))
    }
    async fn tx_history(
        &self,
        _: u32,
        _: u32,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!([]))
    }
    async fn make_transfer(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"tx":"deadbeef"}))
    }
    async fn make_intent(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"tx":"deadbeef"}))
    }
    async fn balance_unsealed(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"tx":"deadbeef"}))
    }
    async fn balance_sealed(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"tx":"deadbeef"}))
    }
    async fn sign_data(&self, _: Value) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"data":"00","signature":"01","verifyingKey":"02"}))
    }
    async fn submit_transaction(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!(null))
    }
    async fn proving_provider(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"handleId":"prov-1"}))
    }
    async fn proving_provider_prove(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!({"proof":""}))
    }
    async fn proving_provider_check(
        &self,
        _: Value,
    ) -> Result<Value, moonproof_dapp_bridge::errors::RpcError> {
        Ok(json!([]))
    }
}

async fn boot_with(session: Arc<dyn DappSession>) -> (u16, ApprovalQueue, PermissionStore) {
    let approvals = ApprovalQueue::with_timeout(Duration::from_secs(2));
    let path = std::env::temp_dir().join(format!(
        "moonproof-bridge-test-{}.json",
        uuid::Uuid::new_v4()
    ));
    let permissions = PermissionStore::open(path).await.unwrap();
    let bridge = Bridge::new(session, approvals.clone(), permissions.clone());
    let app = bridge.router();

    // Bind an ephemeral port — `axum::serve` doesn't expose the
    // listener's local addr, so we bind explicitly here.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    // Suppress unused-warning on bridge config
    let _ = BridgeConfig::default();
    (port, approvals, permissions)
}

#[tokio::test]
async fn missing_origin_header_returns_403() {
    let (port, _, _) = boot_with(Arc::new(StubSession)).await;
    let resp = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/rpc"))
        .json(&json!({"id":"1","method":"getConnectionStatus","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
}

#[tokio::test]
async fn connect_then_read_method_round_trip() {
    let (port, approvals, _) = boot_with(Arc::new(StubSession)).await;
    let url = format!("http://127.0.0.1:{port}/rpc");
    let client = reqwest::Client::new();

    // First "connect" needs approval. Spawn a watcher that auto-approves.
    let mut sub = approvals.subscribe();
    let approver = tokio::spawn({
        let approvals = approvals.clone();
        async move {
            // 1st: connect
            let req = sub.recv().await.unwrap();
            approvals
                .resolve(
                    &req.pending_id,
                    DappResponse::Approve {
                        params: json!({"networkId":"undeployed"}),
                    },
                )
                .await
                .unwrap();
            // 2nd: getUnshieldedAddress (first time → confirm)
            let req = sub.recv().await.unwrap();
            approvals
                .resolve(
                    &req.pending_id,
                    DappResponse::Approve {
                        params: req.params.clone(),
                    },
                )
                .await
                .unwrap();
        }
    });

    // connect
    let r: RpcReply = client
        .post(&url)
        .header(ORIGIN_HEADER, "https://x.test")
        .json(&RpcEnvelope {
            id: "c1".into(),
            method: Method::Connect,
            params: json!({}),
            origin: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r.id, "c1");
    assert!(r.error.is_none(), "error: {:?}", r.error);
    assert_eq!(
        r.result.as_ref().unwrap().get("networkId").unwrap(),
        "undeployed"
    );

    // getUnshieldedAddress
    let r: RpcReply = client
        .post(&url)
        .header(ORIGIN_HEADER, "https://x.test")
        .json(&RpcEnvelope {
            id: "g1".into(),
            method: Method::GetUnshieldedAddress,
            params: json!({}),
            origin: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r.id, "g1");
    assert!(r.error.is_none(), "error: {:?}", r.error);
    assert_eq!(
        r.result.as_ref().unwrap().get("unshieldedAddress").unwrap(),
        "mn_addr_undeployed1example"
    );

    approver.await.unwrap();
}

#[tokio::test]
async fn user_reject_yields_user_rejected_code() {
    let (port, approvals, _) = boot_with(Arc::new(StubSession)).await;
    let mut sub = approvals.subscribe();
    let url = format!("http://127.0.0.1:{port}/rpc");
    let client = reqwest::Client::new();
    let approvals2 = approvals.clone();
    tokio::spawn(async move {
        let req = sub.recv().await.unwrap();
        approvals2
            .reject(&req.pending_id, Some("nope".into()))
            .await
            .unwrap();
    });

    let r: RpcReply = client
        .post(&url)
        .header(ORIGIN_HEADER, "https://x.test")
        .json(&RpcEnvelope {
            id: "c1".into(),
            method: Method::Connect,
            params: json!({}),
            origin: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let err = r.error.expect("expected error");
    assert_eq!(err.code, code::USER_REJECTED);
}

#[tokio::test]
async fn no_session_locks_privileged_methods_with_clear_error() {
    let (port, approvals, _) = boot_with(Arc::new(NoSession)).await;
    let mut sub = approvals.subscribe();
    let approvals2 = approvals.clone();
    tokio::spawn(async move {
        // connect approved
        let req = sub.recv().await.unwrap();
        approvals2
            .resolve(
                &req.pending_id,
                DappResponse::Approve {
                    params: json!({"networkId":"undeployed"}),
                },
            )
            .await
            .unwrap();
    });

    let url = format!("http://127.0.0.1:{port}/rpc");
    let client = reqwest::Client::new();

    let r: RpcReply = client
        .post(&url)
        .header(ORIGIN_HEADER, "https://x.test")
        .json(&RpcEnvelope {
            id: "c1".into(),
            method: Method::Connect,
            params: json!({}),
            origin: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let err = r.error.expect("connect against NoSession should error");
    assert_eq!(err.code, code::NO_SESSION);
}

async fn call(port: u16, method: Method, params: Value) -> RpcReply {
    reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/rpc"))
        .header(ORIGIN_HEADER, "https://hint.test")
        .json(&RpcEnvelope {
            id: "h".into(),
            method,
            params,
            origin: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn hint_usage_asks_once_for_the_reads_not_yet_allowed() {
    let (port, approvals, permissions) = boot_with(Arc::new(StubSession)).await;
    permissions
        .allow("https://hint.test", Method::Connect, "undeployed")
        .await
        .unwrap();
    let mut sub = approvals.subscribe();
    let asked = tokio::spawn({
        let approvals = approvals.clone();
        async move {
            let req = sub.recv().await.unwrap();
            approvals
                .resolve(
                    &req.pending_id,
                    DappResponse::Approve {
                        params: json!({ "methodNames": ["getUnshieldedAddress"] }),
                    },
                )
                .await
                .unwrap();
            (req.method, req.params)
        }
    });

    let reply = call(
        port,
        Method::HintUsage,
        json!({ "methodNames": [
            "getUnshieldedAddress", "getDustBalance", "makeTransfer", "getConfiguration"
        ] }),
    )
    .await;

    assert!(reply.error.is_none(), "{:?}", reply.error);
    assert!(
        reply.result.unwrap_or(Value::Null).is_null(),
        "hintUsage resolves to void"
    );
    let (method, params) = asked.await.unwrap();
    assert_eq!(method, Method::HintUsage);
    assert_eq!(
        params,
        json!({ "methodNames": ["getUnshieldedAddress", "getDustBalance"] }),
        "privileged and public methods are not part of the prompt"
    );
    assert_eq!(
        permissions
            .check("https://hint.test", Method::GetUnshieldedAddress)
            .await,
        moonproof_dapp_bridge::PermissionVerdict::Allowed
    );
    assert_eq!(
        permissions
            .check("https://hint.test", Method::GetDustBalance)
            .await,
        moonproof_dapp_bridge::PermissionVerdict::NeedsConfirmation,
        "the user narrowed the grant to one method"
    );
}

#[tokio::test]
async fn hint_usage_for_allowed_reads_resolves_without_a_prompt() {
    let (port, approvals, permissions) = boot_with(Arc::new(StubSession)).await;
    for method in [Method::Connect, Method::GetDustBalance] {
        permissions
            .allow("https://hint.test", method, "undeployed")
            .await
            .unwrap();
    }
    let mut sub = approvals.subscribe();

    let reply = call(
        port,
        Method::HintUsage,
        json!({ "methodNames": ["getDustBalance", "signData"] }),
    )
    .await;

    assert!(reply.error.is_none(), "{:?}", reply.error);
    assert!(sub.try_recv().is_err(), "nothing was left to ask");
}

#[tokio::test]
async fn hint_usage_needs_a_connected_origin_and_known_method_names() {
    let (port, _, permissions) = boot_with(Arc::new(StubSession)).await;
    let reply = call(
        port,
        Method::HintUsage,
        json!({ "methodNames": ["getDustBalance"] }),
    )
    .await;
    assert_eq!(reply.error.unwrap().code, code::ORIGIN_NOT_CONNECTED);

    permissions
        .allow("https://hint.test", Method::Connect, "undeployed")
        .await
        .unwrap();
    let reply = call(
        port,
        Method::HintUsage,
        json!({ "methodNames": ["mintTokens"] }),
    )
    .await;
    assert_eq!(reply.error.unwrap().code, code::INVALID_PARAMS);
}

#[tokio::test]
async fn a_rejected_hint_rejects_the_promise() {
    let (port, approvals, permissions) = boot_with(Arc::new(StubSession)).await;
    permissions
        .allow("https://hint.test", Method::Connect, "undeployed")
        .await
        .unwrap();
    let mut sub = approvals.subscribe();
    tokio::spawn({
        let approvals = approvals.clone();
        async move {
            let req = sub.recv().await.unwrap();
            approvals.reject(&req.pending_id, None).await.unwrap();
        }
    });

    let reply = call(
        port,
        Method::HintUsage,
        json!({ "methodNames": ["getShieldedBalances"] }),
    )
    .await;

    assert_eq!(reply.error.unwrap().code, code::USER_REJECTED);
    assert_eq!(
        permissions
            .check("https://hint.test", Method::GetShieldedBalances)
            .await,
        moonproof_dapp_bridge::PermissionVerdict::NeedsConfirmation
    );
}

#[tokio::test]
async fn healthz_reports_lock_state_and_pna_header() {
    let (unlocked_port, _, _) = boot_with(Arc::new(StubSession)).await;
    let client = reqwest::Client::new();

    let resp = client
        .get(format!("http://127.0.0.1:{unlocked_port}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("access-control-allow-private-network")
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["locked"], false);
    assert_eq!(body["networkId"], "undeployed");

    // Locked wallet (`NoSession`) reports locked=true without leaking data.
    let (locked_port, _, _) = boot_with(Arc::new(NoSession)).await;
    let resp = client
        .get(format!("http://127.0.0.1:{locked_port}/healthz"))
        .send()
        .await
        .unwrap();
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["locked"], true);
    assert!(body["networkId"].is_null());
}
