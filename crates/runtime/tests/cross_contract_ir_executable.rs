//! Call trees through the IR executor: the `adder_caller` fixture calls
//! the `adder` fixture's `add` circuit, once, twice, and through another
//! caller.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::{CoinPublicKey, VerifierKey};
use moonproof_runtime::{
    CallTreeOutcome, CallTreeResult, CalleeContract, CompactZswapLocalState, CrossContractSession,
    IrExecutable, NoWitnesses,
};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

fn fixture(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

fn verifier_keys(name: &str) -> HashMap<String, VerifierKey> {
    std::fs::read_dir(fixture(name).join("keys"))
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            let circuit = path
                .file_name()?
                .to_str()?
                .strip_suffix(".verifier")?
                .to_owned();
            Some((circuit, VerifierKey::new(std::fs::read(&path).unwrap())))
        })
        .collect()
}

fn executable(name: &str) -> IrExecutable<NoWitnesses> {
    IrExecutable::from_path(fixture(name).join("runtime-ir.cbor"), Arc::new(NoWitnesses))
        .unwrap()
        .with_verifier_keys(verifier_keys(name))
}

fn address(byte: u8) -> ContractAddress {
    ContractAddress(HashOutput([byte; 32]))
}

fn address_value(address: ContractAddress) -> Value {
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("bytes".to_owned(), Value::Bytes(address.0 .0.to_vec()));
    Value::Object(obj)
}

fn field(n: u64) -> Value {
    Value::Int(i128::from(n))
}

/// A field value as the executor hands it back: a small literal stays an
/// integer, a computed one is its 32 little-endian bytes.
fn as_u64(v: &Value) -> u64 {
    match v {
        Value::Int(n) => u64::try_from(*n).unwrap(),
        Value::Bytes(le) => {
            assert!(le[8..].iter().all(|b| *b == 0), "{v} exceeds u64");
            u64::from_le_bytes(le[..8].try_into().unwrap())
        }
        other => panic!("not a field value: {other}"),
    }
}

async fn deploy(name: &str, args: Value) -> ContractState<InMemoryDB> {
    executable(name)
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
                coin_public_key: CoinPublicKey([0; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                    .unwrap(),
                    time: None,
            },
            args,
        )
        .await
        .unwrap()
        .initial_contract_state
}

fn context(address: ContractAddress, state: ContractState<InMemoryDB>) -> CircuitCallContext {
    CircuitCallContext {
        contract_address: address,
        contract_state: state,
        private_state: Value::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: CoinPublicKey([0; 32]),
        tblock: Timestamp::from_secs(0),
    }
}

fn callee(name: &str, state: ContractState<InMemoryDB>) -> CalleeContract {
    CalleeContract {
        ir: Arc::new(executable(name).ir().clone()),
        state,
        verifier_keys: verifier_keys(name),
    }
}

/// Runs the tree to completion, binding each callee the run asks for
/// from `deployed`, and returns the result with the addresses asked for
/// in order.
async fn run_tree(
    root: &IrExecutable<NoWitnesses>,
    circuit: &str,
    ctx: &CircuitCallContext,
    args: &Value,
    deployed: &HashMap<ContractAddress, (&str, ContractState<InMemoryDB>)>,
) -> (CallTreeResult, Vec<ContractAddress>) {
    let mut session = CrossContractSession::new();
    let mut rng = StdRng::seed_from_u64(7);
    let mut asked = Vec::new();
    loop {
        match root
            .execute_call_tree(&mut rng, circuit, ctx.clone(), args.clone(), &mut session)
            .await
            .unwrap()
        {
            CallTreeOutcome::Executed(result) => return (*result, asked),
            CallTreeOutcome::CalleeRequired(address) => {
                assert!(!asked.contains(&address), "{address:?} asked for twice");
                asked.push(address);
                let (name, state) = deployed.get(&address).expect("callee is deployed");
                session.bind_callee(address, callee(name, state.clone()));
            }
        }
    }
}

