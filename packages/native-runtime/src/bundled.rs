//! Bundled-contract typed handles.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_bundled.rs`. Hosts that
//! already know which shipped contract they want use these typed
//! `deploy_*` / `find_deployed_*` entry points + `Deployed*` Objects
//! instead of threading `runtime-ir.json` through the dynamic
//! [`crate::entry_points::deploy_from_ir`] path. Same pipeline, less
//! ceremony.

use std::collections::HashMap;
use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::find_deployed_contract::{
    find_deployed_contract, FindDeployedContractOptions,
};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::types::{CircuitId, VerifierKey as RtVerifierKey};
use moonproof_runtime::witnesses::WitnessResult;
use moonproof_runtime::{IrDriverError, IrExecutable, NoWitnesses, Witnesses as DriverWitnesses};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;
use serde_json::Value;

use crate::maintenance::FinalizedTxData;
use crate::providers::ContractProviders;

const COUNTER_IR_JSON: &str =
    include_str!("../../../crates/test-fixtures/contracts/counter/runtime-ir.json");
const REGISTRY_IR_JSON: &str =
    include_str!("../../../crates/test-fixtures/contracts/registry/runtime-ir.json");
const MINT_IR_JSON: &str =
    include_str!("../../../crates/test-fixtures/contracts/mint/runtime-ir.json");
const VAULT_IR_JSON: &str =
    include_str!("../../../crates/test-fixtures/contracts/vault/runtime-ir.json");

// =============================================================================
// Helpers.
// =============================================================================

fn de_address(bytes: &[u8]) -> Result<ContractAddress> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn ser_address(addr: &ContractAddress) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(64);
    tagged_serialize(addr, &mut buf)
        .map_err(|e| Error::from_reason(format!("ContractAddress serialize: {e}")))?;
    Ok(Buffer::from(buf))
}

fn de_signing_key(bytes: &[u8]) -> Result<midnight_base_crypto::signatures::SigningKey> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("SigningKey deserialize: {e}")))
}

fn vk_from_optional(buf: Option<Buffer>) -> Option<RtVerifierKey> {
    buf.map(|b| RtVerifierKey::new(b.to_vec()))
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(v)
        .map_err(|_| Error::from_reason(format!("{name}: expected 32 bytes, got {}", v.len())))
}

fn current_time(secs: i64) -> Timestamp {
    Timestamp::from_secs(u64::try_from(secs.max(0)).unwrap_or(0))
}

fn signing_key_from_optional(
    buf: Option<Buffer>,
) -> Result<Option<midnight_base_crypto::signatures::SigningKey>> {
    match buf {
        None => Ok(None),
        Some(b) => Ok(Some(de_signing_key(&b)?)),
    }
}

fn build_executable<W: DriverWitnesses + 'static>(
    ir_json: &str,
    witnesses: Arc<W>,
    keys: HashMap<String, RtVerifierKey>,
) -> Result<IrExecutable<W>> {
    let mut exec = IrExecutable::from_json_str(ir_json, witnesses)
        .map_err(|e| Error::from_reason(format!("IrExecutable::from_json_str: {e}")))?;
    if !keys.is_empty() {
        exec = exec.with_verifier_keys(keys);
    }
    Ok(exec)
}

// =============================================================================
// Witnesses for stateful bundled contracts.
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
// Common options.
// =============================================================================

#[napi(object)]
pub struct BundledDeployOptions {
    pub signing_key_bytes: Option<Buffer>,
    pub current_time_secs: i64,
    pub network_id_label: String,
}

#[napi(object)]
pub struct BundledCallOptions {
    pub current_time_secs: i64,
    pub network_id_label: String,
}

#[napi(object)]
pub struct BundledCallResult {
    pub finalized: FinalizedTxData,
}

// =============================================================================
// Counter.
// =============================================================================

#[napi]
pub struct DeployedCounter {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<NoWitnesses>>,
}

