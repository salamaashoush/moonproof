//! Maintenance transactions and runtime utility helpers.
//!
//! Mirrors `crates/sdk-ffi/src/runtime_maintenance.rs`. The three
//! `submit_*_vk_tx` flows install / remove / replace verifier keys
//! and authorities on a deployed contract; each call drives a full
//! prove + balance + seal + submit pipeline.
//!
//! Fee balancing takes the wallet's `DustState` and `DustSecretKey`
//! directly, or a tagged-serialized `DustLocalState` snapshot and seed
//! from a host that keeps its own.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::{Duration as RustDuration, Timestamp};
use moonproof_ledger::ledger::dust::{DustLocalState, DustSecretKey};
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_contracts::providers::ErasedProviders as RustContractProviders;
use moonproof_contracts::submit_insert_vk_tx::{
    submit_insert_verifier_key_tx as rust_submit_insert_vk,
    SubmitInsertVerifierKeyTxOptions as RustInsertOpts,
};
use moonproof_contracts::submit_remove_vk_tx::{
    submit_remove_verifier_key_tx as rust_submit_remove_vk,
    SubmitRemoveVerifierKeyTxOptions as RustRemoveOpts,
};
use moonproof_contracts::submit_replace_authority_tx::{
    submit_replace_authority_tx as rust_submit_replace_authority,
    SubmitReplaceAuthorityTxOptions as RustReplaceOpts,
};
use moonproof_contracts::FeeBalancingConfig;
use moonproof_wallet::DustState as RustDustState;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;

use crate::providers::ContractProviders;

fn de_local(bytes: &[u8]) -> Result<DustLocalState<InMemoryDB>> {
    tagged_deserialize::<DustLocalState<InMemoryDB>>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("DustLocalState deserialize: {e}")))
}

fn dust_secret_key_from_seed(seed: &[u8]) -> Result<DustSecretKey> {
    let arr = <[u8; 32]>::try_from(seed)
        .map_err(|_| Error::from_reason("dust_seed: expected 32 bytes"))?;
    Ok(DustSecretKey::derive_secret_key(&arr))
}

fn de_address(bytes: &[u8]) -> Result<moonproof_ledger::coin_structure::contract::ContractAddress> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn de_signing_key(bytes: &[u8]) -> Result<moonproof_ledger::signatures::SigningKey> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("SigningKey deserialize: {e}")))
}

// ============================================================================
// MaintenanceFeeBalancingConfig
// ============================================================================

/// Fee-balancing config used by the maintenance flows when the host
/// wants the dust fee balanced into the unproven tx before proving.
/// Construct via [`#new`]; pass `null` to the maintenance `submit_*`
/// helpers to skip fee balancing entirely.
#[napi]
pub struct MaintenanceFeeBalancingConfig {
    pub(crate) inner: FeeBalancingConfig,
}

#[napi]
impl MaintenanceFeeBalancingConfig {
    /// Build a config from a tagged-serialized `DustLocalState`
    /// snapshot, the dust seed (32 bytes), the network label
    /// (`"MainNet"` / `"TestNet"` / etc), timestamps, and the tagged-
    /// serialized `LedgerParameters` of the block `current_time_secs`
    /// comes from. `ttl_secs` defaults to one hour past
    /// `current_time_secs` if omitted.
    #[napi(factory)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        dust_local_state_bytes: Buffer,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        dust_seed: Buffer,
        network_id_label: String,
        current_time_secs: i64,
        ttl_secs: Option<i64>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        ledger_parameters_bytes: Buffer,
    ) -> Result<Self> {
        let local = de_local(&dust_local_state_bytes)?;
        let ledger_parameters = moonproof_ledger::serialize::tagged_deserialize(
            &mut ledger_parameters_bytes.as_ref(),
        )
        .map_err(|e| Error::from_reason(format!("ledger parameters: {e}")))?;
        let sk = dust_secret_key_from_seed(&dust_seed)?;
        let network = moonproof_wallet::NetworkId::from(network_id_label);
        let dust_state = RustDustState::init(local, &sk, network);
        let current = Timestamp::from_secs(u64::try_from(current_time_secs).unwrap_or(0));
        let ttl = match ttl_secs {
            Some(s) => Timestamp::from_secs(u64::try_from(s).unwrap_or(0)),
            None => current + RustDuration::from_secs(60 * 60),
        };
        Ok(Self {
            inner: FeeBalancingConfig::new(dust_state, sk, current, ttl, ledger_parameters),
        })
    }

    /// Build a config from the wallet's dust state and key, as they stand
    /// now. `ttl_secs` defaults to one hour past `current_time_secs`.
    #[napi(factory)]
    pub fn from_wallet(
        dust: &crate::wallet::state::DustState,
        secret_key: &crate::wallet::midnight_keys::DustSecretKey,
        current_time_secs: i64,
        ttl_secs: Option<i64>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        ledger_parameters_bytes: Buffer,
    ) -> Result<Self> {
        let ledger_parameters = moonproof_ledger::serialize::tagged_deserialize(
            &mut ledger_parameters_bytes.as_ref(),
        )
        .map_err(|e| Error::from_reason(format!("ledger parameters: {e}")))?;
        let current = Timestamp::from_secs(u64::try_from(current_time_secs).unwrap_or(0));
        let ttl = match ttl_secs {
            Some(s) => Timestamp::from_secs(u64::try_from(s).unwrap_or(0)),
            None => current + RustDuration::from_secs(60 * 60),
        };
        Ok(Self {
            inner: FeeBalancingConfig::new(
                dust.snapshot(),
                secret_key.inner.clone(),
                current,
                ttl,
                ledger_parameters,
            ),
        })
    }
}

