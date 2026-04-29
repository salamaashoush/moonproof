//! Bundled contracts — typed FFI wrappers around moonproof-runtime's
//! shipped Compact contracts.
//!
//! These are conveniences. Every bundled contract can also be
//! deployed and called via the dynamic
//! [`crate::runtime_entry_points::deploy_from_ir`] path; the typed
//! wrappers here just save hosts from threading the contract's
//! `runtime-ir.json` through the IR driver when they already know
//! they want one of the shipped contracts.
//!
//! All four bundled contracts (Counter, Registry, Mint, Vault) ride
//! the same path internally: the wrapper holds an
//! `Arc<IrExecutable<W>>` built from the vendored `runtime-ir.json`
//! bytes, converts native-typed call arguments to
//! [`serde_json::Value`] at the boundary, and routes through the
//! [`CircuitCallTx`] returned by [`deploy_contract`].

use std::collections::HashMap;
use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::find_deployed_contract::{
    find_deployed_contract, FindDeployedContractOptions,
};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::types::{CircuitId, VerifierKey as RustVerifierKey};
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime::{IrDriverError, IrExecutable, NoWitnesses, Witnesses as DriverWitnesses};
use rand::rngs::OsRng;
use serde_json::Value;

use crate::runtime::FinalizedTxData;
use crate::runtime_providers::{
    ContractAddressBytes, ContractProviders, RuntimeError, SigningKeyBytes,
};

const COUNTER_IR_JSON: &str = include_str!("../../test-fixtures/contracts/counter/runtime-ir.json");
const REGISTRY_IR_JSON: &str =
    include_str!("../../test-fixtures/contracts/registry/runtime-ir.json");
const MINT_IR_JSON: &str = include_str!("../../test-fixtures/contracts/mint/runtime-ir.json");
const VAULT_IR_JSON: &str = include_str!("../../test-fixtures/contracts/vault/runtime-ir.json");

// =============================================================================
// Common option shapes.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct BundledDeployOptions {
    pub signing_key: Option<SigningKeyBytes>,
    pub current_time_secs: u64,
    pub network_id: String,
}

#[derive(Clone, uniffi::Record)]
pub struct BundledCallOptions {
    pub current_time_secs: u64,
    pub network_id: String,
}

#[derive(Clone, uniffi::Record)]
pub struct BundledCallResult {
    pub finalized: FinalizedTxData,
}

fn vk_from_optional(bytes: Option<Vec<u8>>) -> Option<RustVerifierKey> {
    bytes.map(RustVerifierKey::new)
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32], RuntimeError> {
    <[u8; 32]>::try_from(v).map_err(|_| RuntimeError::Runtime {
        details: format!("{name}: expected 32 bytes, got {}", v.len()),
    })
}

fn into_signing_key(
    sk: Option<SigningKeyBytes>,
) -> Result<Option<midnight_base_crypto::signatures::SigningKey>, RuntimeError> {
    Ok(match sk {
        None => None,
        Some(b) => Some(b.into_rust().map_err(RuntimeError::from)?),
    })
}

fn build_executable<W: DriverWitnesses + 'static>(
    ir_json: &str,
    witnesses: Arc<W>,
    keys: HashMap<String, RustVerifierKey>,
) -> Result<IrExecutable<W>, RuntimeError> {
    let mut exec =
        IrExecutable::from_json_str(ir_json, witnesses).map_err(|e| RuntimeError::Runtime {
            details: format!("IrExecutable::from_json_str failed: {e}"),
        })?;
    if !keys.is_empty() {
        exec = exec.with_verifier_keys(keys);
    }
    Ok(exec)
}

// =============================================================================
// Local-count witnesses for the registry contract.
// =============================================================================

#[derive(Debug, Default)]
struct LocalCountWitnesses;

impl DriverWitnesses for LocalCountWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> std::result::Result<WitnessResult, IrDriverError> {
        if witness_name != "localCount" {
            return Err(IrDriverError::Witness(format!(
                "registry: unexpected witness '{witness_name}'"
            )));
        }
        let current = private_state.as_u64().unwrap_or(0);
        let next = current.saturating_add(1);
        Ok(WitnessResult {
            observed: Value::Number(current.into()),
            next_private_state: Value::Number(next.into()),
        })
    }
}

#[derive(Debug, Default)]
struct ZswapKernelWitnesses;

