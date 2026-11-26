//! Building a transaction for a circuit that calls another contract:
//! one `ContractCall` per call in the tree, each callee claimed by its
//! caller, keys named per contract.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_contracts::cross_contract::{CalleeResolver, ResolvedCallee};
use moonproof_contracts::key_location::{hash_verifier_key, ContractKeyLocation};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_contracts::{ContractRuntimeError, UnsubmittedCallTxData};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{
    ContractAction, ContractCall, LedgerState, ProofPreimageMarker, ProofPreimageVersioned,
    StandardTransaction, Transaction,
};
use moonproof_ledger::ledger::verify::WellFormedStrictness;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_macros::async_trait;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey, VerifierKey};
use moonproof_runtime::{CalleeContract, IrExecutable, NoWitnesses};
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

fn address_value(address: ContractAddress) -> Value {
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("bytes".to_owned(), Value::Bytes(address.0 .0.to_vec()));
    Value::Object(obj)
}

fn ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(
        &moonproof_ledger::ledger::structure::INITIAL_PARAMETERS,
        &mut bytes,
    )
    .unwrap();
    bytes
}

type UnprovenTransaction = Transaction<
    moonproof_ledger::signatures::Signature,
    ProofPreimageMarker,
    PedersenRandomness,
    InMemoryDB,
>;

struct Deployed {
    address: ContractAddress,
    state: ContractState<InMemoryDB>,
    deploy_tx: UnprovenTransaction,
}

async fn deploy(rng: &mut StdRng, name: &str, args: Value) -> Deployed {
    let init = executable(name)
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
        .unwrap();
    let (deploy, address, state) = build_contract_deploy(rng, init.initial_contract_state).unwrap();
    let deploy_tx = Transaction::from_intents(
        "local-test",
        moonproof_contracts::one_intent_at_segment_one(
            rng,
            Vec::new(),
            Vec::new(),
            vec![deploy],
            moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
        ),
    );
    Deployed {
        address,
        state,
        deploy_tx,
    }
}

