//! End-to-end test: drive the `synthetic_max_sizeof` fixture through
//! the generic [`IrExecutable`].
//!
//! This fixture exercises the `{vm: max-sizeof, type: T}` aligned-
//! value VM wrapper that compactc emits inside `concat` ops in the
//! `List.head` recipe — and the wrapping `{vm: add, left: 2, right:
//! ...}` numeric add at int-arg position. Both arms close gaps the
//! pre-Phase-6 driver flagged as Unimplemented.
//!
//! Compact source: `crates/runtime-ir/tests/fixtures/synthetic_max_sizeof.compact`.

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::signatures::SigningKey;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrExecutable, NoWitnesses};

fn ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/synthetic_max_sizeof.mpir");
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
async fn ir_executable_synthetic_max_sizeof_provable_circuits() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(NoWitnesses))
        .expect("synthetic_max_sizeof IR loads");
    let ids = exec.provable_circuit_ids();
    let names: Vec<&str> = ids
        .iter()
        .map(moonproof_runtime::CircuitId::as_str)
        .collect();
    assert_eq!(names, vec!["peek"]);
}

/// Drive `peek()` through the IR. The List's `head` op walks a
/// `concat n=(2 + max-sizeof(Uint<64>))` op to materialize the
/// Some/None Maybe wrapper around the head value. Asserts the call
/// runs end-to-end (i.e. the driver's max-sizeof + add arms decoded
/// correctly) and the public transcript is non-empty.
#[tokio::test]
async fn ir_executable_synthetic_max_sizeof_peek_runs_list_head() {
    let exec = IrExecutable::from_path(ir_path(), Arc::new(NoWitnesses))
        .expect("synthetic_max_sizeof IR loads");
    let ctor_ctx = ConstructorContext {
        initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
        coin_public_key: dummy_coin_public_key(),
        signing_key: dummy_signing_key(),
        time: None,
    };
    let init = exec
        .initialize(ctor_ctx, moonproof_runtime_ir::RuntimeValue::Null)
        .await
        .expect("synthetic_max_sizeof initialize succeeds");

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = exec
        .execute_circuit("peek", call_ctx, moonproof_runtime_ir::RuntimeValue::Null)
        .await
        .expect("peek executes without Unimplemented (max-sizeof + add arms in scope)");

    // The constructor pre-populated the queue with two entries
    // (pushFront 1 then pushFront 2), so head() returns Some(2).
    assert!(
        !result.public_transcript.is_empty(),
        "List.head emits a public transcript covering the concat-with-max-sizeof recipe"
    );
    // The decoded Maybe<Uint<64>> result should be Some(2) — the
    // most-recent pushFront. The IR decodes Maybe<T> as a
    // Struct{is_some: Boolean, value: T}.
    let obj = result
        .result
        .as_object()
        .expect("Maybe<Uint<64>> decodes as a JSON object");
    let is_some = obj
        .get("is_some")
        .and_then(moonproof_runtime_ir::RuntimeValue::as_bool)
        .expect("Maybe.is_some is a Boolean");
    assert!(is_some, "queue had two entries; head should be Some(...)");
    let value = obj
        .get("value")
        .and_then(moonproof_runtime_ir::RuntimeValue::as_u64)
        .expect("Maybe.value is decodable as u64");
    assert_eq!(value, 2, "head() returns the most-recent pushFront (=2)");
}