/// Cross-contract calls are a ledger 9 feature, and the fixtures' keys
/// are ZKIR v3 keys that only ledger 9 reads.
fn ledger_9() -> bool {
    moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9
}

const ADDER: u8 = 0xad;
const CALLER: u8 = 0xca;
const RELAY: u8 = 0x2e;

async fn deployments() -> HashMap<ContractAddress, (&'static str, ContractState<InMemoryDB>)> {
    let mut deployed = HashMap::new();
    deployed.insert(
        address(ADDER),
        ("adder", deploy("adder", Value::Null).await),
    );
    deployed.insert(
        address(CALLER),
        (
            "adder_caller",
            deploy("adder_caller", address_value(address(ADDER))).await,
        ),
    );
    deployed.insert(
        address(RELAY),
        (
            "adder_caller",
            deploy("adder_caller", address_value(address(ADDER))).await,
        ),
    );
    deployed
}

fn total_of(state: &ContractState<InMemoryDB>) -> Value {
    let cell = moonproof_runtime::ledger::field_at(state, 0).unwrap();
    let atoms = moonproof_runtime::ledger::cell_atoms(&cell).unwrap();
    moonproof_runtime::walker::walk_cell(&moonproof_runtime_ir::ir::TypeDescriptor::Field, &atoms)
        .unwrap()
}

#[tokio::test]
async fn a_call_runs_the_callee_and_records_both_sides() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let root = executable("adder_caller");
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let (result, asked) = run_tree(&root, "add", &ctx, &field(5), &deployed).await;

    assert_eq!(asked, vec![address(ADDER)]);
    assert_eq!(as_u64(&result.root.result), 5);
    assert_eq!(result.callees.len(), 1);
    let call = &result.callees[0];
    assert_eq!(call.contract_address, address(ADDER));
    assert_eq!(call.caller, address(CALLER));
    assert_eq!(call.circuit_id, "add");
    assert_eq!(
        call.input,
        AlignedValue::from(moonproof_ledger::transient_crypto::curve::Fr::from(5u64))
    );
    assert_eq!(call.output, call.input);
    assert_eq!(as_u64(&total_of(&call.next_contract_state)), 5);

    // The caller takes the callee's result, then the randomness binding
    // the call, as its private inputs.
    assert_eq!(
        result.root.private_transcript_outputs,
        vec![
            call.output.clone(),
            AlignedValue::from(call.communication_commitment_rand)
        ]
    );
}

#[tokio::test]
async fn a_second_call_to_the_same_callee_sees_the_first() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let root = executable("adder_caller");
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let (result, asked) = run_tree(&root, "addTwice", &ctx, &field(3), &deployed).await;

    assert_eq!(asked, vec![address(ADDER)]);
    assert_eq!(as_u64(&result.root.result), 6);
    let [first, second] = result.callees.as_slice() else {
        panic!("two calls, got {}", result.callees.len());
    };
    assert_eq!(as_u64(&total_of(&first.initial_contract_state)), 0);
    assert_eq!(as_u64(&total_of(&first.next_contract_state)), 3);
    assert_eq!(as_u64(&total_of(&second.initial_contract_state)), 3);
    assert_eq!(as_u64(&total_of(&second.next_contract_state)), 6);
    assert_ne!(
        first.communication_commitment_rand,
        second.communication_commitment_rand
    );
    assert_eq!(result.root.private_transcript_outputs.len(), 4);
}

#[tokio::test]
async fn a_nested_call_lists_the_innermost_callee_first() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let root = executable("adder_caller");
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let args = Value::Array(vec![address_value(address(RELAY)), field(4)]);
    let (result, asked) = run_tree(&root, "addVia", &ctx, &args, &deployed).await;

    assert_eq!(asked, vec![address(RELAY), address(ADDER)]);
    assert_eq!(as_u64(&result.root.result), 4);
    let [inner, relay] = result.callees.as_slice() else {
        panic!("two calls, got {}", result.callees.len());
    };
    assert_eq!(inner.contract_address, address(ADDER));
    assert_eq!(inner.caller, address(RELAY));
    assert_eq!(relay.contract_address, address(RELAY));
    assert_eq!(relay.caller, address(CALLER));
    assert_eq!(
        relay.private_transcript_outputs,
        vec![
            inner.output.clone(),
            AlignedValue::from(inner.communication_commitment_rand)
        ]
    );
}

