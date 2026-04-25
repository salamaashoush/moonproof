//! Bundled contracts — typed FFI wrappers around moonproof-runtime's
//! shipped Rust [`ContractExecutable`] impls.
//!
//! These are conveniences. Every bundled contract can also be
//! deployed and called via the dynamic
//! [`crate::runtime_entry_points::deploy_from_ir`] path; the typed
//! wrappers here just save hosts from threading the contract's
//! `runtime-ir.json` through the IR driver when they already know
//! they want one of the shipped contracts.
//!
//! Counter and Registry are exposed as full typed handles (no
//! constructor args, simple per-circuit arg shapes). Mint and Vault
//! ride the same type-erased pattern via JSON-encoded arg payloads,
//! since their args carry midnight `HashOutput` / `CoinInfo` /
//! `QualifiedCoinInfo` types that don't lift natively.

use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::executables::{
    increment_by_circuit_id, increment_circuit_id, mint_circuit_id, CounterExecutable,
    IncrementByArgs, MintArgs, MintExecutable, RegistryExecutable,
};
use moonproof_runtime::find_deployed_contract::{find_deployed_contract, FindDeployedContractOptions};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::types::{CoinPublicKey as RustCoinPublicKey, VerifierKey as RustVerifierKey};
use rand::rngs::OsRng;

use crate::runtime::FinalizedTxData;
use crate::runtime_providers::{
    ContractAddressBytes, ContractProviders, RuntimeError, SigningKeyBytes,
};

// =============================================================================
// Common deploy-options shape.
// =============================================================================

/// Shared options for every `deploy_<bundled>` entry point.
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

// =============================================================================
// Counter — single circuit `increment`, no args, no private state.
// =============================================================================