impl DriverWitnesses for ZswapKernelWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> std::result::Result<WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapInput" | "createZswapOutput" => Ok(WitnessResult {
                observed: Value::Array(Vec::new()),
                next_private_state: private_state.clone(),
            }),
            other => Err(IrDriverError::Witness(format!(
                "zswap-kernel contract: unexpected witness '{other}'"
            ))),
        }
    }
}

// =============================================================================
// Counter — single circuit `increment`, no args, no private state.
// =============================================================================

#[derive(uniffi::Object)]
pub struct DeployedCounter {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<NoWitnesses>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedCounter {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    pub async fn increment(
        &self,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: Some(Value::Null),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(
                &mut rng,
                &CircuitId::new("increment"),
                Value::Null,
                call_options,
            )
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("Counter.increment failed: {e}"),
            })?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_counter(
    providers: Arc<ContractProviders>,
    verifier_key_bytes: Option<Vec<u8>>,
    options: BundledDeployOptions,
) -> Result<Arc<DeployedCounter>, RuntimeError> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("increment".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        COUNTER_IR_JSON,
        Arc::new(NoWitnesses),
        keys,
    )?);
    let signing_key = into_signing_key(options.signing_key)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner.clone(), opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("deploy_counter failed: {e}"),
        })?;
    let contract_address = *deployed.contract_address();
    Ok(Arc::new(DeployedCounter {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    }))
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn find_deployed_counter(
    providers: Arc<ContractProviders>,
    contract_address: ContractAddressBytes,
    verifier_key_bytes: Option<Vec<u8>>,
    signing_key: Option<SigningKeyBytes>,
) -> Result<Arc<DeployedCounter>, RuntimeError> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("increment".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        COUNTER_IR_JSON,
        Arc::new(NoWitnesses),
        keys,
    )?);
    let address = contract_address.into_rust().map_err(RuntimeError::from)?;
    let signing_key = into_signing_key(signing_key)?;
    let opts = FindDeployedContractOptions {
        contract_address: address,
        signing_key,
        private_state_id: None,
        initial_private_state_bytes: None,
    };
    let mut rng = OsRng;
    let found = find_deployed_contract(&mut rng, executable, providers.inner.clone(), opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("find_deployed_counter failed: {e}"),
        })?;
    let contract_address = *found.call_tx.contract_address();
    Ok(Arc::new(DeployedCounter {
        contract_address,
        call_tx: Arc::new(found.call_tx),
    }))
}

// =============================================================================
// Registry — single circuit `incrementBy(amount: u16)`, private state u64.
// =============================================================================

#[derive(uniffi::Object)]
pub struct DeployedRegistry {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<LocalCountWitnesses>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedRegistry {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    pub async fn increment_by(
        &self,
        amount: u16,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: Some(Value::Number(0u64.into())),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(
                &mut rng,
                &CircuitId::new("incrementBy"),
                Value::Number(u64::from(amount).into()),
                call_options,
            )
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("Registry.increment_by failed: {e}"),
            })?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_registry(
    providers: Arc<ContractProviders>,
    verifier_key_bytes: Option<Vec<u8>>,
    options: BundledDeployOptions,
) -> Result<Arc<DeployedRegistry>, RuntimeError> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("incrementBy".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        REGISTRY_IR_JSON,
        Arc::new(LocalCountWitnesses),
        keys,
    )?);
    let signing_key = into_signing_key(options.signing_key)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Number(0u64.into()),
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner.clone(), opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("deploy_registry failed: {e}"),
        })?;
    let contract_address = *deployed.contract_address();
    Ok(Arc::new(DeployedRegistry {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    }))
}

// =============================================================================
// Mint — single circuit `mint(domainSep, value, nonce, recipient)`.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct BundledMintArgs {
    pub domain_sep: Vec<u8>,
    pub value: u64,
    pub nonce: Vec<u8>,
    pub recipient: Vec<u8>,
}

#[derive(uniffi::Object)]
pub struct DeployedMint {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<ZswapKernelWitnesses>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedMint {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    pub async fn mint(
        &self,
        args: BundledMintArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let domain_sep = bytes32("BundledMintArgs.domain_sep", &args.domain_sep)?;
        let nonce = bytes32("BundledMintArgs.nonce", &args.nonce)?;
        let recipient = bytes32("BundledMintArgs.recipient", &args.recipient)?;
        let json = serde_json::json!({
            "domainSep": hex::encode(domain_sep),
            "value": args.value,
            "nonce": hex::encode(nonce),
            "recipient": { "bytes": hex::encode(recipient) },
        });
        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: Some(Value::Null),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &CircuitId::new("mint"), json, call_options)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("Mint.mint failed: {e}"),
            })?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_mint(
    providers: Arc<ContractProviders>,
    verifier_key_bytes: Option<Vec<u8>>,
    options: BundledDeployOptions,
) -> Result<Arc<DeployedMint>, RuntimeError> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("mint".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        MINT_IR_JSON,
        Arc::new(ZswapKernelWitnesses),
        keys,
    )?);
    let signing_key = into_signing_key(options.signing_key)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner.clone(), opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("deploy_mint failed: {e}"),
        })?;
    let contract_address = *deployed.contract_address();
    Ok(Arc::new(DeployedMint {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    }))
}

