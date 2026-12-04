//! End-to-end test: drive the **midnight-ledger** `composable-outer`
//! contract through the IR driver. Exercises:
//!
//! - `transientCommit` native circuit (Poseidon commit)
//! - `kernel.claimContractCall` ADT-op (kernel-class operation)
//! - `Opaque<"string">` ledger field (with witness producing such)
//! - `Field`-typed witness output (`tmpCallRand`)

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::signatures::SigningKey;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};

#[derive(Debug, Default)]
struct ComposableOuterWitnesses;

impl Witnesses for ComposableOuterWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        let observed = match witness_name {
            "tmpDoCall" => moonproof_runtime_ir::RuntimeValue::String("hello".to_string()),
            "tmpCallRand" => {
                let mut bytes = vec![0u8; 32];
                bytes[0] = 42;
                moonproof_runtime_ir::RuntimeValue::Bytes(bytes)
            }
            other => {
                return Err(IrDriverError::Witness(format!(
                    "unexpected witness '{other}' for composable-outer"
                )));
            }
        };
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed,
            next_private_state: private_state.clone(),
        })
    }
}

fn ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/composable_outer.mpir");
    p
}

fn dummy_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32]).expect("32 bytes parse")
}

fn dummy_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0u8; 32])
}

fn dummy_contract_address() -> ContractAddress {
    ContractAddress(HashOutput([0x77u8; 32]))
}

#[tokio::test]
async fn ir_composable_outer_provable_circuits() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(ComposableOuterWitnesses))
        .expect("composable-outer IR loads");
    let names: Vec<String> = exec.ir().circuits.iter().map(|c| c.name.clone()).collect();
    assert!(names.contains(&"update".to_string()));
}

#[tokio::test]
async fn ir_composable_outer_initialize_succeeds() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(ComposableOuterWitnesses))
        .expect("composable-outer IR loads");
    exec.initialize(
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
    .expect("composable-outer initialize");
}

/// `update()` exercises witness `tmpDoCall` + witness `tmpCallRand` +
/// native `transientCommit` + kernel ADT-op `claimContractCall` + a
/// public ledger write. Shape-differs gate.
#[tokio::test]
async fn ir_composable_outer_update_executes() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(ComposableOuterWitnesses))
        .expect("composable-outer IR loads");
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

    let mut before = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut before)
        .unwrap();

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = exec
        .execute_circuit("update", call_ctx, moonproof_runtime_ir::RuntimeValue::Null)
        .await
        .expect("update() executes (transientCommit + claimContractCall)");

    assert_eq!(result.private_transcript_outputs.len(), 2);

    let mut after = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&result.next_contract_state, &mut after).unwrap();
    assert_ne!(
        before, after,
        "update() must advance the composable-outer state"
    );
    assert!(after.len() >= before.len() / 2);
}
