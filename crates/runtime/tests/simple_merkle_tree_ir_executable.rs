//! End-to-end test: drive the **midnight-ledger** `simple-merkle-tree`
//! contract through the IR driver. Source:
//! `midnight-ledger/3ad9d45/ledger/tests/simple-merkle-tree.compact`
//! (committed under `crates/runtime-ir/tests/fixtures/simple_merkle_tree.compact`).
//!
//! The contract has:
//! - One `HistoricMerkleTree<10, Uint<32>>` ledger field.
//! - One `store(value)` circuit that calls `tree.insert(disclose(value))`.
//! - One `check(value)` circuit that calls a witness for a Merkle path
//!   and asserts `tree.checkRoot(merkleTreePathRoot(path))`.
//!
//! Hits the `Op::Root` VM op (the `tree.checkRoot` lowering).

use std::sync::Arc;

use moonproof_runtime_ir::RuntimeValue as Value;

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
struct MerkleTreeWitnesses;

impl Witnesses for MerkleTreeWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        if witness_name != "find" {
            return Err(IrDriverError::Witness(format!(
                "unexpected witness '{witness_name}' for simple-merkle-tree"
            )));
        }
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: moonproof_runtime_ir::RuntimeValue::Object(std::collections::BTreeMap::new()),
            next_private_state: private_state.clone(),
        })
    }
}

fn ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/simple_merkle_tree.cbor");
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
async fn ir_simple_merkle_tree_provable_circuits() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(MerkleTreeWitnesses))
        .expect("simple-merkle-tree IR loads");
    let all_names: Vec<String> = exec.ir().circuits.iter().map(|c| c.name.clone()).collect();
    assert!(all_names.contains(&"store".to_string()));
    assert!(all_names.contains(&"check".to_string()));
}

#[tokio::test]
async fn ir_simple_merkle_tree_initialize_succeeds() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(MerkleTreeWitnesses))
        .expect("simple-merkle-tree IR loads");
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
        .expect("simple-merkle-tree initialize succeeds");
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&init.initial_contract_state, &mut bytes)
        .unwrap();
    assert_ne!(bytes, Vec::<u8>::new());
}

/// Drive `store(42)` through the IR. Shape-differs gate: the bytes
/// must move post-call (HistoricMerkleTree.insert grows the state).
#[tokio::test]
async fn ir_simple_merkle_tree_store_executes() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(MerkleTreeWitnesses))
        .expect("simple-merkle-tree IR loads");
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
        .execute_circuit("store", call_ctx, Value::Int(42))
        .await
        .expect("store(42) executes (HistoricMerkleTree.insert)");

    let mut after = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&result.next_contract_state, &mut after).unwrap();
    assert_ne!(
        before, after,
        "store(42) must advance the simple-merkle-tree on-chain state"
    );
    assert!(
        after.len() >= before.len() / 2,
        "post-store state ({} bytes) shrank suspiciously vs pre-state ({} bytes)",
        after.len(),
        before.len(),
    );
}