// =============================================================================
// Vault — `deposit(coin)` + `withdraw(qcoin, recipient, value)`.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct BundledDepositArgs {
    pub coin_nonce: Vec<u8>,
    pub coin_type: Vec<u8>,
    pub coin_value: String,
}

#[derive(Clone, uniffi::Record)]
pub struct BundledWithdrawArgs {
    pub qcoin_nonce: Vec<u8>,
    pub qcoin_type: Vec<u8>,
    pub qcoin_value: String,
    pub qcoin_mt_index: u64,
    pub recipient: Vec<u8>,
    pub value: String,
}

#[derive(uniffi::Object)]
pub struct DeployedVault {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<ZswapKernelWitnesses>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedVault {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    pub async fn deposit(
        &self,
        args: BundledDepositArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let nonce = bytes32("BundledDepositArgs.coin_nonce", &args.coin_nonce)?;
        let token = bytes32("BundledDepositArgs.coin_type", &args.coin_type)?;
        let value = args
            .coin_value
            .parse::<u128>()
            .map_err(|e| RuntimeError::Runtime {
                details: format!("BundledDepositArgs.coin_value: {e}"),
            })?;
        let json = serde_json::json!({
            "nonce": hex::encode(nonce),
            "color": hex::encode(token),
            "value": value as u64, // 64-bit for the IR coin shape
        });
        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: Some(Value::Null),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &CircuitId::new("deposit"), json, call_options)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("Vault.deposit failed: {e}"),
            })?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }

    pub async fn withdraw(
        &self,
        args: BundledWithdrawArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let nonce = bytes32("BundledWithdrawArgs.qcoin_nonce", &args.qcoin_nonce)?;
        let token = bytes32("BundledWithdrawArgs.qcoin_type", &args.qcoin_type)?;
        let recipient = bytes32("BundledWithdrawArgs.recipient", &args.recipient)?;
        let qcoin_value = args
            .qcoin_value
            .parse::<u128>()
            .map_err(|e| RuntimeError::Runtime {
                details: format!("BundledWithdrawArgs.qcoin_value: {e}"),
            })?;
        let value = args
            .value
            .parse::<u128>()
            .map_err(|e| RuntimeError::Runtime {
                details: format!("BundledWithdrawArgs.value: {e}"),
            })?;
        let json = serde_json::json!({
            "qcoin": {
                "nonce": hex::encode(nonce),
                "color": hex::encode(token),
                "value": qcoin_value as u64,
                "mt_index": args.qcoin_mt_index,
            },
            "recipient": { "bytes": hex::encode(recipient) },
            "value": value as u64,
        });
        let call_options = CallOptions::<Value> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: Some(Value::Null),
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &CircuitId::new("withdraw"), json, call_options)
            .await
            .map_err(|e| RuntimeError::Runtime {
                details: format!("Vault.withdraw failed: {e}"),
            })?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn deploy_vault(
    providers: Arc<ContractProviders>,
    deposit_verifier_key_bytes: Option<Vec<u8>>,
    withdraw_verifier_key_bytes: Option<Vec<u8>>,
    options: BundledDeployOptions,
) -> Result<Arc<DeployedVault>, RuntimeError> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(deposit_verifier_key_bytes) {
        keys.insert("deposit".to_string(), vk);
    }
    if let Some(vk) = vk_from_optional(withdraw_verifier_key_bytes) {
        keys.insert("withdraw".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        VAULT_IR_JSON,
        Arc::new(ZswapKernelWitnesses),
        keys,
    )?);
    let signing_key = into_signing_key(options.signing_key)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: Timestamp::from_secs(options.current_time_secs),
        network_id: options.network_id,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner.clone(), opts)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: format!("deploy_vault failed: {e}"),
        })?;
    let contract_address = *deployed.contract_address();
    Ok(Arc::new(DeployedVault {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    }))
}
