//! Approval queue — the bridge enqueues every privileged request,
//! the wallet UI subscribes, the user resolves with Approve / Reject.
//!
//! ## Wire model
//!
//! - Each privileged call mints a `pending_id` (UUID v4).
//! - `DappRequest { pending_id, origin, method, params }` is pushed
//!   onto a `tokio::sync::broadcast::Sender<DappRequest>`. Every
//!   active subscriber (typically just the wallet UI's frb stream)
//!   receives it.
//! - The HTTP handler holds a `tokio::sync::oneshot::Receiver` for
//!   the result; the wallet calls `resolve(pending_id, response)`
//!   (or `reject(pending_id, error)`) which sends back through the
//!   matching oneshot.
//! - A timeout (default 5 min) auto-rejects with
//!   [`crate::errors::RpcError::approval_timeout`].
//!
//! Subscribers / unsubscribers are cheap — broadcast keeps a ring
//! buffer; if the wallet UI is briefly disconnected, lagged
//! receivers see the standard "lagged" error and the UI re-syncs by
//! calling `pending_list()` to drain in-flight requests.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use moonproof_utils::EventBus;
use tokio::sync::{broadcast, oneshot, Mutex};
use uuid::Uuid;

use crate::errors::RpcError;
use crate::rpc::Method;

/// Default time the bridge waits for Approve / Reject before it
/// auto-rejects with `APPROVAL_TIMEOUT`.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

/// What gets handed to the Flutter UI for each privileged call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DappRequest {
    /// Server-minted handle. The wallet uses this to call back
    /// `resolve` / `reject`.
    pub pending_id: String,
    /// dApp origin (`https://example.com` or `chrome-extension://<id>`).
    pub origin: String,
    /// One of [`Method`] — typed for the UI so it can render a
    /// per-method approval card without re-parsing.
    pub method: Method,
    /// Raw `params` from the JSON-RPC envelope. The UI decodes the
    /// shape it expects per method (e.g. `MakeTransfer` →
    /// `{ desiredOutputs, options }`).
    pub params: Value,
    /// Wall-clock the request landed at (RFC3339). Used by the UI
    /// to show "received N seconds ago".
    pub received_at: String,
}

/// What the UI sends back on Approve. The bridge passes this through
/// to the [`crate::session::DappSession`] handler — the wallet may
/// override `params` at approval time (e.g. user edits the fee).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DappResponse {
    /// User approved. `params` may be unchanged from the request, or
    /// edited (e.g. the user picked a different fee). The bridge
    /// hands these to the session method directly.
    Approve { params: Value },
    /// User rejected. Bridge replies to the dApp with
    /// `RpcError::user_rejected`.
    Reject { reason: Option<String> },
}

/// Shared state for the approval pump. Cheap to clone (everything is
/// Arc-internally). One queue per running bridge.
#[derive(Clone)]
pub struct ApprovalQueue {
    inner: Arc<ApprovalInner>,
}

struct ApprovalInner {
    /// Broadcast feed every UI subscriber listens to. Ring buffer
    /// sized so a brief UI pause won't drop messages. Built on the
    /// shared [`moonproof_utils::EventBus`] primitive.
    feed: EventBus<DappRequest>,
    /// Pending → oneshot map. The bridge looks up the oneshot when
    /// the UI calls `resolve` / `reject`.
    pending: Mutex<HashMap<String, oneshot::Sender<DappResponse>>>,
    /// Wall-clock for `DappRequest::received_at`.
    clock: Box<dyn Fn() -> chrono::DateTime<chrono::Utc> + Send + Sync>,
    timeout: Duration,
}

