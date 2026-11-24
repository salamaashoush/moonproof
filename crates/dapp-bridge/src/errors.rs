//! JSON-RPC error codes + types used by the bridge.

use serde::{Deserialize, Serialize};

/// JSON-RPC 2.0 standard error codes plus dApp-bridge specific ones.
/// We don't strictly speak JSON-RPC 2.0 (the envelope is simpler) but
/// reusing the code numbering keeps logs / dashboards intelligible.
pub mod code {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;

    /// User pressed "Reject" on the approval modal.
    pub const USER_REJECTED: i32 = -32001;
    /// Origin not connected — dApp must call `connect` first.
    pub const ORIGIN_NOT_CONNECTED: i32 = -32002;
    /// Wallet is locked. dApp should retry after the user unlocks.
    pub const WALLET_LOCKED: i32 = -32003;
    /// Replayed `id` for the same origin within the LRU window.
    pub const DUPLICATE_REQUEST: i32 = -32004;
    /// User did not respond to the modal within the timeout.
    pub const APPROVAL_TIMEOUT: i32 = -32005;
    /// No active wallet session at all (sign-out state).
    pub const NO_SESSION: i32 = -32006;
    /// The request is well-formed but the wallet's balance cannot cover
    /// it — dapp-connector-api 4.1's `InsufficientFunds`, distinct from
    /// an invalid request.
    pub const INSUFFICIENT_FUNDS: i32 = -32007;
}

/// Re-export for ergonomics — callers typically `use RpcErrorCode::*`.
pub use code as RpcErrorCode;

#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error)]
#[error("rpc error {code}: {message}")]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data: Option<serde_json::Value>,
}

impl RpcError {
    #[must_use]
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    #[must_use]
    pub fn with_data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }

    #[must_use]
    pub fn user_rejected() -> Self {
        Self::new(code::USER_REJECTED, "User rejected the request")
    }

    #[must_use]
    pub fn wallet_locked() -> Self {
        Self::new(code::WALLET_LOCKED, "Wallet is locked")
    }

    #[must_use]
    pub fn no_session() -> Self {
        Self::new(code::NO_SESSION, "No active wallet session")
    }

    #[must_use]
    pub fn origin_not_connected(origin: &str) -> Self {
        Self::new(
            code::ORIGIN_NOT_CONNECTED,
            format!("Origin {origin} has not called `connect`"),
        )
    }

    #[must_use]
    pub fn approval_timeout(secs: u64) -> Self {
        Self::new(
            code::APPROVAL_TIMEOUT,
            format!("Approval timed out after {secs}s"),
        )
    }

    #[must_use]
    pub fn duplicate(id: &str) -> Self {
        Self::new(
            code::DUPLICATE_REQUEST,
            format!("Request id `{id}` was replayed"),
        )
    }

    #[must_use]
    pub fn invalid_params(msg: impl Into<String>) -> Self {
        Self::new(code::INVALID_PARAMS, msg)
    }

    #[must_use]
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(code::INTERNAL_ERROR, msg)
    }

    #[must_use]
    pub fn insufficient_funds(msg: impl Into<String>) -> Self {
        Self::new(code::INSUFFICIENT_FUNDS, msg)
    }
}

impl From<anyhow::Error> for RpcError {
    fn from(err: anyhow::Error) -> Self {
        RpcError::internal(err.to_string())
    }
}