// ============================================================================
// FinalizedTxData (returned by every submit_* flow)
// ============================================================================

/// Result of a successful maintenance transaction submission.
#[napi(object)]
pub struct FinalizedTxData {
    pub block_hash: Option<String>,
    pub block_height: Option<i64>,
    pub tx_hash: String,
    /// Status name: `"FailEntirely"` / `"FailFallible"` / `"SucceedEntirely"`.
    pub status: String,
}

impl From<moonproof_contracts::types::FinalizedTxData> for FinalizedTxData {
    fn from(v: moonproof_contracts::types::FinalizedTxData) -> Self {
        use moonproof_contracts::types::TxStatus;
        Self {
            block_hash: Some(v.block_hash.0),
            block_height: Some(i64::try_from(v.block_height).unwrap_or(i64::MAX)),
            tx_hash: v.tx_hash.0,
            status: match v.status {
                TxStatus::FailEntirely => "FailEntirely",
                TxStatus::FailFallible => "FailFallible",
                TxStatus::SucceedEntirely => "SucceedEntirely",
            }
            .to_string(),
        }
    }
}

// ============================================================================
// submit_insert_verifier_key_tx
// ============================================================================

#[napi(object)]
pub struct SubmitInsertVerifierKeyTxOptions {
    /// Tagged-serialized `ContractAddress`.
    pub contract_address_bytes: Buffer,
    pub circuit_id: String,
    /// Tagged-serialized `VerifierKey` (32+ bytes).
    pub new_vk_bytes: Buffer,
    pub current_time_secs: i64,
    pub network_id_label: String,
}

/// Install a new verifier key for `circuit_id` at the deployed
/// contract. Pass `fee_balancing = null` to skip dust fee balancing.
#[napi]
pub async fn submit_insert_verifier_key_tx(
    providers: &ContractProviders,
    options: SubmitInsertVerifierKeyTxOptions,
    fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
) -> Result<FinalizedTxData> {
    let bundle: Arc<RustContractProviders> = providers.inner.clone();
    let opts = RustInsertOpts {
        contract_address: de_address(&options.contract_address_bytes)?,
        circuit_id: moonproof_contracts::types::CircuitId::new(options.circuit_id),
        new_vk: moonproof_contracts::types::VerifierKey(options.new_vk_bytes.to_vec()),
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        network_id: options.network_id_label,
        fee_balancing: fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_insert_vk(&mut rng, &bundle, opts)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(finalized.into())
}

// ============================================================================
// submit_remove_verifier_key_tx
// ============================================================================

#[napi(object)]
pub struct SubmitRemoveVerifierKeyTxOptions {
    pub contract_address_bytes: Buffer,
    pub circuit_id: String,
    pub current_time_secs: i64,
    pub network_id_label: String,
}

#[napi]
pub async fn submit_remove_verifier_key_tx(
    providers: &ContractProviders,
    options: SubmitRemoveVerifierKeyTxOptions,
    fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
) -> Result<FinalizedTxData> {
    let bundle: Arc<RustContractProviders> = providers.inner.clone();
    let opts = RustRemoveOpts {
        contract_address: de_address(&options.contract_address_bytes)?,
        circuit_id: moonproof_contracts::types::CircuitId::new(options.circuit_id),
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        network_id: options.network_id_label,
        fee_balancing: fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_remove_vk(&mut rng, &bundle, opts)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(finalized.into())
}

// ============================================================================
// submit_replace_authority_tx
// ============================================================================

#[napi(object)]
pub struct SubmitReplaceAuthorityTxOptions {
    pub contract_address_bytes: Buffer,
    /// Tagged-serialized `SigningKey` for the new authority.
    pub new_authority_bytes: Buffer,
    pub current_time_secs: i64,
    pub network_id_label: String,
}

#[napi]
pub async fn submit_replace_authority_tx(
    providers: &ContractProviders,
    options: SubmitReplaceAuthorityTxOptions,
    fee_balancing: Option<&MaintenanceFeeBalancingConfig>,
) -> Result<FinalizedTxData> {
    let bundle: Arc<RustContractProviders> = providers.inner.clone();
    let opts = RustReplaceOpts {
        contract_address: de_address(&options.contract_address_bytes)?,
        new_authority: de_signing_key(&options.new_authority_bytes)?,
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        network_id: options.network_id_label,
        fee_balancing: fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_replace_authority(&mut rng, &bundle, opts)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(finalized.into())
}

// ============================================================================
// Utility helpers
// ============================================================================

/// Default TTL stamped on deploy / call / maintenance intents — one
/// hour past `current_time_secs`.
#[napi]
#[must_use]
pub fn ttl_one_hour_secs(current_time_secs: i64) -> i64 {
    let secs = u64::try_from(current_time_secs.max(0)).unwrap_or(0);
    let result = moonproof_contracts::ttl_one_hour(Timestamp::from_secs(secs)).to_secs();
    i64::try_from(result).unwrap_or(i64::MAX)
}

/// Lower-case hex (no `0x` prefix, 64 chars) of a tagged-serialized
/// `ContractAddress`.
#[napi]
pub fn contract_address_to_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    address_bytes: Buffer,
) -> Result<String> {
    let addr = de_address(&address_bytes)?;
    Ok(moonproof_runtime::contract_address_to_hex(&addr))
}
