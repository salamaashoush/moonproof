//! Trait the wallet implements so the bridge can call into the
//! active session without coupling to `crates/wallet`. Tests stub it.
//!
//! Each method maps 1:1 to a [`crate::rpc::Method`] that doesn't go
//! through the approval queue (read-only methods + the inverse side
//! of approved actions). The bridge passes the *raw* parameter
//! `serde_json::Value` straight through — the wallet implementation
//! is responsible for parsing the dApp-protocol shape into its
//! internal types.

use async_trait::async_trait;
use serde_json::Value;

use crate::errors::RpcError;

/// Connection-level metadata. Returned from `connect` /
/// `getConfiguration`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionConfiguration {
    pub indexer_uri: String,
    pub indexer_ws_uri: String,
    pub substrate_node_uri: String,
    pub network_id: String,
}

/// What the wallet hands to the bridge so the bridge can answer
/// reads + delegate approved writes. Lifecycle: bound to the active
/// `WalletSession` — when the session is locked / signed-out, the
/// wallet replaces the registered impl with a `LockedSession` that
/// returns [`RpcError::wallet_locked`] for every method.
#[async_trait]
pub trait DappSession: Send + Sync + 'static {
    async fn configuration(&self) -> Result<SessionConfiguration, RpcError>;
    async fn shielded_balances(&self) -> Result<Value, RpcError>;
    async fn unshielded_balances(&self) -> Result<Value, RpcError>;
    async fn dust_balance(&self) -> Result<Value, RpcError>;
    async fn shielded_addresses(&self) -> Result<Value, RpcError>;
    async fn unshielded_address(&self) -> Result<Value, RpcError>;
    async fn dust_address(&self) -> Result<Value, RpcError>;
    async fn tx_history(&self, page: u32, page_size: u32) -> Result<Value, RpcError>;

    /// Privileged. Bridge has already shown the approval modal and
    /// got an Approve verdict before reaching here.
    async fn make_transfer(&self, params: Value) -> Result<Value, RpcError>;
    async fn make_intent(&self, params: Value) -> Result<Value, RpcError>;
    async fn balance_unsealed(&self, params: Value) -> Result<Value, RpcError>;
    async fn balance_sealed(&self, params: Value) -> Result<Value, RpcError>;
    async fn sign_data(&self, params: Value) -> Result<Value, RpcError>;
    async fn submit_transaction(&self, params: Value) -> Result<Value, RpcError>;

    /// Returns the wallet's current `ProvingProvider` capability. The
    /// returned JSON is a handle the dApp uses for subsequent
    /// `prove` / `check` calls; the bridge tracks the handle and
    /// routes follow-up calls back through this trait.
    async fn proving_provider(&self, params: Value) -> Result<Value, RpcError>;

    /// Generate a proof for the supplied serialized
    /// `ProofPreimageVersioned`. Wire format matches Midnight's
    /// `/prove` endpoint: the binary preimage is wrapped in
    /// base64-encoded JSON for transport.
    async fn proving_provider_prove(&self, params: Value) -> Result<Value, RpcError>;

    /// Check a proof preimage. Same wire shape as `prove`; returns
    /// the public-input list per `ProvingProvider.check`.
    async fn proving_provider_check(&self, params: Value) -> Result<Value, RpcError>;
}

/// Default implementation used when no session is mounted. Every
/// method returns [`RpcError::no_session`] so the dApp gets a clear
/// "wallet is not running / not unlocked" signal.
pub struct NoSession;

#[async_trait]
impl DappSession for NoSession {
    async fn configuration(&self) -> Result<SessionConfiguration, RpcError> {
        Err(RpcError::no_session())
    }
    async fn shielded_balances(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn unshielded_balances(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn dust_balance(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn shielded_addresses(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn unshielded_address(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn dust_address(&self) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn tx_history(&self, _page: u32, _page_size: u32) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn make_transfer(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn make_intent(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn balance_unsealed(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn balance_sealed(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn sign_data(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn submit_transaction(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn proving_provider(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn proving_provider_prove(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
    async fn proving_provider_check(&self, _: Value) -> Result<Value, RpcError> {
        Err(RpcError::no_session())
    }
}