/// Serves callees from deployments known up front, counting how often
/// each is asked for.
#[derive(Default)]
struct KnownCallees {
    deployed: HashMap<ContractAddress, (&'static str, ContractState<InMemoryDB>)>,
    asked: std::sync::Mutex<Vec<ContractAddress>>,
}

#[async_trait]
impl CalleeResolver for KnownCallees {
    async fn resolve_callee(
        &self,
        address: &ContractAddress,
    ) -> moonproof_contracts::Result<ResolvedCallee> {
        self.asked.lock().unwrap().push(*address);
        let (name, state) = self
            .deployed
            .get(address)
            .ok_or_else(|| ContractRuntimeError::NotFound("no such callee".to_owned()))?;
        Ok(ResolvedCallee {
            contract: CalleeContract {
                ir: Arc::new(executable(name).ir().clone()),
                state: state.clone(),
                verifier_keys: verifier_keys(name),
            },
            zswap_chain_state_bytes: Vec::new(),
        })
    }
}

async fn build(
    rng: &mut StdRng,
    root: &Deployed,
    circuit: &str,
    args: Value,
    callees: Option<&dyn CalleeResolver>,
) -> moonproof_contracts::Result<UnsubmittedCallTxData> {
    create_unproven_call_tx_from_initial_states(
        rng,
        &executable("adder_caller"),
        InitialStates {
            contract_state: root.state.clone(),
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: ledger_parameters_bytes(),
        },
        BuildCallOptions {
            contract_address: root.address,
            circuit_id: CircuitId::new(circuit),
            args,
            initial_private_state: Some(Value::Null),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        },
        CoinPublicKey([0; 32]),
        EncPublicKey([0; 32]),
        callees,
    )
    .await
}

fn calls(tx: &UnprovenTransaction) -> Vec<ContractCall<ProofPreimageMarker, InMemoryDB>> {
    let Transaction::Standard(StandardTransaction { intents, .. }) = tx else {
        panic!("a call transaction is standard");
    };
    let mut out = Vec::new();
    for pair in intents.iter() {
        let (_, intent) = &*pair;
        for action in intent.actions.iter_deref() {
            if let ContractAction::Call(call) = action {
                out.push((**call).clone());
            }
        }
    }
    out
}

fn key_location(call: &ContractCall<ProofPreimageMarker, InMemoryDB>) -> String {
    let ProofPreimageVersioned::V2(preimage) = &call.proof else {
        panic!("a ledger 9 preimage");
    };
    preimage.key_location.0.to_string()
}

/// The claims a call's transcripts make, as `(address, ep_hash, comm)`.
fn claims(
    call: &ContractCall<ProofPreimageMarker, InMemoryDB>,
) -> Vec<(
    ContractAddress,
    moonproof_ledger::base_crypto::hash::HashOutput,
    moonproof_ledger::transient_crypto::curve::Fr,
)> {
    call.guaranteed_transcript
        .iter()
        .chain(call.fallible_transcript.iter())
        .flat_map(|t| {
            t.effects
                .claimed_contract_calls
                .iter()
                .map(|c| {
                    let (_, addr, ep, cc) = (*c).clone().into_inner();
                    (addr, ep, cc)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn claim_of(
    callee: &ContractCall<ProofPreimageMarker, InMemoryDB>,
) -> (
    ContractAddress,
    moonproof_ledger::base_crypto::hash::HashOutput,
    moonproof_ledger::transient_crypto::curve::Fr,
) {
    (
        callee.address,
        callee.entry_point.ep_hash(),
        callee.communication_commitment,
    )
}

fn expected_location(address: ContractAddress, contract: &str, circuit: &str) -> String {
    ContractKeyLocation {
        contract_address: address,
        circuit_id: CircuitId::new(circuit),
        verifier_key_hash: hash_verifier_key(verifier_keys(contract)[circuit].as_bytes()),
    }
    .encode()
}

/// A ledger state holding the deployments, built by applying their
/// deploy transactions.
fn ledger_with(deployments: &[&Deployed]) -> LedgerState<InMemoryDB> {
    let mut state = LedgerState::<InMemoryDB>::new("local-test");
    for d in deployments {
        let verified = d
            .deploy_tx
            .well_formed(
                &state,
                unchecked(),
                moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
            )
            .expect("deploy is well formed");
        let (next, result) = state.apply(
            &verified,
            &moonproof_ledger::ledger::semantics::TransactionContext {
                ref_state: state.clone(),
                block_context: moonproof_ledger::onchain_runtime::context::BlockContext::default(),
                whitelist: None,
            },
        );
        assert!(
            matches!(
                result,
                moonproof_ledger::ledger::semantics::TransactionResult::Success(_)
            ),
            "{result:?}"
        );
        state = next;
    }
    state
}

/// Cross-contract calls are a ledger 9 feature, and the fixtures' keys
/// are ZKIR v3 keys that only ledger 9 reads.
fn ledger_9() -> bool {
    moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9
}

/// Every structural check the ledger makes of a transaction, without
/// the proofs and fees an unproven, unbalanced transaction lacks.
fn unchecked() -> WellFormedStrictness {
    let mut strictness = WellFormedStrictness::default();
    strictness.enforce_balancing = false;
    strictness.verify_contract_proofs = false;
    strictness.verify_native_proofs = false;
    strictness.verify_signatures = false;
    strictness
}

#[tokio::test]
async fn a_call_tree_becomes_one_call_per_call_with_the_callee_claimed() {
    if !ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x0c_a1_1e);
    let adder = deploy(&mut rng, "adder", Value::Null).await;
    let caller = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let callees = KnownCallees {
        deployed: [(adder.address, ("adder", adder.state.clone()))].into(),
        ..KnownCallees::default()
    };

    let data = Box::pin(build(
        &mut rng,
        &caller,
        "add",
        Value::Int(7),
        Some(&callees),
    ))
    .await
    .unwrap();
    assert_eq!(*callees.asked.lock().unwrap(), vec![adder.address]);
    assert_eq!(data.result.callees.len(), 1);

    let tx = data.tx.unproven_tx.into_inner();
    let [root, adder_call] = calls(&tx).try_into().expect("two calls");
    assert_eq!(root.address, caller.address);
    assert_eq!(adder_call.address, adder.address);
    assert_eq!(&*adder_call.entry_point, b"add");
    assert_eq!(claims(&root), vec![claim_of(&adder_call)]);
    assert_eq!(claims(&adder_call), Vec::new());
    assert_eq!(
        key_location(&root),
        expected_location(caller.address, "adder_caller", "add")
    );
    assert_eq!(
        key_location(&adder_call),
        expected_location(adder.address, "adder", "add")
    );

    let ledger = ledger_with(&[&adder, &caller]);
    tx.well_formed(
        &ledger,
        unchecked(),
        moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    )
    .expect("the call tree is well formed");
}

#[tokio::test]
async fn two_calls_to_one_callee_are_sequenced_in_call_order() {
    if !ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x2c);
    let adder = deploy(&mut rng, "adder", Value::Null).await;
    let caller = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let callees = KnownCallees {
        deployed: [(adder.address, ("adder", adder.state.clone()))].into(),
        ..KnownCallees::default()
    };

    let data = Box::pin(build(
        &mut rng,
        &caller,
        "addTwice",
        Value::Int(2),
        Some(&callees),
    ))
    .await
    .unwrap();
    let tx = data.tx.unproven_tx.into_inner();
    let [root, first, second] = calls(&tx).try_into().expect("three calls");
    assert_eq!(root.address, caller.address);
    assert_eq!(claims(&root), vec![claim_of(&first), claim_of(&second)]);

    let ledger = ledger_with(&[&adder, &caller]);
    tx.well_formed(
        &ledger,
        unchecked(),
        moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    )
    .expect("both calls are sequenced after their caller");
}

#[tokio::test]
async fn a_nested_tree_orders_every_caller_before_its_callee() {
    if !ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x3d);
    let adder = deploy(&mut rng, "adder", Value::Null).await;
    let relay = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let caller = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let callees = KnownCallees {
        deployed: [
            (adder.address, ("adder", adder.state.clone())),
            (relay.address, ("adder_caller", relay.state.clone())),
        ]
        .into(),
        ..KnownCallees::default()
    };

    let args = Value::Array(vec![address_value(relay.address), Value::Int(9)]);
    let data = Box::pin(build(&mut rng, &caller, "addVia", args, Some(&callees)))
        .await
        .unwrap();
    assert_eq!(
        *callees.asked.lock().unwrap(),
        vec![relay.address, adder.address]
    );
    let tx = data.tx.unproven_tx.into_inner();
    let [root, middle, leaf] = calls(&tx).try_into().expect("three calls");
    assert_eq!(
        [root.address, middle.address, leaf.address],
        [caller.address, relay.address, adder.address]
    );
    assert_eq!(claims(&root), vec![claim_of(&middle)]);
    assert_eq!(claims(&middle), vec![claim_of(&leaf)]);
    assert_eq!(
        key_location(&middle),
        expected_location(relay.address, "adder_caller", "add")
    );

    let ledger = ledger_with(&[&adder, &relay, &caller]);
    tx.well_formed(
        &ledger,
        unchecked(),
        moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    )
    .expect("the three-deep tree is well formed");
}

#[tokio::test]
async fn without_a_resolver_a_cross_contract_circuit_is_refused() {
    if !ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x4e);
    let adder = deploy(&mut rng, "adder", Value::Null).await;
    let caller = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let err = Box::pin(build(&mut rng, &caller, "add", Value::Int(1), None))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("execute_call_tree"), "{err}");
}

#[tokio::test]
async fn an_unresolvable_callee_fails_the_build() {
    if !ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x5f);
    let adder = deploy(&mut rng, "adder", Value::Null).await;
    let caller = deploy(&mut rng, "adder_caller", address_value(adder.address)).await;
    let err = Box::pin(build(
        &mut rng,
        &caller,
        "add",
        Value::Int(1),
        Some(&KnownCallees::default()),
    ))
    .await
    .unwrap_err();
    assert!(matches!(err, ContractRuntimeError::NotFound(_)), "{err}");
}

#[tokio::test]
async fn ledger_8_refuses_a_cross_contract_call() {
    if ledger_9() {
        return;
    }
    let mut rng = StdRng::seed_from_u64(0x60);
    let keyless = |name: &str| {
        IrExecutable::from_path(fixture(name).join("runtime-ir.cbor"), Arc::new(NoWitnesses))
            .unwrap()
    };
    let init = keyless("adder_caller")
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
                coin_public_key: CoinPublicKey([0; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                    .unwrap(),
                time: None,
            },
            address_value(ContractAddress(
                moonproof_ledger::base_crypto::hash::HashOutput([0xad; 32]),
            )),
        )
        .await
        .unwrap();
    let (_, address, state) = build_contract_deploy(&mut rng, init.initial_contract_state).unwrap();
    let err = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &keyless("adder_caller"),
        InitialStates {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: ledger_parameters_bytes(),
        },
        BuildCallOptions {
            contract_address: address,
            circuit_id: CircuitId::new("add"),
            args: Value::Int(1),
            initial_private_state: Some(Value::Null),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        },
        CoinPublicKey([0; 32]),
        EncPublicKey([0; 32]),
        Some(&KnownCallees::default()),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("need ledger 9"), "{err}");
}
