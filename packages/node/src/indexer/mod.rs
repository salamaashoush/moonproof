//! Indexer bindings over [`moonproof_indexer_client`]: HTTP queries
//! and GraphQL subscriptions. Records arrive as objects typed by
//! `indexer.d.ts`, which is generated from the Rust types.

pub mod subscriptions;

use moonproof_indexer_client::{
    BlockOffset as RustBlockOffset, ContractActionOffset as RustCAOffset, HttpIndexerClient,
    PublicDataProvider, TransactionOffset as RustTxOffset,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::presented::{shown, Shown};

// ============================================================================
// IndexerClient
// ============================================================================

/// HTTP indexer client. Construct with the indexer's HTTP base URL
/// (e.g. `http://localhost:8088`) or the full GraphQL URL.
///
#[napi]
pub struct IndexerClient {
    inner: HttpIndexerClient,
}

#[napi]
impl IndexerClient {
    #[napi(constructor)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        base_url: String,
    ) -> Result<Self> {
        Ok(Self {
            inner: HttpIndexerClient::new(&base_url)
                .map_err(|e| Error::from_reason(e.to_string()))?,
        })
    }

    // --- Block ---------------------------------------------------------------

    /// Fetch a block by height. Pass `null` to get the chain tip.
    #[napi(ts_return_type = "Promise<Block | null>")]
    pub async fn block_by_height(&self, height: Option<i64>) -> Result<Shown> {
        let offset = height.map(RustBlockOffset::Height);
        let block = self
            .inner
            .block(offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&block)
    }

    /// Fetch a block by hash.
    #[napi(ts_return_type = "Promise<Block | null>")]
    pub async fn block_by_hash(&self, hash: String) -> Result<Shown> {
        let block = self
            .inner
            .block(Some(RustBlockOffset::Hash(hash)))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&block)
    }

    /// Fetch the chain tip block (no offset).
    #[napi(ts_return_type = "Promise<Block | null>")]
    pub async fn block_tip(&self) -> Result<Shown> {
        let block = self
            .inner
            .block(None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&block)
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
    #[napi(ts_return_type = "Promise<Array<Transaction>>")]
    pub async fn transactions_by_block_hash(&self, hash: String) -> Result<Shown> {
        let txs = self
            .inner
            .transactions(RustTxOffset::Hash(hash))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&txs)
    }

    /// Fetch transactions by transaction identifier (hash or id).
    #[napi(ts_return_type = "Promise<Array<Transaction>>")]
    pub async fn transactions_by_identifier(&self, identifier: String) -> Result<Shown> {
        let txs = self
            .inner
            .transactions(RustTxOffset::Identifier(identifier))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&txs)
    }

    // --- Contract actions ----------------------------------------------------

    /// Fetch the contract action at a specific block height.
    #[napi(ts_return_type = "Promise<ContractAction | null>")]
    pub async fn contract_action_by_block_height(
        &self,
        address: String,
        height: i64,
    ) -> Result<Shown> {
        let action = self
            .inner
            .contract_action(
                &address,
                Some(RustCAOffset::Block(RustBlockOffset::Height(height))),
            )
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&action)
    }

    /// Fetch the contract action at a specific block hash.
    #[napi(ts_return_type = "Promise<ContractAction | null>")]
    pub async fn contract_action_by_block_hash(
        &self,
        address: String,
        block_hash: String,
    ) -> Result<Shown> {
        let action = self
            .inner
            .contract_action(
                &address,
                Some(RustCAOffset::Block(RustBlockOffset::Hash(block_hash))),
            )
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&action)
    }

    /// Fetch the contract action by tx identifier.
    #[napi(ts_return_type = "Promise<ContractAction | null>")]
    pub async fn contract_action_by_tx_identifier(
        &self,
        address: String,
        identifier: String,
    ) -> Result<Shown> {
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
        shown(&action)
    }

    /// Fetch the latest contract action for the given contract.
    #[napi(ts_return_type = "Promise<ContractAction | null>")]
    pub async fn contract_action_latest(&self, address: String) -> Result<Shown> {
        let action = self
            .inner
            .contract_action(&address, None)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&action)
    }

    // --- Merkle tree updates -------------------------------------------------

    /// Fetch a collapsed Merkle tree update over `[start_index, end_index)`
    /// for the zswap commitment tree.
    #[napi(ts_return_type = "Promise<MerkleTreeCollapsedUpdate>")]
    pub async fn zswap_merkle_tree_collapsed_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<Shown> {
        let update = self
            .inner
            .zswap_merkle_tree_collapsed_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&update)
    }

    /// Same shape, dust commitment tree.
    #[napi(ts_return_type = "Promise<MerkleTreeCollapsedUpdate>")]
    pub async fn dust_commitment_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<Shown> {
        let update = self
            .inner
            .dust_commitment_merkle_tree_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&update)
    }

    /// Same shape, dust generation tree.
    #[napi(ts_return_type = "Promise<MerkleTreeCollapsedUpdate>")]
    pub async fn dust_generation_merkle_tree_update(
        &self,
        start_index: i64,
        end_index: i64,
    ) -> Result<Shown> {
        let update = self
            .inner
            .dust_generation_merkle_tree_update(start_index, end_index)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&update)
    }

    // --- Dust queries --------------------------------------------------------

    /// Dust generation status for the given Cardano reward addresses.
    #[napi(ts_return_type = "Promise<Array<DustGenerationStatus>>")]
    pub async fn dust_generation_status(
        &self,
        cardano_reward_addresses: Vec<String>,
    ) -> Result<Shown> {
        let status = self
            .inner
            .dust_generation_status(cardano_reward_addresses)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&status)
    }

    /// Dust generations for the given Cardano reward addresses.
    #[napi(ts_return_type = "Promise<Array<DustGenerations>>")]
    pub async fn dust_generations(&self, cardano_reward_addresses: Vec<String>) -> Result<Shown> {
        let result = self
            .inner
            .dust_generations(cardano_reward_addresses)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    // --- Governance + SPO + epoch queries -----------------------------------

    /// History of `dParameter` changes recorded on chain.
    #[napi(ts_return_type = "Promise<Array<DParameterChange>>")]
    pub async fn d_parameter_history(&self) -> Result<Shown> {
        let history = self
            .inner
            .d_parameter_history()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&history)
    }

    /// History of terms-and-conditions hash changes.
    #[napi(ts_return_type = "Promise<Array<TermsAndConditionsChange>>")]
    pub async fn terms_and_conditions_history(&self) -> Result<Shown> {
        let history = self
            .inner
            .terms_and_conditions_history()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&history)
    }

    /// Paged SPO identities.
    #[napi(ts_return_type = "Promise<Array<SpoIdentity>>")]
    pub async fn spo_identities(&self, limit: Option<i64>, offset: Option<i64>) -> Result<Shown> {
        let result = self
            .inner
            .spo_identities(limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// Single SPO identity by pool id (hex).
    #[napi(ts_return_type = "Promise<SpoIdentity | null>")]
    pub async fn spo_identity_by_pool_id(&self, pool_id_hex: String) -> Result<Shown> {
        let result = self
            .inner
            .spo_identity_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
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
    #[napi(ts_return_type = "Promise<PoolMetadata | null>")]
    pub async fn pool_metadata(&self, pool_id_hex: String) -> Result<Shown> {
        let metadata = self
            .inner
            .pool_metadata(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&metadata)
    }

    /// Paged pool metadata.
    #[napi(ts_return_type = "Promise<Array<PoolMetadata>>")]
    pub async fn pool_metadata_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        with_name_only: Option<bool>,
    ) -> Result<Shown> {
        let result = self
            .inner
            .pool_metadata_list(limit, offset, with_name_only)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// Single SPO record by pool id.
    #[napi(ts_return_type = "Promise<Spo | null>")]
    pub async fn spo_by_pool_id(&self, pool_id_hex: String) -> Result<Shown> {
        let result = self
            .inner
            .spo_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// Paged SPOs.
    #[napi(ts_return_type = "Promise<Array<Spo>>")]
    pub async fn spo_list(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        search: Option<String>,
    ) -> Result<Shown> {
        let result = self
            .inner
            .spo_list(limit, offset, search)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// `SpoComposite` by pool id.
    #[napi(ts_return_type = "Promise<SpoComposite | null>")]
    pub async fn spo_composite_by_pool_id(&self, pool_id_hex: String) -> Result<Shown> {
        let result = self
            .inner
            .spo_composite_by_pool_id(&pool_id_hex)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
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
    #[napi(ts_return_type = "Promise<Array<EpochPerf>>")]
    pub async fn spo_performance_latest(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Shown> {
        let result = self
            .inner
            .spo_performance_latest(limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// SPO performance series for one operator.
    #[napi(ts_return_type = "Promise<Array<EpochPerf>>")]
    pub async fn spo_performance_by_spo_sk(
        &self,
        spo_sk_hex: String,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Shown> {
        let result = self
            .inner
            .spo_performance_by_spo_sk(&spo_sk_hex, limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    /// Epoch performance for a specific epoch.
    #[napi(ts_return_type = "Promise<Array<EpochPerf>>")]
    pub async fn epoch_performance(
        &self,
        epoch: i64,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<Shown> {
        let result = self
            .inner
            .epoch_performance(epoch, limit, offset)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&result)
    }

    // --- Epoch + registration stats -----------------------------------------

    /// Current epoch info.
    #[napi(ts_return_type = "Promise<EpochInfo | null>")]
    pub async fn current_epoch_info(&self) -> Result<Shown> {
        let info = self
            .inner
            .current_epoch_info()
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&info)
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
    #[napi(ts_return_type = "Promise<Array<CommitteeMember>>")]
    pub async fn committee(&self, epoch: i64) -> Result<Shown> {
        let committee = self
            .inner
            .committee(epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&committee)
    }

    /// Registered totals series across an epoch range.
    #[napi(ts_return_type = "Promise<Array<RegisteredTotals>>")]
    pub async fn registered_totals_series(&self, from_epoch: i64, to_epoch: i64) -> Result<Shown> {
        let series = self
            .inner
            .registered_totals_series(from_epoch, to_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&series)
    }

    /// Registered SPO series across an epoch range.
    #[napi(ts_return_type = "Promise<Array<RegisteredStat>>")]
    pub async fn registered_spo_series(&self, from_epoch: i64, to_epoch: i64) -> Result<Shown> {
        let series = self
            .inner
            .registered_spo_series(from_epoch, to_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&series)
    }

    /// When each registered SPO was present, across an epoch range.
    #[napi(ts_return_type = "Promise<Array<PresenceEvent>>")]
    pub async fn registered_presence(&self, from_epoch: i64, to_epoch: i64) -> Result<Shown> {
        let events = self
            .inner
            .registered_presence(from_epoch, to_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&events)
    }

    /// The first epoch each registration was valid in, up to `uptoEpoch`.
    #[napi(ts_return_type = "Promise<Array<FirstValidEpoch>>")]
    pub async fn registered_first_valid_epochs(&self, upto_epoch: Option<i64>) -> Result<Shown> {
        let epochs = self
            .inner
            .registered_first_valid_epochs(upto_epoch)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&epochs)
    }

    /// Stake per pool, paged, optionally filtered by `search` and ordered
    /// by stake.
    #[napi(ts_return_type = "Promise<Array<StakeShare>>")]
    pub async fn stake_distribution(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
        search: Option<String>,
        order_by_stake_desc: Option<bool>,
    ) -> Result<Shown> {
        let shares = self
            .inner
            .stake_distribution(limit, offset, search, order_by_stake_desc)
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        shown(&shares)
    }
}
