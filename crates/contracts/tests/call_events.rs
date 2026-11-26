//! A call's emitted events come back on its result, in emission order
//! and tagged with the emitting contract (midnight-js 5's
//! `CallResultPublic.events`).

use std::sync::Arc;

use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

fn events_ir() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir/tests/fixtures/extracted_events.cbor");
    p
}

fn initial_ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(
        &moonproof_ledger::ledger::structure::INITIAL_PARAMETERS,
        &mut bytes,
    )
    .expect("initial ledger parameters serialize");
    bytes
}

/// A call names its keys by the deployed verifier key, so the state
/// must carry one, as any deployed contract's does. The events fixture
/// has no keys of its own (its circuits are pure); the counter's stands
/// in, since nothing here proves.
fn with_a_deployed_verifier_key(
    mut state: moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::Db>,
    circuit: &str,
) -> moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::Db> {
    let keys = if moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9 {
        "keys"
    } else {
        "keys-v2"
    };
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push(format!(
        "test-fixtures/contracts/counter/{keys}/increment.verifier"
    ));
    let vk = std::fs::read(p).unwrap();
    let op = moonproof_ledger::contract_operation(Some(
        moonproof_ledger::serialize::tagged_deserialize(&mut vk.as_slice()).unwrap(),
    ));
    let key: moonproof_ledger::onchain_runtime::state::EntryPointBuf = circuit.as_bytes().into();
    state.operations = state.operations.insert(key, op);
    state
}

#[tokio::test]
async fn an_emitted_event_is_on_the_call_result() {
    let mut rng = StdRng::seed_from_u64(0x45_56);
    let executable = IrExecutable::from_path(events_ir(), Arc::new(NoWitnesses)).unwrap();
    let init = executable
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
                coin_public_key: CoinPublicKey([0u8; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
                    .unwrap(),
                time: None,
            },
            Value::Null,
        )
        .await
        .unwrap();
    let (_deploy, contract_address, state) =
        build_contract_deploy(&mut rng, init.initial_contract_state).unwrap();
    let state = with_a_deployed_verifier_key(state, "spend");

    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        InitialStates {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: initial_ledger_parameters_bytes(),
        },
        BuildCallOptions {
            contract_address,
            circuit_id: CircuitId::new("spend"),
            args: Value::Bytes(vec![0x5a; 32]),
            initial_private_state: Some(Value::Null),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        },
        CoinPublicKey([0xAA; 32]),
        EncPublicKey([0xBB; 32]),
        None,
    )
    .await
    .unwrap();

    let events = &data.result.public.events;
    assert_eq!(events.len(), 1, "one emit, one event");
    assert_eq!(events[0].contract_address, contract_address);
}