#[derive(uniffi::Object)]
pub struct DeployedCounter {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<CounterExecutable>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedCounter {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    /// Invoke the `increment` circuit.
    pub async fn increment(
        &self,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let call_options = CallOptions::<()> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(&mut rng, &increment_circuit_id(), Vec::new(), call_options)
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(CounterExecutable::with_verifier_key(vk)),
        None => Arc::new(CounterExecutable::new()),
    };
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
    let opts = DeployContractOptions::<CounterExecutable> {
        constructor_args: (),
        initial_private_state: (),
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(CounterExecutable::with_verifier_key(vk)),
        None => Arc::new(CounterExecutable::new()),
    };
    let address = contract_address.into_rust().map_err(RuntimeError::from)?;
    let signing_key = match signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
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
    call_tx: Arc<CircuitCallTx<RegistryExecutable>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedRegistry {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    /// Invoke the `incrementBy(amount)` circuit. `amount` must fit in
    /// a `u16` (`Uint<16>` in Compact source).
    pub async fn increment_by(
        &self,
        amount: u16,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let call_options = CallOptions::<u64> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let args = IncrementByArgs { amount }.to_aligned_values();
        let result = self
            .call_tx
            .call(&mut rng, &increment_by_circuit_id(), args, call_options)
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(RegistryExecutable::with_verifier_key(vk)),
        None => Arc::new(RegistryExecutable::new()),
    };
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
    let opts = DeployContractOptions::<RegistryExecutable> {
        constructor_args: (),
        initial_private_state: 0u64,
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
// Mint — single circuit `mint(domain_sep, value, nonce, recipient)`.
// =============================================================================

/// Typed args for the bundled mint contract's `mint` circuit.
/// `domain_sep` and `nonce` are 32-byte hash outputs (hex on the
/// wire); `recipient` is a 32-byte coin public key.
#[derive(Clone, uniffi::Record)]
pub struct BundledMintArgs {
    pub domain_sep: Vec<u8>,
    pub value: u64,
    pub nonce: Vec<u8>,
    pub recipient: Vec<u8>,
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32], RuntimeError> {
    <[u8; 32]>::try_from(v).map_err(|_| RuntimeError::Runtime {
        details: format!("{name}: expected 32 bytes, got {}", v.len()),
    })
}

#[derive(uniffi::Object)]
pub struct DeployedMint {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<MintExecutable>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DeployedMint {
    pub fn contract_address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        ContractAddressBytes::from_rust(&self.contract_address).map_err(Into::into)
    }

    /// Invoke the `mint` circuit.
    pub async fn mint(
        &self,
        args: BundledMintArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult, RuntimeError> {
        let domain_sep = bytes32("BundledMintArgs.domain_sep", &args.domain_sep)?;
        let nonce = bytes32("BundledMintArgs.nonce", &args.nonce)?;
        let recipient = bytes32("BundledMintArgs.recipient", &args.recipient)?;
        let typed = MintArgs {
            domain_sep: midnight_transient_crypto::hash::HashOutput(domain_sep),
            value: args.value,
            nonce: midnight_transient_crypto::hash::HashOutput(nonce),
            recipient: RustCoinPublicKey(recipient),
        };
        let call_options = CallOptions::<()> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(
                &mut rng,
                &mint_circuit_id(),
                typed.to_aligned_values(),
                call_options,
            )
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(MintExecutable::with_verifier_key(vk)),
        None => Arc::new(MintExecutable::new()),
    };
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
    let opts = DeployContractOptions::<MintExecutable> {
        constructor_args: (),
        initial_private_state: (),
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
//
// Vault's args carry midnight `CoinInfo` / `QualifiedCoinInfo` — the
// FFI surface accepts the constituent fields as primitives and the
// typed Args struct constructs them internally.
// =============================================================================

#[derive(Clone, uniffi::Record)]
pub struct BundledDepositArgs {
    /// 32-byte coin nonce.
    pub coin_nonce: Vec<u8>,
    /// 32-byte token type (color).
    pub coin_type: Vec<u8>,
    /// Decimal-string `u128` coin value.
    pub coin_value: String,
}

#[derive(Clone, uniffi::Record)]
pub struct BundledWithdrawArgs {
    pub qcoin_nonce: Vec<u8>,
    pub qcoin_type: Vec<u8>,
    pub qcoin_value: String,
    /// Merkle-tree index for the coin in the on-chain commitment
    /// tree.
    pub qcoin_mt_index: u64,
    /// 32-byte recipient coin public key.
    pub recipient: Vec<u8>,
    /// Decimal-string `u128` amount to send to `recipient`.
    pub value: String,
}

#[derive(uniffi::Object)]
pub struct DeployedVault {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<moonproof_runtime::executables::VaultExecutable>>,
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
        use midnight_coin_structure::coin::{
            Info as CoinInfo, Nonce, ShieldedTokenType,
        };
        use midnight_transient_crypto::hash::HashOutput;
        let nonce = bytes32("BundledDepositArgs.coin_nonce", &args.coin_nonce)?;
        let token = bytes32("BundledDepositArgs.coin_type", &args.coin_type)?;
        let value = args
            .coin_value
            .parse::<u128>()
            .map_err(|e| RuntimeError::Runtime {
                details: format!("BundledDepositArgs.coin_value: {e}"),
            })?;
        let coin = CoinInfo {
            nonce: Nonce(HashOutput(nonce)),
            type_: ShieldedTokenType(HashOutput(token)),
            value,
        };
        let typed =
            moonproof_runtime::executables::DepositArgs { coin };
        let call_options = CallOptions::<()> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(
                &mut rng,
                &moonproof_runtime::executables::deposit_circuit_id(),
                typed.to_aligned_values(),
                call_options,
            )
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
        use midnight_coin_structure::coin::{
            Nonce, QualifiedInfo as QualifiedCoinInfo, ShieldedTokenType,
        };
        use midnight_transient_crypto::hash::HashOutput;
        let nonce = bytes32("BundledWithdrawArgs.qcoin_nonce", &args.qcoin_nonce)?;
        let token = bytes32("BundledWithdrawArgs.qcoin_type", &args.qcoin_type)?;
        let recipient = bytes32("BundledWithdrawArgs.recipient", &args.recipient)?;
        let qcoin_value =
            args.qcoin_value
                .parse::<u128>()
                .map_err(|e| RuntimeError::Runtime {
                    details: format!("BundledWithdrawArgs.qcoin_value: {e}"),
                })?;
        let value = args.value.parse::<u128>().map_err(|e| RuntimeError::Runtime {
            details: format!("BundledWithdrawArgs.value: {e}"),
        })?;
        let qcoin = QualifiedCoinInfo {
            nonce: Nonce(HashOutput(nonce)),
            type_: ShieldedTokenType(HashOutput(token)),
            value: qcoin_value,
            mt_index: args.qcoin_mt_index,
        };
        let typed = moonproof_runtime::executables::WithdrawArgs {
            qcoin,
            recipient: RustCoinPublicKey(recipient),
            value,
        };
        let call_options = CallOptions::<()> {
            current_time: Timestamp::from_secs(options.current_time_secs),
            network_id: options.network_id,
            fee_balancing: None,
            initial_private_state: None,
            serialize_next_private_state: None,
            additional_coin_enc_public_key_mappings: None,
        };
        let mut rng = OsRng;
        let result = self
            .call_tx
            .call(
                &mut rng,
                &moonproof_runtime::executables::withdraw_circuit_id(),
                typed.to_aligned_values(),
                call_options,
            )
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
    use moonproof_runtime::executables::VaultExecutable;
    let mut exec = VaultExecutable::new();
    if let Some(vk) = vk_from_optional(deposit_verifier_key_bytes) {
        exec = exec.with_deposit_verifier_key(vk);
    }
    if let Some(vk) = vk_from_optional(withdraw_verifier_key_bytes) {
        exec = exec.with_withdraw_verifier_key(vk);
    }
    let executable = Arc::new(exec);
    let signing_key = match options.signing_key {
        None => None,
        Some(sk) => Some(sk.into_rust().map_err(RuntimeError::from)?),
    };
    let opts = DeployContractOptions::<VaultExecutable> {
        constructor_args: (),
        initial_private_state: (),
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