#[napi]
impl DeployedCounter {
    #[napi]
    pub fn contract_address(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    #[napi]
    pub async fn increment(&self, options: BundledCallOptions) -> Result<BundledCallResult> {
        let call_options = CallOptions::<Value> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Counter.increment failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[napi]
pub async fn deploy_counter(
    providers: &ContractProviders,
    verifier_key_bytes: Option<Buffer>,
    options: BundledDeployOptions,
) -> Result<DeployedCounter> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("increment".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        COUNTER_IR_JSON,
        Arc::new(NoWitnesses),
        keys,
    )?);
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: current_time(options.current_time_secs),
        network_id: options.network_id_label,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner(), opts)
        .await
        .map_err(|e| Error::from_reason(format!("deploy_counter failed: {e}")))?;
    let contract_address = *deployed.contract_address();
    Ok(DeployedCounter {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    })
}

#[napi]
pub async fn find_deployed_counter(
    providers: &ContractProviders,
    contract_address: Buffer,
    verifier_key_bytes: Option<Buffer>,
    signing_key_bytes: Option<Buffer>,
) -> Result<DeployedCounter> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("increment".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        COUNTER_IR_JSON,
        Arc::new(NoWitnesses),
        keys,
    )?);
    let address = de_address(&contract_address)?;
    let signing_key = signing_key_from_optional(signing_key_bytes)?;
    let opts = FindDeployedContractOptions {
        contract_address: address,
        signing_key,
        private_state_id: None,
        initial_private_state_bytes: None,
    };
    let mut rng = OsRng;
    let found = find_deployed_contract(&mut rng, executable, providers.inner(), opts)
        .await
        .map_err(|e| Error::from_reason(format!("find_deployed_counter failed: {e}")))?;
    let contract_address = *found.call_tx.contract_address();
    Ok(DeployedCounter {
        contract_address,
        call_tx: Arc::new(found.call_tx),
    })
}

// =============================================================================
// Registry.
// =============================================================================

#[napi]
pub struct DeployedRegistry {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<LocalCountWitnesses>>,
}

#[napi]
impl DeployedRegistry {
    #[napi]
    pub fn contract_address(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    #[napi]
    pub async fn increment_by(
        &self,
        amount: u32,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        if amount > u32::from(u16::MAX) {
            return Err(Error::from_reason(format!(
                "Registry.increment_by: amount {amount} exceeds u16::MAX"
            )));
        }
        let call_options = CallOptions::<Value> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Registry.increment_by failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[napi]
pub async fn deploy_registry(
    providers: &ContractProviders,
    verifier_key_bytes: Option<Buffer>,
    options: BundledDeployOptions,
) -> Result<DeployedRegistry> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("incrementBy".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        REGISTRY_IR_JSON,
        Arc::new(LocalCountWitnesses),
        keys,
    )?);
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Number(0u64.into()),
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: current_time(options.current_time_secs),
        network_id: options.network_id_label,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner(), opts)
        .await
        .map_err(|e| Error::from_reason(format!("deploy_registry failed: {e}")))?;
    let contract_address = *deployed.contract_address();
    Ok(DeployedRegistry {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    })
}

// =============================================================================
// Mint.
// =============================================================================

#[napi(object)]
pub struct BundledMintArgs {
    pub domain_sep: Buffer,
    pub value: i64,
    pub nonce: Buffer,
    pub recipient: Buffer,
}

#[napi]
pub struct DeployedMint {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<ZswapKernelWitnesses>>,
}

