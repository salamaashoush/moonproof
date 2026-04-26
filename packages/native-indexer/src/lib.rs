#![deny(clippy::all)]

//! Moonproof native-indexer — NAPI-RS bindings for the
//! [`moonproof_indexer_client`] HTTP query surface.
//!
//! Mirrors `crates/ffi-uniffi/src/{indexer,indexer_queries}.rs`.
//! Subscriptions (`indexer_subscriptions`) are out of scope for
//! this initial cut — they need a JsFunction/ThreadsafeFunction
//! bridge that's substantially more involved than the polling-style
//! `next()` Objects UniFFI uses. Hosts that need subscriptions should
//! use the UniFFI surface in `crates/ffi-uniffi`.
//!
//! Complex record types (Block, Transaction, ContractAction, etc.)
//! are returned as JSON strings — hosts `JSON.parse` to access fields
//! directly. This trades typed parity at the FFI boundary for a much
//! tighter surface (no per-field record translation per query). The
//! UniFFI surface offers fully-typed record access for hosts that
//! need it.

use moonproof_indexer_client::{
    BlockOffset as RustBlockOffset, ContractActionOffset as RustCAOffset, HttpIndexerClient,
    PublicDataProvider, TransactionOffset as RustTxOffset,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn json_ok<T: serde::Serialize + ?Sized>(value: &T, context: &'static str) -> Result<String> {
    serde_json::to_string(value).map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

fn json_opt<T: serde::Serialize>(value: Option<T>, context: &'static str) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(v) => Ok(Some(json_ok(&v, context)?)),
    }
}

// ============================================================================
// IndexerClient
// ============================================================================

/// HTTP indexer client. Construct with the indexer's HTTP base URL
/// (e.g. `http://localhost:8088`) or the full GraphQL URL.
///
/// All methods return JSON-encoded results for complex types (so
/// hosts `JSON.parse` to access fields). Simple primitives (counts,
/// block heights) come back natively.
#[napi]
pub struct IndexerClient {
    inner: HttpIndexerClient,
}

#[napi]
impl IndexerClient {
    #[napi(constructor)]
    pub fn new(base_url: String) -> Result<Self> {
        Ok(Self {
            inner: HttpIndexerClient::new(&base_url)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    // --- Block ---------------------------------------------------------------

    /// Fetch a block by height. Pass `null` to get the chain tip.
    #[napi]
    pub async fn block_by_height(&self, height: Option<i64>) -> Result<Option<String>> {
        let offset = height.map(RustBlockOffset::Height);
        let block = self
            .inner
            .block(offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(block, "block_by_height")
    }

    /// Fetch a block by hash.
    #[napi]
    pub async fn block_by_hash(&self, hash: String) -> Result<Option<String>> {
        let block = self
            .inner
            .block(Some(RustBlockOffset::Hash(hash)))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(block, "block_by_hash")
    }

    /// Fetch the chain tip block (no offset).
    #[napi]
    pub async fn block_tip(&self) -> Result<Option<String>> {
        let block = self
            .inner
            .block(None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(block, "block_tip")
    }

    /// Convenience: chain-tip height.
    #[napi]
    pub async fn latest_block_height(&self) -> Result<Option<i64>> {
        let block = self
            .inner
            .block(None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(block.map(|b| b.height))
    }

    // --- Transactions --------------------------------------------------------

    /// Fetch transactions by block hash.
    #[napi]
    pub async fn transactions_by_block_hash(&self, hash: String) -> Result<String> {
        let txs = self
            .inner
            .transactions(RustTxOffset::Hash(hash))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&txs, "transactions_by_block_hash")
    }

    /// Fetch transactions by transaction identifier (hash or id).
    #[napi]
    pub async fn transactions_by_identifier(&self, identifier: String) -> Result<String> {
        let txs = self
            .inner
            .transactions(RustTxOffset::Identifier(identifier))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&txs, "transactions_by_identifier")
    }

    // --- Contract actions ----------------------------------------------------

    /// Fetch the contract action at a specific block height.
    #[napi]
    pub async fn contract_action_by_block_height(
        &self,
        address: String,
        height: i64,
    ) -> Result<Option<String>> {
        let action = self
            .inner
            .contract_action(
                &address,
                Some(RustCAOffset::Block(RustBlockOffset::Height(height))),
            )
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(action, "contract_action_by_block_height")
    }

    /// Fetch the contract action at a specific block hash.
    #[napi]
    pub async fn contract_action_by_block_hash(
        &self,
        address: String,
        block_hash: String,
    ) -> Result<Option<String>> {
        let action = self
            .inner
            .contract_action(
                &address,
                Some(RustCAOffset::Block(RustBlockOffset::Hash(block_hash))),
            )
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(action, "contract_action_by_block_hash")
    }

    /// Fetch the contract action by tx identifier.
    #[napi]
    pub async fn contract_action_by_tx_identifier(
        &self,
        address: String,
        identifier: String,
    ) -> Result<Option<String>> {
        let action = self
            .inner
            .contract_action(
                &address,
                Some(RustCAOffset::Transaction(RustTxOffset::Identifier(
                    identifier,
                ))),
            )
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(action, "contract_action_by_tx_identifier")
    }

    /// Fetch the latest contract action for the given contract.
    #[napi]
    pub async fn contract_action_latest(
        &self,
        address: String,
    ) -> Result<Option<String>> {
        let action = self
            .inner
            .contract_action(&address, None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(action, "contract_action_latest")
    }

    // --- Merkle tree updates -------------------------------------------------

    /// Fetch a collapsed Merkle tree update over `[start_index, end_index)`
    /// for the zswap commitment tree.
    #[napi]
    pub async fn zswap_merkle_tree_collapsed_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<String> {
        let update = self
            .inner
            .zswap_merkle_tree_collapsed_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&update, "zswap_merkle_tree_collapsed_update")
    }

    /// Same shape, dust commitment tree.
    #[napi]
    pub async fn dust_commitment_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<String> {
        let update = self
            .inner
            .dust_commitment_merkle_tree_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&update, "dust_commitment_merkle_tree_update")
    }

    /// Same shape, dust generation tree.
    #[napi]
    pub async fn dust_generation_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<String> {
        let update = self
            .inner
            .dust_generation_merkle_tree_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&update, "dust_generation_merkle_tree_update")
    }

    // --- Dust queries --------------------------------------------------------

    /// Dust generation status for the given Cardano reward addresses.
    #[napi]
    pub async fn dust_generation_status(
        &self,
        cardano_reward_addresses: Vec<String>,
    ) -> Result<String> {
        let status = self
            .inner
            .dust_generation_status(cardano_reward_addresses)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&status, "dust_generation_status")
    }

    /// Dust generations for the given Cardano reward addresses.
    #[napi]
    pub async fn dust_generations(
        &self,
        cardano_reward_addresses: Vec<String>,
    ) -> Result<String> {
        let result = self
            .inner
            .dust_generations(cardano_reward_addresses)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "dust_generations")
    }

    // --- Governance + SPO + epoch queries -----------------------------------

    /// History of `dParameter` changes recorded on chain.
    #[napi]
    pub async fn d_parameter_history(&self) -> Result<String> {
        let history = self
            .inner
            .d_parameter_history()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&history, "d_parameter_history")
    }

    /// History of terms-and-conditions hash changes.
    #[napi]
    pub async fn terms_and_conditions_history(&self) -> Result<String> {
        let history = self
            .inner
            .terms_and_conditions_history()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&history, "terms_and_conditions_history")
    }

    /// Paged SPO identities.
    #[napi]
    pub async fn spo_identities(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<String> {
        let result = self
            .inner
            .spo_identities(limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "spo_identities")
    }

    /// Single SPO identity by pool id (hex).
    #[napi]
    pub async fn spo_identity_by_pool_id(&self, pool_id_hex: String) -> Result<Option<String>> {
        let result = self
            .inner
            .spo_identity_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(result, "spo_identity_by_pool_id")
    }

    /// Total SPO count.
    #[napi]
    pub async fn spo_count(&self) -> Result<Option<i64>> {
        self.inner
            .spo_count()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Pool metadata for a specific pool id.
    #[napi]
    pub async fn pool_metadata(&self, pool_id_hex: String) -> Result<Option<String>> {
        let metadata = self
            .inner
            .pool_metadata(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(metadata, "pool_metadata")
    }

    /// Paged pool metadata.
    #[napi]
    pub async fn pool_metadata_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        with_name_only: Option<bool>,
    ) -> Result<String> {
        let result = self
            .inner
            .pool_metadata_list(limit, offset, with_name_only)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "pool_metadata_list")
    }

    /// Single SPO record by pool id.
    #[napi]
    pub async fn spo_by_pool_id(&self, pool_id_hex: String) -> Result<Option<String>> {
        let result = self
            .inner
            .spo_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(result, "spo_by_pool_id")
    }

    /// Paged SPOs.
    #[napi]
    pub async fn spo_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        search: Option<String>,
    ) -> Result<String> {
        let result = self
            .inner
            .spo_list(limit, offset, search)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "spo_list")
    }

    /// SpoComposite by pool id.
    #[napi]
    pub async fn spo_composite_by_pool_id(&self, pool_id_hex: String) -> Result<Option<String>> {
        let result = self
            .inner
            .spo_composite_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(result, "spo_composite_by_pool_id")
    }

    /// Identifiers of all currently-active stake pool operators.
    #[napi]
    pub async fn stake_pool_operators(&self, limit: Option<i64>) -> Result<Vec<String>> {
        self.inner
            .stake_pool_operators(limit)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// SPO performance — latest snapshot.
    #[napi]
    pub async fn spo_performance_latest(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<String> {
        let result = self
            .inner
            .spo_performance_latest(limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "spo_performance_latest")
    }

    /// SPO performance series for one operator.
    #[napi]
    pub async fn spo_performance_by_spo_sk(
        &self,
        spo_sk_hex: String,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<String> {
        let result = self
            .inner
            .spo_performance_by_spo_sk(&spo_sk_hex, limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "spo_performance_by_spo_sk")
    }

    /// Epoch performance for a specific epoch.
    #[napi]
    pub async fn epoch_performance(
        &self,
        epoch: i64,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<String> {
        let result = self
            .inner
            .epoch_performance(epoch, limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&result, "epoch_performance")
    }

    // --- Epoch + registration stats -----------------------------------------

    /// Current epoch info.
    #[napi]
    pub async fn current_epoch_info(&self) -> Result<Option<String>> {
        let info = self
            .inner
            .current_epoch_info()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_opt(info, "current_epoch_info")
    }

    /// Epoch utilization (a fraction in `[0, 1]`).
    #[napi]
    pub async fn epoch_utilization(&self, epoch: i64) -> Result<Option<f64>> {
        self.inner
            .epoch_utilization(epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Committee for the given epoch.
    #[napi]
    pub async fn committee(&self, epoch: i64) -> Result<String> {
        let committee = self
            .inner
            .committee(epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&committee, "committee")
    }

    /// Registered totals series across an epoch range.
    #[napi]
    pub async fn registered_totals_series(
        &self,
        from_epoch: i64,
        to_epoch: i64,
    ) -> Result<String> {
        let series = self
            .inner
            .registered_totals_series(from_epoch, to_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&series, "registered_totals_series")
    }

    /// Registered SPO series across an epoch range.
    #[napi]
    pub async fn registered_spo_series(
        &self,
        from_epoch: i64,
        to_epoch: i64,
    ) -> Result<String> {
        let series = self
            .inner
            .registered_spo_series(from_epoch, to_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        json_ok(&series, "registered_spo_series")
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
