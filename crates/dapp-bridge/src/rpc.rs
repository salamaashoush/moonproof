//! JSON-RPC envelope + method enum mirroring `WalletConnectedAPI`.
//!
//! The wire format is `POST /rpc` with body:
//!
//! ```json
//! { "id": "<string>", "method": "<string>", "params": <object>, "origin": "<string>" }
//! ```
//!
//! Origin is conveyed both as a header (`X-Moonproof-Origin`) and as
//! a body field — the header is the canonical source; the body field
//! is informational so server-side logs can capture it without
//! replaying the request.
//!
//! Reply: `RpcReply` — either `{ id, result }` or `{ id, error }`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::errors::RpcError;

/// Method names match `WalletConnectedAPI` exactly. The `connect` /
/// `getConnectionStatus` / `getConfiguration` / `getProvingProvider`
/// methods come from the `InitialAPI` / `ConnectedAPI` surfaces.
///
/// We deserialize via `#[serde(rename_all = "camelCase")]` so the
/// wire matches `@midnight-ntwrk/dapp-connector-api` byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    // Connection / metadata.
    Connect,
    GetConnectionStatus,
    GetConfiguration,

    // Read-only — gated by per-origin first-use prompt.
    GetShieldedBalances,
    GetUnshieldedBalances,
    GetDustBalance,
    GetShieldedAddresses,
    GetUnshieldedAddress,
    GetDustAddress,
    GetTxHistory,

    // Privileged — every call pops the approval modal.
    MakeTransfer,
    MakeIntent,
    BalanceUnsealedTransaction,
    BalanceSealedTransaction,
    SignData,
    SubmitTransaction,

    // Capability handle — first call gates per-origin; subsequent
    // `prove` / `check` invocations on the returned handle stay open.
    GetProvingProvider,

    /// Generate a proof using the wallet's in-process prover. Routed
    /// through the same allow-list as `getProvingProvider` (see
    /// [`Method::is_public`] / [`Method::requires_per_call_approval`]).
    /// Params: `{ preimage: base64, keyLocation: str,
    /// overwriteBindingInput?: decimal-string }`. Returns base64
    /// proof bytes.
    ProvingProviderProve,

    /// Check a proof preimage against the wallet's prover.
    /// Params: `{ preimage: base64, keyLocation: str }`.
    /// Returns a JSON array of either `null` or stringified
    /// `bigint` per circuit input.
    ProvingProviderCheck,

    // Permission preflight. Honored by surfacing a single batched
    // prompt for read-only methods listed in `params.methodNames`.
    HintUsage,
}

impl Method {
    /// `true` if every invocation must show the approval modal —
    /// even when the origin has previously connected.
    #[must_use]
    pub fn requires_per_call_approval(self) -> bool {
        matches!(
            self,
            Self::MakeTransfer
                | Self::MakeIntent
                | Self::BalanceUnsealedTransaction
                | Self::BalanceSealedTransaction
                | Self::SignData
                | Self::SubmitTransaction
        )
    }

    /// `true` if the method needs no auth gate at all (open after
    /// `connect` succeeds).
    #[must_use]
    pub fn is_public(self) -> bool {
        matches!(
            self,
            Self::GetConnectionStatus
                | Self::GetConfiguration
                | Self::HintUsage
                | Self::ProvingProviderProve
                | Self::ProvingProviderCheck
        )
    }
}

/// Inbound request envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcEnvelope {
    pub id: String,
    pub method: Method,
    #[serde(default)]
    pub params: Value,
    /// Mirror of the `X-Moonproof-Origin` header, kept for audit
    /// logs. The header is authoritative.
    #[serde(default)]
    pub origin: Option<String>,
}

/// Outbound reply envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcReply {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<RpcError>,
}

impl RpcReply {
    #[must_use]
    pub fn ok(id: impl Into<String>, value: Value) -> Self {
        Self {
            id: id.into(),
            result: Some(value),
            error: None,
        }
    }

    #[must_use]
    pub fn err(id: impl Into<String>, error: RpcError) -> Self {
        Self {
            id: id.into(),
            result: None,
            error: Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_round_trip_camel_case() {
        let json = serde_json::to_string(&Method::MakeTransfer).unwrap();
        assert_eq!(json, "\"makeTransfer\"");
        let back: Method = serde_json::from_str("\"submitTransaction\"").unwrap();
        assert_eq!(back, Method::SubmitTransaction);
    }

    #[test]
    fn per_call_approval_classification() {
        assert!(Method::MakeTransfer.requires_per_call_approval());
        assert!(Method::SignData.requires_per_call_approval());
        assert!(!Method::GetConnectionStatus.requires_per_call_approval());
        assert!(!Method::GetUnshieldedAddress.requires_per_call_approval());
    }

    #[test]
    fn envelope_parses_minimal_payload() {
        let env: RpcEnvelope = serde_json::from_str(
            r#"{"id":"x1","method":"getUnshieldedAddress","params":{}}"#,
        )
        .unwrap();
        assert_eq!(env.id, "x1");
        assert_eq!(env.method, Method::GetUnshieldedAddress);
    }
}
