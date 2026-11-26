//! Maintenance transactions and runtime utility helpers.
//!
//! Mirrors `moonproof_runtime::submit_insert_vk_tx`,
//! `submit_remove_vk_tx`, `submit_replace_authority_tx`, and the
//! lighter free utilities that hosts use to assemble their own flows
//! around the canonical pipelines.
//!
//! Maintenance transactions are how the contract's *maintenance
//! authority* (the holder of the contract's signing key) updates the
//! on-chain operations table after deploy: install a verifier key for
//! a new circuit, remove an obsolete one, or rotate the authority
//! itself. Each call is a self-contained submit pipeline — build the
//! unproven tx, prove, balance, seal, submit, await confirmation —
//! that the host drives by passing in a fully-populated
//! [`crate::providers::ContractProviders`] bundle.
//!
//! The RNG comes from `OsRng` internally; `UniFFI` doesn't pass a
//! host-controlled RNG across the FFI boundary.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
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
use rand::rngs::OsRng;

use crate::types::{CircuitId, FinalizedTxData, VerifierKey};
use crate::providers::{
    ContractAddressBytes, ContractProviders, RuntimeError, SigningKeyBytes,
};
use crate::wallet::dust::DustState;
use crate::wallet::midnight_keys::DustSecretKey;

// =============================================================================
// FeeBalancingConfig — FFI Object wrapping the runtime's struct.
// =============================================================================

/// Fee-balancing config used by the maintenance flows when the host
/// wants the dust fee balanced into the unproven tx before proving.
/// Construct via [`Self::new`]; pass `None` to the maintenance
/// `submit_*` helpers to skip fee balancing entirely.
#[derive(uniffi::Object)]
pub struct MaintenanceFeeBalancingConfig {
    inner: FeeBalancingConfig,
}

#[uniffi::export]
impl MaintenanceFeeBalancingConfig {
    /// Build a config from a snapshot of the host's dust sub-wallet,
    /// the dust secret key, the current chain time and that block's
    /// tagged-serialized `LedgerParameters` (`ChainParameters.
    /// ledger_parameters_bytes`). `ttl_secs` defaults to one hour past
    /// `current_time_secs` if `None`.
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        dust_state: Arc<DustState>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        dust_secret_key: Arc<DustSecretKey>,
        current_time_secs: u64,
        ttl_secs: Option<u64>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        ledger_parameters_bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let ledger_parameters = moonproof_ledger::serialize::tagged_deserialize(
            &mut ledger_parameters_bytes.as_slice(),
        )
        .map_err(|e| RuntimeError::runtime(format!("ledger parameters: {e}")))?;
        let current_time = Timestamp::from_secs(current_time_secs);
        let ttl = match ttl_secs {
            Some(s) => Timestamp::from_secs(s),
            None => current_time + Duration::from_secs(60 * 60),
        };
        Ok(Arc::new(Self {
            inner: FeeBalancingConfig::new(
                dust_state.snapshot(),
                dust_secret_key.inner.clone(),
                current_time,
                ttl,
                ledger_parameters,
            ),
        }))
    }
}

// =============================================================================
// Submit-insert-vk
// =============================================================================

/// Options for [`submit_insert_verifier_key_tx`].
#[derive(uniffi::Record)]
pub struct SubmitInsertVerifierKeyTxOptions {
    pub contract_address: ContractAddressBytes,
    pub circuit_id: CircuitId,
    pub new_vk: VerifierKey,
    pub current_time_secs: u64,
    pub network_id: String,
    pub fee_balancing: Option<Arc<MaintenanceFeeBalancingConfig>>,
}