impl ApprovalQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::with_timeout(DEFAULT_APPROVAL_TIMEOUT)
    }

    #[must_use]
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            inner: Arc::new(ApprovalInner {
                feed: EventBus::with_capacity(64),
                pending: Mutex::new(HashMap::new()),
                clock: Box::new(chrono::Utc::now),
                timeout,
            }),
        }
    }

    /// Flutter UI subscribes here to drive the approval modal.
    /// Lagged receivers see the standard `RecvError::Lagged` and
    /// should reconcile via [`Self::pending_list`].
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<DappRequest> {
        self.inner.feed.subscribe()
    }

    /// Snapshot of every request the bridge is currently awaiting
    /// approval on. Used by the UI to recover from a lagged broadcast
    /// (e.g. after a hot restart of the wallet during a pending
    /// request).
    pub async fn pending_list(&self) -> Vec<String> {
        self.inner.pending.lock().await.keys().cloned().collect()
    }

    /// Push a request onto the queue and await the user's verdict.
    /// Times out per [`Self::timeout`].
    pub async fn enqueue(
        &self,
        origin: String,
        method: Method,
        params: Value,
    ) -> Result<DappResponse, RpcError> {
        let pending_id = Uuid::new_v4().to_string();
        let received_at = (self.inner.clock)().to_rfc3339();
        let request = DappRequest {
            pending_id: pending_id.clone(),
            origin,
            method,
            params,
            received_at,
        };

        let (tx, rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .await
            .insert(pending_id.clone(), tx);

        // Surface to subscribers. If nobody is listening, the
        // request still sits in `pending` — the user might be
        // interactive within the timeout.
        self.inner.feed.publish(request);

        let timeout = self.inner.timeout;
        let inner = self.inner.clone();
        let id_for_cleanup = pending_id.clone();
        tokio::select! {
            biased;
            verdict = rx => {
                inner.pending.lock().await.remove(&id_for_cleanup);
                verdict.map_err(|_| RpcError::internal("approval channel dropped"))
            }
            () = tokio::time::sleep(timeout) => {
                inner.pending.lock().await.remove(&id_for_cleanup);
                Err(RpcError::approval_timeout(timeout.as_secs()))
            }
        }
    }

    /// Wallet UI calls this when the user taps Approve.
    pub async fn resolve(&self, pending_id: &str, response: DappResponse) -> Result<(), RpcError> {
        let mut map = self.inner.pending.lock().await;
        let Some(tx) = map.remove(pending_id) else {
            return Err(RpcError::internal(format!(
                "no pending request `{pending_id}`"
            )));
        };
        tx.send(response)
            .map_err(|_| RpcError::internal("dApp connection dropped before approval"))
    }

    /// Convenience for "user tapped Reject".
    pub async fn reject(&self, pending_id: &str, reason: Option<String>) -> Result<(), RpcError> {
        self.resolve(pending_id, DappResponse::Reject { reason }).await
    }
}

impl Default for ApprovalQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn enqueue_then_approve() {
        let q = ApprovalQueue::with_timeout(Duration::from_secs(2));
        let mut sub = q.subscribe();

        let q2 = q.clone();
        let task = tokio::spawn(async move {
            q2.enqueue(
                "https://x.test".into(),
                Method::SubmitTransaction,
                json!({"tx":"deadbeef"}),
            )
            .await
        });

        let req = sub.recv().await.unwrap();
        q.resolve(
            &req.pending_id,
            DappResponse::Approve { params: req.params.clone() },
        )
        .await
        .unwrap();

        let verdict = task.await.unwrap().unwrap();
        match verdict {
            DappResponse::Approve { params } => assert_eq!(params, json!({"tx":"deadbeef"})),
            DappResponse::Reject { .. } => panic!("expected approve"),
        }
    }

    #[tokio::test]
    async fn enqueue_times_out() {
        let q = ApprovalQueue::with_timeout(Duration::from_millis(50));
        let err = q
            .enqueue(
                "https://x.test".into(),
                Method::SignData,
                json!({}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, crate::errors::code::APPROVAL_TIMEOUT);
    }

    #[tokio::test]
    async fn reject_replies() {
        let q = ApprovalQueue::with_timeout(Duration::from_secs(2));
        let mut sub = q.subscribe();
        let q2 = q.clone();
        let task = tokio::spawn(async move {
            q2.enqueue(
                "https://x.test".into(),
                Method::SignData,
                json!({}),
            )
            .await
        });
        let req = sub.recv().await.unwrap();
        q.reject(&req.pending_id, Some("nope".into())).await.unwrap();
        let v = task.await.unwrap().unwrap();
        match v {
            DappResponse::Reject { reason } => assert_eq!(reason.as_deref(), Some("nope")),
            DappResponse::Approve { .. } => panic!("expected reject"),
        }
    }
}
