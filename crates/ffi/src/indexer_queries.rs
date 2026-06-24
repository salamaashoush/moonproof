//! Indexer governance / SPO / epoch / committee queries — the
//! [`PublicDataProvider`] methods beyond block / transaction /
//! contract-action that midnight-js' official SDK doesn't expose.
//!
//! Defined in a sibling module rather than directly on
//! [`crate::indexer::IndexerClient`] purely to keep the per-file
//! surface small. Hosts call them as free functions taking the
//! `IndexerClient` as the first argument.
//!
//! # Naming constraint — Go bindgen
//!
//! Go has a single namespace for types and functions; the
//! `uniffi-bindgen-go` `PascalCase` mapping turns
//! `pub fn dust_generation_status` and `pub struct DustGenerationStatus`
//! into the same identifier (`DustGenerationStatus`), so any free
//! function whose `snake_case` name PascalCase-matches its return record
//! cannot coexist with that record under Go. To stay portable across
//! every binding, the functions in this module that read a record of
//! the same name use a `query_` prefix
//! (`query_dust_generation_status`, `query_dust_generations`,
//! `query_pool_metadata`) — matching the existing
//! `query_contract_state` / `query_unshielded_balances` convention on
//! [`moonproof_contracts::providers::PublicDataProvider`]. Functions
//! whose `snake_case` names already differ from their record names keep
//! the bare name.

use std::sync::Arc;

use moonproof_indexer_client::{
    CommitteeMember as RustCommitteeMember, ConnectOptions as RustConnectOptions,
    DParameterChange as RustDParameterChange, DustGenerationStatus as RustDustGenerationStatus,
    DustGenerations as RustDustGenerations, DustRegistration as RustDustRegistration,
    EpochInfo as RustEpochInfo, EpochPerf as RustEpochPerf, FirstValidEpoch as RustFirstValidEpoch,
    PoolMetadata as RustPoolMetadata, PresenceEvent as RustPresenceEvent, PublicDataProvider,
    RegisteredStat as RustRegisteredStat, RegisteredTotals as RustRegisteredTotals, Spo as RustSpo,
    SpoComposite as RustSpoComposite, SpoIdentity as RustSpoIdentity, StakeShare as RustStakeShare,
    TermsAndConditionsChange as RustTermsAndConditionsChange,
};

use crate::error::IndexerError;
use crate::indexer::{IndexerClient, MerkleTreeCollapsedUpdate};

// =============================================================================
// Mirrored records.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct DustGenerationStatus {
    pub cardano_reward_address: String,
    pub dust_address: Option<String>,
    pub registered: bool,
    pub night_balance: String,
    pub generation_rate: String,
    pub max_capacity: String,
    pub current_capacity: String,
    pub utxo_tx_hash: Option<String>,
    pub utxo_output_index: Option<i64>,
}

