//! Bundled-contract typed handles.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_bundled.rs`. Hosts that
//! already know which shipped contract they want use these typed
//! `deploy_*` / `find_deployed_*` entry points + `Deployed*` Objects
//! instead of threading `runtime-ir.json` through the dynamic
//! [`crate::entry_points::deploy_from_ir`] path. Same pipeline, less
//! ceremony.

use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::executables::{
    deposit_circuit_id, increment_by_circuit_id, increment_circuit_id, mint_circuit_id,
    withdraw_circuit_id, CounterExecutable, DepositArgs, IncrementByArgs, MintArgs,
    MintExecutable, RegistryExecutable, VaultExecutable, WithdrawArgs,
};
use moonproof_runtime::find_deployed_contract::{find_deployed_contract, FindDeployedContractOptions};
use moonproof_runtime::tx_interfaces::{CallOptions, CircuitCallTx};
use moonproof_runtime::types::{CoinPublicKey as RtCoinPublicKey, VerifierKey as RtVerifierKey};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;

use crate::maintenance::FinalizedTxData;
use crate::providers::ContractProviders;

// =============================================================================
// Helpers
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

// =============================================================================
// Common option records
// =============================================================================

/// Options shared by every `deploy_*` entry point.
#[napi(object)]
pub struct BundledDeployOptions {
    /// Tagged-serialized `SigningKey`, optional. When present, the
    /// deploy tx is signed with this key — the host stores the same
    /// key under the contract address via the
    /// [`crate::callbacks::JsPrivateStateProvider`] surface so future
    /// maintenance / replace-authority flows can re-sign.
    pub signing_key_bytes: Option<Buffer>,
    pub current_time_secs: i64,
    pub network_id_label: String,
}

/// Options shared by every `Deployed*` circuit invocation.
#[napi(object)]
pub struct BundledCallOptions {
    pub current_time_secs: i64,
    pub network_id_label: String,
}

/// Result of a successful bundled-contract circuit invocation.
#[napi(object)]
pub struct BundledCallResult {
    pub finalized: FinalizedTxData,
}

// =============================================================================
// Counter — single circuit `increment`, no args, no private state.
// =============================================================================

/// Typed handle to a deployed bundled `Counter` contract.
#[napi]
pub struct DeployedCounter {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<CounterExecutable>>,
}