#[tokio::test]
async fn a_circuit_run_on_its_own_refuses_to_call_out() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let err = executable("adder_caller")
        .execute_circuit("add", ctx, field(1))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("execute_call_tree"), "{err}");
}

#[tokio::test]
async fn re_entry_is_refused() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let mut session = CrossContractSession::new();
    let args = Value::Array(vec![address_value(address(CALLER)), field(1)]);
    let err = executable("adder_caller")
        .execute_call_tree(
            &mut StdRng::seed_from_u64(1),
            "addVia",
            ctx,
            args,
            &mut session,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("re-entrant"), "{err}");
}

#[tokio::test]
async fn code_whose_keys_differ_from_the_deployed_ones_is_refused() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let mut session = CrossContractSession::new();
    let mut drifted = callee("adder", deployed[&address(ADDER)].1.clone());
    drifted.verifier_keys.insert(
        "add".to_owned(),
        verifier_keys("adder_caller")["add"].clone(),
    );
    session.bind_callee(address(ADDER), drifted);
    let err = executable("adder_caller")
        .execute_call_tree(
            &mut StdRng::seed_from_u64(1),
            "add",
            ctx,
            field(1),
            &mut session,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("verifier key for circuit 'add'"), "{err}");
}

#[tokio::test]
async fn code_that_does_not_implement_the_contract_type_is_refused() {
    if !ledger_9() {
        return;
    }
    let deployed = deployments().await;
    let ctx = context(address(CALLER), deployed[&address(CALLER)].1.clone());
    let mut session = CrossContractSession::new();
    let counter = IrExecutable::from_path(
        fixture("counter").join("runtime-ir.cbor"),
        Arc::new(NoWitnesses),
    )
    .unwrap();
    session.bind_callee(
        address(ADDER),
        CalleeContract {
            ir: Arc::new(counter.ir().clone()),
            state: deployed[&address(ADDER)].1.clone(),
            verifier_keys: verifier_keys("adder"),
        },
    );
    let err = executable("adder_caller")
        .execute_call_tree(
            &mut StdRng::seed_from_u64(1),
            "add",
            ctx,
            field(1),
            &mut session,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("does not implement circuit 'add'"), "{err}");
}

#[tokio::test]
async fn a_call_to_the_default_address_is_refused() {
    if !ledger_9() {
        return;
    }
    let state = deploy("adder_caller", address_value(ContractAddress::default())).await;
    let ctx = context(address(CALLER), state);
    let mut session = CrossContractSession::new();
    let err = executable("adder_caller")
        .execute_call_tree(
            &mut StdRng::seed_from_u64(1),
            "add",
            ctx,
            field(1),
            &mut session,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("default contract address"), "{err}");
}

#[tokio::test]
async fn ledger_8_refuses_a_cross_contract_call() {
    if ledger_9() {
        return;
    }
    let state = IrExecutable::from_path(
        fixture("adder_caller").join("runtime-ir.cbor"),
        Arc::new(NoWitnesses),
    )
    .unwrap()
    .initialize(
        ConstructorContext {
            initial_private_state: Value::Null,
            initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
            coin_public_key: CoinPublicKey([0; 32]),
            signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32]).unwrap(),
            time: None,
        },
        address_value(address(ADDER)),
    )
    .await
    .unwrap()
    .initial_contract_state;
    let err = IrExecutable::from_path(
        fixture("adder_caller").join("runtime-ir.cbor"),
        Arc::new(NoWitnesses),
    )
    .unwrap()
    .execute_call_tree(
        &mut StdRng::seed_from_u64(1),
        "add",
        context(address(CALLER), state),
        field(1),
        &mut CrossContractSession::new(),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("need ledger 9"), "{err}");
}
