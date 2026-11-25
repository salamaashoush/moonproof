//! End-to-end test: drive the vault contract's `runtime-ir.cbor`
//! through the generic [`IrExecutable`].
//!
//! Vault has two provable circuits — `deposit(coin)` and
//! `withdraw(qcoin, recipient, value)` — and exercises the input
//! flow (sendShielded) plus the output flow (receiveShielded) of the
//! shielded-coin kernel ops.


use std::collections::BTreeMap;
use std::sync::Arc;

use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};

#[derive(Debug, Default)]
struct VaultWitnesses;

impl Witnesses for VaultWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapInput" | "createZswapOutput" => {
                Ok(moonproof_runtime::witnesses::WitnessResult {
                    observed: moonproof_runtime_ir::RuntimeValue::Array(Vec::new()),
                    next_private_state: private_state.clone(),
                })
            }
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' for vault contract"
            ))),
        }
    }
}

fn vault_ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/vault.cbor");
    p
}

fn dummy_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0xABu8; 32]).expect("32 bytes parse")
}

fn dummy_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0u8; 32])
}

fn dummy_contract_address() -> ContractAddress {
    ContractAddress(HashOutput([0xCDu8; 32]))
}

#[tokio::test]
async fn ir_executable_vault_provable_circuits_match_ir() {
    let exec =
        IrExecutable::from_path(vault_ir_path(), Arc::new(VaultWitnesses)).expect("vault IR loads");
    let names: Vec<String> = exec
        .provable_circuit_ids()
        .iter()
        .map(|c| c.as_str().to_owned())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"deposit".to_string()));
    assert!(names.contains(&"withdraw".to_string()));
}

#[tokio::test]
async fn ir_executable_vault_initialize_registers_both_circuits() {
    let exec =
        IrExecutable::from_path(vault_ir_path(), Arc::new(VaultWitnesses)).expect("vault IR loads");
    let init = exec
        .initialize(
            ConstructorContext {
                initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
                coin_public_key: dummy_coin_public_key(),
                signing_key: dummy_signing_key(),
                time: None,
            },
            moonproof_runtime_ir::RuntimeValue::Null,
        )
        .await
        .expect("vault initialize succeeds");
    use moonproof_ledger::onchain_runtime::state::EntryPointBuf;
    let dep: EntryPointBuf = b"deposit".as_ref().into();
    let wit: EntryPointBuf = b"withdraw".as_ref().into();
    assert!(init.initial_contract_state.operations.get(&dep).is_some());
    assert!(init.initial_contract_state.operations.get(&wit).is_some());
}

#[tokio::test]
async fn ir_executable_vault_deposit_executes_without_unimplemented() {
    let exec =
        IrExecutable::from_path(vault_ir_path(), Arc::new(VaultWitnesses)).expect("vault IR loads");
    let init = exec
        .initialize(
            ConstructorContext {
                initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
                coin_public_key: dummy_coin_public_key(),
                signing_key: dummy_signing_key(),
                time: None,
            },
            moonproof_runtime_ir::RuntimeValue::Null,
        )
        .await
        .unwrap();

    let coin = {
        let mut obj = BTreeMap::new();
        obj.insert("nonce".to_string(), Value::Bytes(vec![0x11u8; 32]));
        obj.insert("color".to_string(), Value::Bytes(vec![0x22u8; 32]));
        obj.insert("value".to_string(), Value::Int(1_000));
        Value::Object(obj)
    };

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit("deposit", call_ctx, coin)
        .await
        .expect("vault.deposit executes (kernel_self + kernel_claim_zswap_coin_receive)");
    assert!(!result.public_transcript.is_empty());
    assert_eq!(result.popeq_read_results.len(), 1);
    assert_eq!(result.private_transcript_outputs.len(), 1);
}

#[tokio::test]
async fn ir_executable_vault_withdraw_executes_without_unimplemented() {
    let exec =
        IrExecutable::from_path(vault_ir_path(), Arc::new(VaultWitnesses)).expect("vault IR loads");
    let init = exec
        .initialize(
            ConstructorContext {
                initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
                coin_public_key: dummy_coin_public_key(),
                signing_key: dummy_signing_key(),
                time: None,
            },
            moonproof_runtime_ir::RuntimeValue::Null,
        )
        .await
        .unwrap();

    // withdraw takes 3 args: qcoin (struct), recipient (struct), value (uint128)
    let args = {
        let mut qcoin = BTreeMap::new();
        qcoin.insert("nonce".to_string(), Value::Bytes(vec![0x11u8; 32]));
        qcoin.insert("color".to_string(), Value::Bytes(vec![0x22u8; 32]));
        qcoin.insert("value".to_string(), Value::Int(1_000));
        qcoin.insert("mt_index".to_string(), Value::Int(7));
        let mut recipient = BTreeMap::new();
        recipient.insert("bytes".to_string(), Value::Bytes(vec![0x99u8; 32]));
        let mut obj = BTreeMap::new();
        obj.insert("qcoin".to_string(), Value::Object(qcoin));
        obj.insert("recipient".to_string(), Value::Object(recipient));
        obj.insert("value".to_string(), Value::Int(1_000));
        Value::Object(obj)
    };

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit("withdraw", call_ctx, args)
        .await
        .expect("vault.withdraw executes (sendShielded full-value path)");
    assert!(!result.public_transcript.is_empty());
    assert_eq!(result.popeq_read_results.len(), 1);
    assert!(result.private_transcript_outputs.len() >= 2);
}