#[napi]
impl DeployedCounter {
    /// Tagged-serialized `ContractAddress` bytes for the deployed
    /// contract.
    #[napi]
    pub fn contract_address_bytes(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    /// Invoke the `increment` circuit.
    #[napi]
    pub async fn increment(
        &self,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let call_options = CallOptions::<()> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
            .map_err(|e| Error::from_reason(format!("Counter.increment failed: {e}")))?;
        Ok(BundledCallResult {
            finalized: FinalizedTxData::from(result.finalized),
        })
    }
}

/// Deploy a fresh `Counter` contract. `verifier_key_bytes` is
/// optional — pass `null` to use the bundled verifier key compiled
/// into the runtime.
#[napi]
pub async fn deploy_counter(
    providers: &ContractProviders,
    verifier_key_bytes: Option<Buffer>,
    options: BundledDeployOptions,
) -> Result<DeployedCounter> {
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(CounterExecutable::with_verifier_key(vk)),
        None => Arc::new(CounterExecutable::new()),
    };
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions::<CounterExecutable> {
        constructor_args: (),
        initial_private_state: (),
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

/// Attach to an already-deployed `Counter` at `contract_address_bytes`.
#[napi]
pub async fn find_deployed_counter(
    providers: &ContractProviders,
    contract_address_bytes: Buffer,
    verifier_key_bytes: Option<Buffer>,
    signing_key_bytes: Option<Buffer>,
) -> Result<DeployedCounter> {
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(CounterExecutable::with_verifier_key(vk)),
        None => Arc::new(CounterExecutable::new()),
    };
    let address = de_address(&contract_address_bytes)?;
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
// Registry — single circuit `incrementBy(amount: u16)`, private state u64.
// =============================================================================

/// Typed handle to a deployed bundled `Registry` contract.
#[napi]
pub struct DeployedRegistry {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<RegistryExecutable>>,
}

#[napi]
impl DeployedRegistry {
    #[napi]
    pub fn contract_address_bytes(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    /// Invoke the `incrementBy(amount)` circuit. `amount` must fit in
    /// a `u16` (`Uint<16>` in Compact source). NAPI doesn't have a
    /// native `u16` type, so we accept `u32` and bounds-check.
    #[napi]
    pub async fn increment_by(
        &self,
        amount: u32,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let amount = u16::try_from(amount).map_err(|_| {
            Error::from_reason(format!("Registry.increment_by: amount {amount} exceeds u16"))
        })?;
        let call_options = CallOptions::<u64> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(RegistryExecutable::with_verifier_key(vk)),
        None => Arc::new(RegistryExecutable::new()),
    };
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions::<RegistryExecutable> {
        constructor_args: (),
        initial_private_state: 0u64,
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
// Mint — single circuit `mint(domain_sep, value, nonce, recipient)`.
// =============================================================================

/// Typed args for the bundled `Mint` contract's `mint` circuit.
/// `domain_sep` and `nonce` are 32-byte hash outputs; `recipient` is
/// a 32-byte coin public key.
#[napi(object)]
pub struct BundledMintArgs {
    pub domain_sep: Buffer,
    /// Decimal-string `u64` value (NAPI's `i64` doesn't span u64::MAX
    /// — the wire form is decimal so callers can pass the full range).
    pub value: String,
    pub nonce: Buffer,
    pub recipient: Buffer,
}

/// Typed handle to a deployed bundled `Mint` contract.
#[napi]
pub struct DeployedMint {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<MintExecutable>>,
}

#[napi]
impl DeployedMint {
    #[napi]
    pub fn contract_address_bytes(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    /// Invoke the `mint` circuit.
    #[napi]
    pub async fn mint(
        &self,
        args: BundledMintArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        let domain_sep = bytes32("BundledMintArgs.domain_sep", &args.domain_sep)?;
        let nonce = bytes32("BundledMintArgs.nonce", &args.nonce)?;
        let recipient = bytes32("BundledMintArgs.recipient", &args.recipient)?;
        let value = args
            .value
            .parse::<u64>()
            .map_err(|e| Error::from_reason(format!("BundledMintArgs.value: {e}")))?;
        let typed = MintArgs {
            domain_sep: midnight_transient_crypto::hash::HashOutput(domain_sep),
            value,
            nonce: midnight_transient_crypto::hash::HashOutput(nonce),
            recipient: RtCoinPublicKey(recipient),
        };
        let call_options = CallOptions::<()> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
    let executable = match vk_from_optional(verifier_key_bytes) {
        Some(vk) => Arc::new(MintExecutable::with_verifier_key(vk)),
        None => Arc::new(MintExecutable::new()),
    };
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions::<MintExecutable> {
        constructor_args: (),
        initial_private_state: (),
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
// Vault — `deposit(coin)` + `withdraw(qcoin, recipient, value)`.
// =============================================================================

/// Typed args for the bundled `Vault` contract's `deposit` circuit.
#[napi(object)]
pub struct BundledDepositArgs {
    /// 32-byte coin nonce.
    pub coin_nonce: Buffer,
    /// 32-byte token type (color).
    pub coin_type: Buffer,
    /// Decimal-string `u128` coin value.
    pub coin_value: String,
}

/// Typed args for the bundled `Vault` contract's `withdraw` circuit.
#[napi(object)]
pub struct BundledWithdrawArgs {
    pub qcoin_nonce: Buffer,
    pub qcoin_type: Buffer,
    pub qcoin_value: String,
    /// Merkle-tree index for the coin in the on-chain commitment
    /// tree.
    pub qcoin_mt_index: i64,
    /// 32-byte recipient coin public key.
    pub recipient: Buffer,
    /// Decimal-string `u128` amount to send to `recipient`.
    pub value: String,
}

/// Typed handle to a deployed bundled `Vault` contract.
#[napi]
pub struct DeployedVault {
    contract_address: ContractAddress,
    call_tx: Arc<CircuitCallTx<VaultExecutable>>,
}

#[napi]
impl DeployedVault {
    #[napi]
    pub fn contract_address_bytes(&self) -> Result<Buffer> {
        ser_address(&self.contract_address)
    }

    #[napi]
    pub async fn deposit(
        &self,
        args: BundledDepositArgs,
        options: BundledCallOptions,
    ) -> Result<BundledCallResult> {
        use midnight_coin_structure::coin::{Info as CoinInfo, Nonce, ShieldedTokenType};
        use midnight_transient_crypto::hash::HashOutput;
        let nonce = bytes32("BundledDepositArgs.coin_nonce", &args.coin_nonce)?;
        let token = bytes32("BundledDepositArgs.coin_type", &args.coin_type)?;
        let value = args
            .coin_value
            .parse::<u128>()
            .map_err(|e| Error::from_reason(format!("BundledDepositArgs.coin_value: {e}")))?;
        let coin = CoinInfo {
            nonce: Nonce(HashOutput(nonce)),
            type_: ShieldedTokenType(HashOutput(token)),
            value,
        };
        let typed = DepositArgs { coin };
        let call_options = CallOptions::<()> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
                &deposit_circuit_id(),
                typed.to_aligned_values(),
                call_options,
            )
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
        use midnight_coin_structure::coin::{Nonce, QualifiedInfo as QualifiedCoinInfo, ShieldedTokenType};
        use midnight_transient_crypto::hash::HashOutput;
        let nonce = bytes32("BundledWithdrawArgs.qcoin_nonce", &args.qcoin_nonce)?;
        let token = bytes32("BundledWithdrawArgs.qcoin_type", &args.qcoin_type)?;
        let recipient = bytes32("BundledWithdrawArgs.recipient", &args.recipient)?;
        let qcoin_value = args
            .qcoin_value
            .parse::<u128>()
            .map_err(|e| Error::from_reason(format!("BundledWithdrawArgs.qcoin_value: {e}")))?;
        let value = args
            .value
            .parse::<u128>()
            .map_err(|e| Error::from_reason(format!("BundledWithdrawArgs.value: {e}")))?;
        let mt_index = u64::try_from(args.qcoin_mt_index.max(0)).unwrap_or(0);
        let qcoin = QualifiedCoinInfo {
            nonce: Nonce(HashOutput(nonce)),
            type_: ShieldedTokenType(HashOutput(token)),
            value: qcoin_value,
            mt_index,
        };
        let typed = WithdrawArgs {
            qcoin,
            recipient: RtCoinPublicKey(recipient),
            value,
        };
        let call_options = CallOptions::<()> {
            current_time: current_time(options.current_time_secs),
            network_id: options.network_id_label,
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
                &withdraw_circuit_id(),
                typed.to_aligned_values(),
                call_options,
            )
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
    let mut exec = VaultExecutable::new();
    if let Some(vk) = vk_from_optional(deposit_verifier_key_bytes) {
        exec = exec.with_deposit_verifier_key(vk);
    }
    if let Some(vk) = vk_from_optional(withdraw_verifier_key_bytes) {
        exec = exec.with_withdraw_verifier_key(vk);
    }
    let executable = Arc::new(exec);
    let signing_key = signing_key_from_optional(options.signing_key_bytes)?;
    let opts = DeployContractOptions::<VaultExecutable> {
        constructor_args: (),
        initial_private_state: (),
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