impl From<RustDustGenerationStatus> for DustGenerationStatus {
    fn from(v: RustDustGenerationStatus) -> Self {
        Self {
            cardano_reward_address: v.cardano_reward_address,
            dust_address: v.dust_address,
            registered: v.registered,
            night_balance: v.night_balance,
            generation_rate: v.generation_rate,
            max_capacity: v.max_capacity,
            current_capacity: v.current_capacity,
            utxo_tx_hash: v.utxo_tx_hash,
            utxo_output_index: v.utxo_output_index,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustRegistration {
    pub dust_address: String,
    pub valid: bool,
    pub night_balance: String,
    pub generation_rate: String,
    pub max_capacity: String,
    pub current_capacity: String,
    pub utxo_tx_hash: Option<String>,
    pub utxo_output_index: Option<i64>,
}

impl From<RustDustRegistration> for DustRegistration {
    fn from(v: RustDustRegistration) -> Self {
        Self {
            dust_address: v.dust_address,
            valid: v.valid,
            night_balance: v.night_balance,
            generation_rate: v.generation_rate,
            max_capacity: v.max_capacity,
            current_capacity: v.current_capacity,
            utxo_tx_hash: v.utxo_tx_hash,
            utxo_output_index: v.utxo_output_index,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DustGenerations {
    pub cardano_reward_address: String,
    pub registrations: Vec<DustRegistration>,
}

impl From<RustDustGenerations> for DustGenerations {
    fn from(v: RustDustGenerations) -> Self {
        Self {
            cardano_reward_address: v.cardano_reward_address,
            registrations: v.registrations.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct DParameterChange {
    pub block_height: i64,
    pub block_hash: String,
    pub timestamp: i64,
    pub num_permissioned_candidates: i64,
    pub num_registered_candidates: i64,
}

impl From<RustDParameterChange> for DParameterChange {
    fn from(v: RustDParameterChange) -> Self {
        Self {
            block_height: v.block_height,
            block_hash: v.block_hash,
            timestamp: v.timestamp,
            num_permissioned_candidates: v.num_permissioned_candidates,
            num_registered_candidates: v.num_registered_candidates,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct TermsAndConditionsChange {
    pub block_height: i64,
    pub block_hash: String,
    pub timestamp: i64,
    pub hash: String,
    pub url: String,
}

impl From<RustTermsAndConditionsChange> for TermsAndConditionsChange {
    fn from(v: RustTermsAndConditionsChange) -> Self {
        Self {
            block_height: v.block_height,
            block_hash: v.block_hash,
            timestamp: v.timestamp,
            hash: v.hash,
            url: v.url,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct SpoIdentity {
    pub pool_id_hex: String,
    pub mainchain_pubkey_hex: String,
    pub sidechain_pubkey_hex: String,
    pub aura_pubkey_hex: Option<String>,
    pub validator_class: String,
}

impl From<RustSpoIdentity> for SpoIdentity {
    fn from(v: RustSpoIdentity) -> Self {
        Self {
            pool_id_hex: v.pool_id_hex,
            mainchain_pubkey_hex: v.mainchain_pubkey_hex,
            sidechain_pubkey_hex: v.sidechain_pubkey_hex,
            aura_pubkey_hex: v.aura_pubkey_hex,
            validator_class: v.validator_class,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct PoolMetadata {
    pub pool_id_hex: String,
    pub hex_id: Option<String>,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
}

impl From<RustPoolMetadata> for PoolMetadata {
    fn from(v: RustPoolMetadata) -> Self {
        Self {
            pool_id_hex: v.pool_id_hex,
            hex_id: v.hex_id,
            name: v.name,
            ticker: v.ticker,
            homepage_url: v.homepage_url,
            logo_url: v.logo_url,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct Spo {
    pub pool_id_hex: String,
    pub validator_class: String,
    pub sidechain_pubkey_hex: String,
    pub aura_pubkey_hex: Option<String>,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
}

impl From<RustSpo> for Spo {
    fn from(v: RustSpo) -> Self {
        Self {
            pool_id_hex: v.pool_id_hex,
            validator_class: v.validator_class,
            sidechain_pubkey_hex: v.sidechain_pubkey_hex,
            aura_pubkey_hex: v.aura_pubkey_hex,
            name: v.name,
            ticker: v.ticker,
            homepage_url: v.homepage_url,
            logo_url: v.logo_url,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct EpochInfo {
    pub epoch_no: i64,
    pub duration_seconds: i64,
    pub elapsed_seconds: i64,
}

impl From<RustEpochInfo> for EpochInfo {
    fn from(v: RustEpochInfo) -> Self {
        Self {
            epoch_no: v.epoch_no,
            duration_seconds: v.duration_seconds,
            elapsed_seconds: v.elapsed_seconds,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct EpochPerf {
    pub epoch_no: i64,
    pub spo_sk_hex: String,
    pub produced: i64,
    pub expected: i64,
    pub identity_label: Option<String>,
    pub stake_snapshot: Option<String>,
    pub pool_id_hex: Option<String>,
    pub validator_class: Option<String>,
}

impl From<RustEpochPerf> for EpochPerf {
    fn from(v: RustEpochPerf) -> Self {
        Self {
            epoch_no: v.epoch_no,
            spo_sk_hex: v.spo_sk_hex,
            produced: v.produced,
            expected: v.expected,
            identity_label: v.identity_label,
            stake_snapshot: v.stake_snapshot,
            pool_id_hex: v.pool_id_hex,
            validator_class: v.validator_class,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct SpoComposite {
    pub identity: Option<SpoIdentity>,
    pub metadata: Option<PoolMetadata>,
    pub performance: Vec<EpochPerf>,
}

impl From<RustSpoComposite> for SpoComposite {
    fn from(v: RustSpoComposite) -> Self {
        Self {
            identity: v.identity.map(Into::into),
            metadata: v.metadata.map(Into::into),
            performance: v.performance.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct CommitteeMember {
    pub epoch_no: i64,
    pub position: i64,
    pub sidechain_pubkey_hex: String,
    pub expected_slots: i64,
    pub aura_pubkey_hex: Option<String>,
    pub pool_id_hex: Option<String>,
    pub spo_sk_hex: Option<String>,
}

impl From<RustCommitteeMember> for CommitteeMember {
    fn from(v: RustCommitteeMember) -> Self {
        Self {
            epoch_no: v.epoch_no,
            position: v.position,
            sidechain_pubkey_hex: v.sidechain_pubkey_hex,
            expected_slots: v.expected_slots,
            aura_pubkey_hex: v.aura_pubkey_hex,
            pool_id_hex: v.pool_id_hex,
            spo_sk_hex: v.spo_sk_hex,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct RegisteredTotals {
    pub epoch_no: i64,
    pub total_registered: i64,
    pub newly_registered: i64,
}

impl From<RustRegisteredTotals> for RegisteredTotals {
    fn from(v: RustRegisteredTotals) -> Self {
        Self {
            epoch_no: v.epoch_no,
            total_registered: v.total_registered,
            newly_registered: v.newly_registered,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct RegisteredStat {
    pub epoch_no: i64,
    pub federated_valid_count: i64,
    pub federated_invalid_count: i64,
    pub registered_valid_count: i64,
    pub registered_invalid_count: i64,
    pub dparam: Option<f64>,
}

impl From<RustRegisteredStat> for RegisteredStat {
    fn from(v: RustRegisteredStat) -> Self {
        Self {
            epoch_no: v.epoch_no,
            federated_valid_count: v.federated_valid_count,
            federated_invalid_count: v.federated_invalid_count,
            registered_valid_count: v.registered_valid_count,
            registered_invalid_count: v.registered_invalid_count,
            dparam: v.dparam,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct PresenceEvent {
    pub epoch_no: i64,
    pub id_key: String,
    pub source: String,
    pub status: Option<String>,
}

impl From<RustPresenceEvent> for PresenceEvent {
    fn from(v: RustPresenceEvent) -> Self {
        Self {
            epoch_no: v.epoch_no,
            id_key: v.id_key,
            source: v.source,
            status: v.status,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct FirstValidEpoch {
    pub id_key: String,
    // `first_valid_epoch` would pascal-case to the record's own name,
    // which C# rejects (CS0542).
    pub epoch: i64,
}

impl From<RustFirstValidEpoch> for FirstValidEpoch {
    fn from(v: RustFirstValidEpoch) -> Self {
        Self {
            id_key: v.id_key,
            epoch: v.first_valid_epoch,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct StakeShare {
    pub pool_id_hex: String,
    pub name: Option<String>,
    pub ticker: Option<String>,
    pub homepage_url: Option<String>,
    pub logo_url: Option<String>,
    pub live_stake: Option<String>,
    pub active_stake: Option<String>,
    pub live_delegators: Option<i64>,
    pub live_saturation: Option<f64>,
    pub declared_pledge: Option<String>,
    pub live_pledge: Option<String>,
    // `stake_share` would pascal-case to the record's own name (CS0542).
    pub share: Option<f64>,
}

impl From<RustStakeShare> for StakeShare {
    fn from(v: RustStakeShare) -> Self {
        Self {
            pool_id_hex: v.pool_id_hex,
            name: v.name,
            ticker: v.ticker,
            homepage_url: v.homepage_url,
            logo_url: v.logo_url,
            live_stake: v.live_stake,
            active_stake: v.active_stake,
            live_delegators: v.live_delegators,
            live_saturation: v.live_saturation,
            declared_pledge: v.declared_pledge,
            live_pledge: v.live_pledge,
            share: v.stake_share,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct ConnectOptions {
    pub start_index: Option<i64>,
}

impl From<ConnectOptions> for RustConnectOptions {
    fn from(v: ConnectOptions) -> Self {
        Self {
            start_index: v.start_index,
        }
    }
}

// =============================================================================
// Free-function entry points keyed on `IndexerClient`.
// =============================================================================

#[uniffi::export(async_runtime = "tokio")]
pub async fn query_dust_generation_status(
    client: Arc<IndexerClient>,
    cardano_reward_addresses: Vec<String>,
) -> Result<Vec<DustGenerationStatus>, IndexerError> {
    let result = client
        .inner()
        .dust_generation_status(cardano_reward_addresses)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn query_dust_generations(
    client: Arc<IndexerClient>,
    cardano_reward_addresses: Vec<String>,
) -> Result<Vec<DustGenerations>, IndexerError> {
    let result = client
        .inner()
        .dust_generations(cardano_reward_addresses)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn dust_commitment_merkle_tree_update(
    client: Arc<IndexerClient>,
    start_index: i64,
    end_index: i64,
) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
    let result = client
        .inner()
        .dust_commitment_merkle_tree_update(start_index, end_index)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn dust_generation_merkle_tree_update(
    client: Arc<IndexerClient>,
    start_index: i64,
    end_index: i64,
) -> Result<MerkleTreeCollapsedUpdate, IndexerError> {
    let result = client
        .inner()
        .dust_generation_merkle_tree_update(start_index, end_index)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn d_parameter_history(
    client: Arc<IndexerClient>,
) -> Result<Vec<DParameterChange>, IndexerError> {
    let result = client
        .inner()
        .d_parameter_history()
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn terms_and_conditions_history(
    client: Arc<IndexerClient>,
) -> Result<Vec<TermsAndConditionsChange>, IndexerError> {
    let result = client
        .inner()
        .terms_and_conditions_history()
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_identities(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<SpoIdentity>, IndexerError> {
    let result = client
        .inner()
        .spo_identities(limit, offset)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_identity_by_pool_id(
    client: Arc<IndexerClient>,
    pool_id_hex: String,
) -> Result<Option<SpoIdentity>, IndexerError> {
    let result = client
        .inner()
        .spo_identity_by_pool_id(&pool_id_hex)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.map(Into::into))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_count(client: Arc<IndexerClient>) -> Result<Option<i64>, IndexerError> {
    client.inner().spo_count().await.map_err(IndexerError::from)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn query_pool_metadata(
    client: Arc<IndexerClient>,
    pool_id_hex: String,
) -> Result<Option<PoolMetadata>, IndexerError> {
    let result = client
        .inner()
        .pool_metadata(&pool_id_hex)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.map(Into::into))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn pool_metadata_list(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
    offset: Option<i64>,
    with_name_only: Option<bool>,
) -> Result<Vec<PoolMetadata>, IndexerError> {
    let result = client
        .inner()
        .pool_metadata_list(limit, offset, with_name_only)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_by_pool_id(
    client: Arc<IndexerClient>,
    pool_id_hex: String,
) -> Result<Option<Spo>, IndexerError> {
    let result = client
        .inner()
        .spo_by_pool_id(&pool_id_hex)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.map(Into::into))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_list(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
    offset: Option<i64>,
    search: Option<String>,
) -> Result<Vec<Spo>, IndexerError> {
    let result = client
        .inner()
        .spo_list(limit, offset, search)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_composite_by_pool_id(
    client: Arc<IndexerClient>,
    pool_id_hex: String,
) -> Result<Option<SpoComposite>, IndexerError> {
    let result = client
        .inner()
        .spo_composite_by_pool_id(&pool_id_hex)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.map(Into::into))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn stake_pool_operators(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
) -> Result<Vec<String>, IndexerError> {
    client
        .inner()
        .stake_pool_operators(limit)
        .await
        .map_err(IndexerError::from)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_performance_latest(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<EpochPerf>, IndexerError> {
    let result = client
        .inner()
        .spo_performance_latest(limit, offset)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn spo_performance_by_spo_sk(
    client: Arc<IndexerClient>,
    spo_sk_hex: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<EpochPerf>, IndexerError> {
    let result = client
        .inner()
        .spo_performance_by_spo_sk(&spo_sk_hex, limit, offset)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn epoch_performance(
    client: Arc<IndexerClient>,
    epoch: i64,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<EpochPerf>, IndexerError> {
    let result = client
        .inner()
        .epoch_performance(epoch, limit, offset)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn current_epoch_info(
    client: Arc<IndexerClient>,
) -> Result<Option<EpochInfo>, IndexerError> {
    let result = client
        .inner()
        .current_epoch_info()
        .await
        .map_err(IndexerError::from)?;
    Ok(result.map(Into::into))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn epoch_utilization(
    client: Arc<IndexerClient>,
    epoch: i64,
) -> Result<Option<f64>, IndexerError> {
    client
        .inner()
        .epoch_utilization(epoch)
        .await
        .map_err(IndexerError::from)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn committee(
    client: Arc<IndexerClient>,
    epoch: i64,
) -> Result<Vec<CommitteeMember>, IndexerError> {
    let result = client
        .inner()
        .committee(epoch)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn registered_totals_series(
    client: Arc<IndexerClient>,
    from_epoch: i64,
    to_epoch: i64,
) -> Result<Vec<RegisteredTotals>, IndexerError> {
    let result = client
        .inner()
        .registered_totals_series(from_epoch, to_epoch)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn registered_spo_series(
    client: Arc<IndexerClient>,
    from_epoch: i64,
    to_epoch: i64,
) -> Result<Vec<RegisteredStat>, IndexerError> {
    let result = client
        .inner()
        .registered_spo_series(from_epoch, to_epoch)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn registered_presence(
    client: Arc<IndexerClient>,
    from_epoch: i64,
    to_epoch: i64,
) -> Result<Vec<PresenceEvent>, IndexerError> {
    let result = client
        .inner()
        .registered_presence(from_epoch, to_epoch)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn registered_first_valid_epochs(
    client: Arc<IndexerClient>,
    upto_epoch: Option<i64>,
) -> Result<Vec<FirstValidEpoch>, IndexerError> {
    let result = client
        .inner()
        .registered_first_valid_epochs(upto_epoch)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn stake_distribution(
    client: Arc<IndexerClient>,
    limit: Option<i64>,
    offset: Option<i64>,
    search: Option<String>,
    order_by_stake_desc: Option<bool>,
) -> Result<Vec<StakeShare>, IndexerError> {
    let result = client
        .inner()
        .stake_distribution(limit, offset, search, order_by_stake_desc)
        .await
        .map_err(IndexerError::from)?;
    Ok(result.into_iter().map(Into::into).collect())
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn connect_session(
    client: Arc<IndexerClient>,
    viewing_key: String,
    options: Option<ConnectOptions>,
) -> Result<String, IndexerError> {
    client
        .inner()
        .connect(&viewing_key, options.map(Into::into))
        .await
        .map_err(IndexerError::from)
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn disconnect_session(
    client: Arc<IndexerClient>,
    session_id: String,
) -> Result<(), IndexerError> {
    client
        .inner()
        .disconnect(&session_id)
        .await
        .map_err(IndexerError::from)
}