/// Install a new verifier key for `circuit_id` at the deployed
/// contract. Caller must hold the maintenance signing key locally
/// (in the bundle's `PrivateStateProviderDelegate`) and the circuit must not
/// already be installed.
#[uniffi::export(async_runtime = "tokio")]
pub async fn submit_insert_verifier_key_tx(
    providers: Arc<ContractProviders>,
    options: SubmitInsertVerifierKeyTxOptions,
) -> Result<FinalizedTxData, RuntimeError> {
    let opts = RustInsertOpts {
        contract_address: options
            .contract_address
            .into_rust()
            .map_err(RuntimeError::from)?,
        circuit_id: options.circuit_id.into(),
        new_vk: options.new_vk.into(),
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        fee_balancing: options.fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_insert_vk(&mut rng, &providers.inner, opts)
        .await
        .map_err(RuntimeError::from)?;
    Ok(finalized.into())
}

// =============================================================================
// Submit-remove-vk
// =============================================================================

/// Options for [`submit_remove_verifier_key_tx`].
#[derive(uniffi::Record)]
pub struct SubmitRemoveVerifierKeyTxOptions {
    pub contract_address: ContractAddressBytes,
    pub circuit_id: CircuitId,
    pub current_time_secs: u64,
    pub network_id: String,
    pub fee_balancing: Option<Arc<MaintenanceFeeBalancingConfig>>,
}

/// Remove the verifier key for `circuit_id` at the deployed contract.
/// Caller must hold the maintenance signing key locally.
#[uniffi::export(async_runtime = "tokio")]
pub async fn submit_remove_verifier_key_tx(
    providers: Arc<ContractProviders>,
    options: SubmitRemoveVerifierKeyTxOptions,
) -> Result<FinalizedTxData, RuntimeError> {
    let opts = RustRemoveOpts {
        contract_address: options
            .contract_address
            .into_rust()
            .map_err(RuntimeError::from)?,
        circuit_id: options.circuit_id.into(),
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        fee_balancing: options.fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_remove_vk(&mut rng, &providers.inner, opts)
        .await
        .map_err(RuntimeError::from)?;
    Ok(finalized.into())
}

// =============================================================================
// Submit-replace-authority
// =============================================================================

/// Options for [`submit_replace_authority_tx`].
#[derive(uniffi::Record)]
pub struct SubmitReplaceAuthorityTxOptions {
    pub contract_address: ContractAddressBytes,
    /// Tagged-serialized `SigningKey` for the new authority.
    pub new_authority: SigningKeyBytes,
    pub current_time_secs: u64,
    pub network_id: String,
    pub fee_balancing: Option<Arc<MaintenanceFeeBalancingConfig>>,
}

/// Replace the maintenance authority signing key for the deployed
/// contract. Caller must hold the *current* maintenance signing key
/// locally; on success the bundle's `PrivateStateProviderDelegate` should be
/// updated by the host with the new authority's signing key.
#[uniffi::export(async_runtime = "tokio")]
pub async fn submit_replace_authority_tx(
    providers: Arc<ContractProviders>,
    options: SubmitReplaceAuthorityTxOptions,
) -> Result<FinalizedTxData, RuntimeError> {
    let new_authority = options
        .new_authority
        .into_rust()
        .map_err(RuntimeError::from)?;
    let opts = RustReplaceOpts {
        contract_address: options
            .contract_address
            .into_rust()
            .map_err(RuntimeError::from)?,
        new_authority,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        fee_balancing: options.fee_balancing.map(|c| c.inner.clone()),
    };
    let mut rng = OsRng;
    let finalized = rust_submit_replace_authority(&mut rng, &providers.inner, opts)
        .await
        .map_err(RuntimeError::from)?;
    Ok(finalized.into())
}

// =============================================================================
// Utility helpers.
// =============================================================================

/// Default TTL stamped on deploy / call / maintenance intents — one
/// hour past `current_time_secs`. Mirrors
/// [`moonproof_contracts::ttl_one_hour`].
#[uniffi::export]
#[must_use]
pub fn ttl_one_hour_secs(current_time_secs: u64) -> u64 {
    moonproof_contracts::ttl_one_hour(Timestamp::from_secs(current_time_secs)).to_secs()
}

/// Lower-case hex (no `0x` prefix, 64 chars) of a 32-byte tagged-
/// serialized contract address. Mirrors
/// [`moonproof_runtime::contract_address_to_hex`] but takes the FFI
/// byte-wrapper shape.
#[uniffi::export]
pub fn contract_address_to_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    address: ContractAddressBytes,
) -> Result<String, RuntimeError> {
    let addr = address.into_rust().map_err(RuntimeError::from)?;
    Ok(moonproof_runtime::contract_address_to_hex(&addr))
}

/// Parse a 64-hex-char address into the raw 32 bytes. Inverse of
/// [`contract_address_to_hex`].
#[uniffi::export]
pub fn decode_contract_address(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_str: String,
) -> Result<Vec<u8>, RuntimeError> {
    let bytes = hex::decode(&hex_str)
        .map_err(|e| RuntimeError::runtime(format!("decode_contract_address: {e}")))?;
    if bytes.len() != 32 {
        return Err(RuntimeError::runtime(format!(
            "decode_contract_address: expected 32 bytes, got {}",
            bytes.len()
        )));
    }
    Ok(bytes)
}