#[napi]
impl DeployedMint {
    #[napi]
    pub fn contract_address(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    #[napi]
    pub async fn mint(
        &self,
        args: BundledMintArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let domain_sep = bytes32("BundledMintArgs.domain_sep", &args.domain_sep)?;
        let nonce = bytes32("BundledMintArgs.nonce", &args.nonce)?;
        let recipient = bytes32("BundledMintArgs.recipient", &args.recipient)?;
        let value: u64 = u64::try_from(args.value.max(0))
            .map_err(|e| Error::from_reason(format!("BundledMintArgs.value: {e}")))?;
        let json = serde_json::json!({
            "domainSep": hex::encode(domain_sep),
            "value": value,
            "nonce": hex::encode(nonce),
            "recipient": { "bytes": hex::encode(recipient) },
        });
        let call_options = CallOptions::<Value> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Mint.mint failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[napi]
pub async fn deploy_mint(
    providers: &ContractProviders,
    verifier_key_bytes: Option<Buffer>,
    options: BundledDeployOptions,
) -> Result<DeployedMint> {
    let mut keys = HashMap::new();
    if let Some(vk) = vk_from_optional(verifier_key_bytes) {
        keys.insert("mint".to_string(), vk);
    }
    let executable = Arc::new(build_executable(
        MINT_IR_JSON,
        Arc::new(ZswapKernelWitnesses),
        keys,
    )?);
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: current_time(options.current_time_secs),
        network_id: options.network_id_label,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner(), opts)
        .await
        .map_err(|e| Error::from_reason(format!("deploy_mint failed: {e}")))?;
    let contract_address = *deployed.contract_address();
    Ok(DeployedMint {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    })
}

// =============================================================================
// Vault.
// =============================================================================

#[napi(object)]
pub struct BundledDepositArgs {
    pub coin_nonce: Buffer,
    pub coin_type: Buffer,
    pub coin_value: String,
}

#[napi(object)]
pub struct BundledWithdrawArgs {
    pub qcoin_nonce: Buffer,
    pub qcoin_type: Buffer,
    pub qcoin_value: String,
    pub qcoin_mt_index: i64,
    pub recipient: Buffer,
    pub value: String,
}

#[napi]
pub struct DeployedVault {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<ZswapKernelWitnesses>>,
}

#[napi]
impl DeployedVault {
    #[napi]
    pub fn contract_address(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    #[napi]
    pub async fn deposit(
        &self,
        args: BundledDepositArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let nonce = bytes32("BundledDepositArgs.coin_nonce", &args.coin_nonce)?;
        let token = bytes32("BundledDepositArgs.coin_type", &args.coin_type)?;
        let value = args
            .coin_value
            .parse::<u64>()
            .map_err(|e| Error::from_reason(format!("BundledDepositArgs.coin_value: {e}")))?;
        let json = serde_json::json!({
            "nonce": hex::encode(nonce),
            "color": hex::encode(token),
            "value": value,
        });
        let call_options = CallOptions::<Value> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Vault.deposit failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }

    #[napi]
    pub async fn withdraw(
        &self,
        args: BundledWithdrawArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let nonce = bytes32("BundledWithdrawArgs.qcoin_nonce", &args.qcoin_nonce)?;
        let token = bytes32("BundledWithdrawArgs.qcoin_type", &args.qcoin_type)?;
        let recipient = bytes32("BundledWithdrawArgs.recipient", &args.recipient)?;
        let qcoin_value = args
            .qcoin_value
            .parse::<u64>()
            .map_err(|e| Error::from_reason(format!("BundledWithdrawArgs.qcoin_value: {e}")))?;
        let value = args
            .value
            .parse::<u64>()
            .map_err(|e| Error::from_reason(format!("BundledWithdrawArgs.value: {e}")))?;
        let mt_index: u64 = u64::try_from(args.qcoin_mt_index.max(0))
            .map_err(|e| Error::from_reason(format!("BundledWithdrawArgs.qcoin_mt_index: {e}")))?;
        let json = serde_json::json!({
            "qcoin": {
                "nonce": hex::encode(nonce),
                "color": hex::encode(token),
                "value": qcoin_value,
                "mt_index": mt_index,
            },
            "recipient": { "bytes": hex::encode(recipient) },
            "value": value,
        });
        let call_options = CallOptions::<Value> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Vault.withdraw failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

#[napi]
pub async fn deploy_vault(
    providers: &ContractProviders,
    deposit_verifier_key_bytes: Option<Buffer>,
    withdraw_verifier_key_bytes: Option<Buffer>,
    options: BundledDeployOptions,
) -> Result<DeployedVault> {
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
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key,
        additional_coin_enc_public_key_mappings: None,
        current_time: current_time(options.current_time_secs),
        network_id: options.network_id_label,
        persistent_state: None,
        fee_balancing: None,
    };
    let mut rng = OsRng;
    let deployed = deploy_contract(&mut rng, executable, providers.inner(), opts)
        .await
        .map_err(|e| Error::from_reason(format!("deploy_vault failed: {e}")))?;
    let contract_address = *deployed.contract_address();
    Ok(DeployedVault {
        contract_address,
        call_tx: Arc::new(deployed.call_tx),
    })
}
