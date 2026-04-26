#![deny(clippy::all)]

//! Moonproof native-indexer — NAPI-RS bindings for the
//! [`moonproof_indexer_client`] crate.
//!
//! Exposes the read-only HTTP indexer client. Subscriptions
//! (websocket-based GraphQL streams) are out of scope for this
//! initial cut — they need a more involved JS↔Rust async-iterator
//! bridge. Hosts that need subscriptions should use the UniFFI
//! surface in `crates/ffi-uniffi/src/indexer_subscriptions.rs`,
//! which returns each tick via a polling-style `next()` method.

use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider};
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// IndexerClient
// ============================================================================

/// HTTP indexer client. Construct with the indexer's HTTP base URL
/// (e.g. `http://localhost:8088`) or the full GraphQL URL — the
/// client appends `/api/v4/graphql` if missing.
#[napi]
pub struct IndexerClient {
    inner: HttpIndexerClient,
}

#[napi]
impl IndexerClient {
    /// Build a client pointed at the given indexer URL.
    #[napi(constructor)]
    pub fn new(base_url: String) -> Result<Self> {
        let inner =
            HttpIndexerClient::new(&base_url).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Fetch the chain block at the given offset (height or hash).
    /// Pass `null` to get the chain tip.
    ///
    /// Returns the block's metadata serialized to JSON. The full
    /// typed `Block` shape lives in
    /// `moonproof_indexer_client::types::Block`; serializing here
    /// keeps the NAPI surface flat. Callers can `JSON.parse` and
    /// access fields directly.
    #[napi]
    pub async fn block_json(&self, height: Option<u32>) -> Result<Option<String>> {
        use moonproof_indexer_client::BlockOffset;
        let offset = height.map(|h| BlockOffset::Height(i64::from(h)));
        let block = self
            .inner
            .block(offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        match block {
            None => Ok(None),
            Some(b) => Ok(Some(serde_json::to_string(&b).map_err(|e| {
                Error::from_reason(format!("serialize block: {e}"))
            })?)),
        }
    }

    /// Fetch the latest block's height, or `null` if the chain has
    /// no blocks yet (genesis-only state).
    #[napi]
    pub async fn latest_block_height(&self) -> Result<Option<u32>> {
        let block = self
            .inner
            .block(None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(block.and_then(|b| u32::try_from(b.height).ok()))
    }
}

// ============================================================================
// Crate-level metadata
// ============================================================================

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
