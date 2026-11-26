//! The foreign-curve natives, executed through the IR and built into a
//! contract call the way `create_unproven_call_tx` builds one, held to
//! the circuits compactc compiled for them: every call's proof preimage
//! satisfies its ZKIR, and for each curve a point-arithmetic circuit
//! and a signature check prove, seal, and verify against the verifier
//! key the contract deploys with.
//!
//! The fixture, the vectors and the script producing them sit in
//! `crates/runtime-ir/tests/fixtures`; the signatures are real ones
//! noble-curves made.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_contracts::{tx_model::UnsubmittedCallTxData, Result as ContractsResult};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{
    ContractAction, ProofPreimageVersioned, Transaction, INITIAL_PARAMETERS,
};
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::proofs::ProofPreimage;
use moonproof_prover::ProverEngine;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, VerifierKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

const FIXTURE: &str = "extracted_foreign_curves_provable";
const CALLER_KEY: [u8; 32] = [7; 32];
const NETWORK_ID: &str = "local-test";

fn fixtures_dir() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir/tests/fixtures");
    p
}

fn zk_config() -> FileSystemZkConfigProvider {
    FileSystemZkConfigProvider::new(fixtures_dir().join(FIXTURE))
}

/// The vectors write every field element and byte string as hex; the
/// executor's canonical form for both is the bytes.
fn value_of(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::String(h) => Value::Bytes(hex::decode(h).expect("vector hex")),
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Array(items) => Value::Array(items.iter().map(value_of).collect()),
        serde_json::Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), value_of(v)))
                .collect(),
        ),
        other => panic!("unexpected vector value {other}"),
    }
}

fn vectors() -> Vec<serde_json::Value> {
    let path = fixtures_dir().join(format!("{FIXTURE}_vectors.json"));
    let all: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("vectors read"))
            .expect("vectors parse");
    all["circuits"].as_array().expect("circuit vectors").clone()
}

fn vector_for(circuit: &str) -> serde_json::Value {
    vectors()
        .into_iter()
        .find(|case| case["circuit"] == circuit)
        .unwrap_or_else(|| panic!("no vector for {circuit}"))
}

struct Deployed {
    executable: IrExecutable<NoWitnesses>,
    address: ContractAddress,
    state: ContractState<InMemoryDB>,
}

fn compiled_ir() -> IrExecutable<NoWitnesses> {
    IrExecutable::from_path(
        fixtures_dir().join(format!("{FIXTURE}.cbor")),
        Arc::new(NoWitnesses),
    )
    .expect("foreign_curves_provable IR loads")
}

async fn with_compiled_verifier_keys(
    executable: IrExecutable<NoWitnesses>,
) -> IrExecutable<NoWitnesses> {
    let zk = zk_config();
    let mut keys: HashMap<String, VerifierKey> = HashMap::new();
    for id in executable.provable_circuit_ids() {
        let vk = zk
            .get_verifier_key(&id)
            .await
            .unwrap_or_else(|e| panic!("{} verifier key: {e}", id.as_str()));
        keys.insert(id.as_str().to_owned(), vk);
    }
    executable.with_verifier_keys(keys)
}

/// Ledger 8 reads only the `verifier-key[v6]` of ZKIR v2, which
/// compactc 0.36 no longer emits, so there the circuits run without
/// keys: the refusals asserted on ledger 8 are of the curves, not of
/// the keys.
async fn executable() -> IrExecutable<NoWitnesses> {
    if moonproof_ledger::HAS_ZKIR_V3 {
        with_compiled_verifier_keys(compiled_ir()).await
    } else {
        compiled_ir()
    }
}

fn constructor_context() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey(CALLER_KEY)),
        coin_public_key: CoinPublicKey(CALLER_KEY),
        signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
            .expect("32 bytes parse"),
        time: None,
    }
}

async fn deployed() -> Deployed {
    let executable = executable().await;
    let init = executable
        .initialize(constructor_context(), Value::Null)
        .await
        .expect("foreign_curves_provable initialize");
    let mut rng = StdRng::seed_from_u64(0xC0_7E_5E_ED);
    let (_deploy, address, state) = build_contract_deploy(&mut rng, init.initial_contract_state)
        .expect("foreign_curves_provable deploy builds");
    Deployed {
        executable,
        address,
        state,
    }
}

fn ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&INITIAL_PARAMETERS, &mut bytes)
        .expect("initial ledger parameters serialize");
    bytes
}

async fn call(
    deployed: &Deployed,
    circuit: &str,
    args: &serde_json::Value,
) -> ContractsResult<UnsubmittedCallTxData> {
    let mut rng = StdRng::seed_from_u64(0xCA11);
    let args = match value_of(args) {
        Value::Array(mut items) if items.len() == 1 => items.remove(0),
        other => other,
    };
    create_unproven_call_tx_from_initial_states(
        &mut rng,
        &deployed.executable,
        InitialStates {
            contract_state: deployed.state.clone(),
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: ledger_parameters_bytes(),
        },
        BuildCallOptions {
            contract_address: deployed.address,
            circuit_id: CircuitId::new(circuit),
            args,
            initial_private_state: Some(Value::Null),
            network_id: NETWORK_ID.to_owned(),
            ..BuildCallOptions::default()
        },
        CoinPublicKey(CALLER_KEY),
        moonproof_contracts::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY,
        None,
    )
    .await
}

fn call_preimage(data: &UnsubmittedCallTxData) -> ProofPreimage {
    let Transaction::Standard(stx) = data.tx.unproven_tx.as_inner() else {
        panic!("a contract call is a standard transaction");
    };
    let mut preimages = Vec::new();
    for pair in stx.intents.iter() {
        let (_segment, intent) = &*pair;
        for action in intent.actions.iter_deref() {
            if let ContractAction::Call(call) = action {
                let ProofPreimageVersioned::V2(preimage) = &call.proof else {
                    panic!("the call's preimage is not the version this build proves");
                };
                preimages.push((**preimage).clone());
            }
        }
    }
    assert_eq!(preimages.len(), 1, "one call, one preimage");
    preimages.remove(0)
}

/// The circuits that add or multiply foreign points, which ledger 8,
/// having no ZKIR v3 to do it with, refuses to run.
const POINT_CIRCUITS: [&str; 6] = [
    "k1Points",
    "r1Points",
    "c25519Points",
    "verifyK1",
    "verifyR1",
    "verifyEd",
];

#[tokio::test]
async fn the_compiled_verifier_keys_deploy_on_ledger_9_only() {
    let init = with_compiled_verifier_keys(compiled_ir())
        .await
        .initialize(constructor_context(), Value::Null)
        .await;
    match (moonproof_ledger::HAS_ZKIR_V3, init) {
        (true, Ok(_)) => {}
        (true, Err(e)) => panic!("ledger 9 reads compactc's verifier keys: {e}"),
        (false, Ok(_)) => panic!("ledger 8 read a verifier-key[v7]"),
        (false, Err(refusal)) => {
            assert!(
                refusal.to_string().contains("verifier-key[v6]"),
                "{refusal}"
            );
        }
    }
}

#[tokio::test]
async fn the_vectors_cover_every_circuit() {
    let deployed = deployed().await;
    let declared: BTreeSet<String> = deployed
        .executable
        .provable_circuit_ids()
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    let covered: BTreeSet<String> = vectors()
        .iter()
        .map(|case| case["circuit"].as_str().expect("circuit name").to_owned())
        .collect();
    assert_eq!(declared, covered);
}

#[tokio::test]
async fn every_call_preimage_satisfies_its_circuit() {
    let deployed = deployed().await;
    let zk = zk_config();
    let mut failures = Vec::new();
    for case in vectors() {
        let circuit = case["circuit"].as_str().expect("circuit name");
        let zkir = zk
            .get_zkir(&CircuitId::new(circuit))
            .await
            .unwrap_or_else(|e| panic!("{circuit} ZKIR: {e}"));
        let ir = moonproof_prover::parse_zkir_tagged(&zkir.0);
        let data = Box::pin(call(&deployed, circuit, &case["args"])).await;

        if !moonproof_ledger::HAS_ZKIR_V3 {
            let refusal = ir.expect_err("ledger 8 has no ZKIR v3 to read the circuit with");
            assert!(
                refusal
                    .to_string()
                    .contains("ZKIR v3 needs the ledger-9 proof stack"),
                "{circuit}: {refusal}"
            );
            if POINT_CIRCUITS.contains(&circuit) {
                let refusal = data
                    .err()
                    .unwrap_or_else(|| panic!("{circuit} ran point arithmetic on ledger 8"));
                assert!(
                    refusal.to_string().contains("needs ZKIR v3"),
                    "{circuit}: {refusal}"
                );
            }
            continue;
        }

        let ir = ir.unwrap_or_else(|e| panic!("{circuit} ZKIR parses: {e}"));
        let data = match data {
            Ok(data) => data,
            Err(e) => {
                failures.push(format!("{circuit}({}): call: {e}", case["args"]));
                continue;
            }
        };
        if let Some(expected) = case.get("result") {
            if value_of(expected) != data.result.private.result {
                failures.push(format!(
                    "{circuit}({}): expected {expected}, got {:?}",
                    case["args"], data.result.private.result
                ));
            }
        }
        if let Err(e) = ProverEngine::check_preimage(&ir, &call_preimage(&data)) {
            failures.push(format!("{circuit}({}): check: {e}", case["args"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The check above cannot pass vacuously: a scalar the circuit did not
/// multiply by no longer yields the point the call wrote.
#[tokio::test]
async fn a_preimage_with_a_changed_input_fails_its_circuit() {
    let deployed = deployed().await;
    let zk = zk_config();
    for circuit in PROVEN {
        let zkir = zk
            .get_zkir(&CircuitId::new(circuit))
            .await
            .unwrap_or_else(|e| panic!("{circuit} ZKIR: {e}"));
        let ir = moonproof_prover::parse_zkir_tagged(&zkir.0);
        if !moonproof_ledger::HAS_ZKIR_V3 {
            assert!(ir.is_err(), "{circuit}: ledger 8 read ZKIR v3");
            continue;
        }
        let ir = ir.unwrap_or_else(|e| panic!("{circuit} ZKIR parses: {e}"));
        let data = Box::pin(call(&deployed, circuit, &vector_for(circuit)["args"]))
            .await
            .unwrap_or_else(|e| panic!("{circuit} call: {e}"));
        let mut preimage = call_preimage(&data);
        let changed = moonproof_ledger::transient_crypto::curve::Fr::from(1u64);
        assert!(
            preimage.inputs[0] != changed,
            "{circuit}: pick another input"
        );
        preimage.inputs[0] = changed;
        assert!(
            ProverEngine::check_preimage(&ir, &preimage).is_err(),
            "{circuit}: a changed scalar still satisfies the circuit"
        );
    }
}

/// Per curve, the point arithmetic on a point given as an input, and
/// the standard library's signature check over a real signature.
const PROVEN: [&str; 6] = [
    "k1Points",
    "r1Points",
    "c25519Points",
    "verifyK1",
    "verifyR1",
    "verifyEd",
];

#[tokio::test]
#[ignore = "downloads SRS files on first run, regenerates prover keys, and runs real ZK proving"]
async fn every_curve_proves_against_its_deployed_verifier_key() {
    let deployed = deployed().await;
    if !moonproof_ledger::HAS_ZKIR_V3 {
        for circuit in PROVEN {
            let refusal = Box::pin(call(&deployed, circuit, &vector_for(circuit)["args"]))
                .await
                .err()
                .unwrap_or_else(|| panic!("{circuit} ran point arithmetic on ledger 8"));
            assert!(
                refusal.to_string().contains("needs ZKIR v3"),
                "{circuit}: {refusal}"
            );
        }
        return;
    }
    #[cfg(not(feature = "ledger8"))]
    Box::pin(proving::prove_and_verify(&deployed)).await;
}

#[cfg(not(feature = "ledger8"))]
mod proving {
    use super::*;

    use moonproof_contracts::providers::InProcessProofProvider;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use moonproof_ledger::ledger::semantics::{TransactionContext, TransactionResult};
    use moonproof_ledger::ledger::structure::LedgerState;
    use moonproof_ledger::ledger::structure::ProofMarker;
    use moonproof_ledger::ledger::verify::WellFormedStrictness;
    use moonproof_ledger::onchain_runtime::context::BlockContext;
    use moonproof_ledger::signatures::Signature;
    use moonproof_ledger::transient_crypto::commitment::PureGeneratorPedersen;
    use moonproof_ledger::transient_crypto::proofs::Zkir as _;
    use moonproof_prover::{EngineProvingProvider, IrSourceV3};
    use moonproof_runtime::types::{ProverKey, Zkir};

    /// compactc's ZKIR and verifier keys for the fixture, with prover
    /// keys regenerated from that ZKIR: compactc's are hundreds of
    /// megabytes, too large to vendor.
    #[derive(Debug)]
    struct RegeneratedProverKeys {
        compiled: FileSystemZkConfigProvider,
        prover_keys: HashMap<String, Vec<u8>>,
    }

    #[moonproof_macros::async_trait]
    impl ZkConfigProvider for RegeneratedProverKeys {
        async fn get_zkir(&self, circuit_id: &CircuitId) -> ContractsResult<Zkir> {
            self.compiled.get_zkir(circuit_id).await
        }

        async fn get_prover_key(&self, circuit_id: &CircuitId) -> ContractsResult<ProverKey> {
            let key = self
                .prover_keys
                .get(circuit_id.as_str())
                .unwrap_or_else(|| panic!("no prover key regenerated for {}", circuit_id.as_str()));
            Ok(ProverKey::new(key.clone()))
        }

        async fn get_verifier_key(&self, circuit_id: &CircuitId) -> ContractsResult<VerifierKey> {
            self.compiled.get_verifier_key(circuit_id).await
        }
    }

    /// The tagged prover and verifier keys of the circuit `zkir`
    /// describes, generated over the SRS as compactc's zkir-v3 does.
    async fn keygen(engine: &ProverEngine, zkir: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let ir: IrSourceV3 =
            moonproof_ledger::serialize::tagged_deserialize(zkir).expect("ZKIR v3 parses");
        engine.fetch_srs(ir.k()).await.expect("SRS fetches");
        let (pk, vk) = ir.keygen(engine.params()).await.expect("keygen");
        let mut pk_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&pk, &mut pk_bytes).expect("pk serializes");
        let mut vk_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&vk, &mut vk_bytes).expect("vk serializes");
        (pk_bytes, vk_bytes)
    }

    /// The fixture's artifacts with prover keys for `circuits`, each
    /// checked to pair with the verifier key compactc emitted.
    async fn regenerated(engine: &ProverEngine, circuits: &[&str]) -> RegeneratedProverKeys {
        let compiled = zk_config();
        let mut prover_keys = HashMap::new();
        for circuit in circuits {
            let id = CircuitId::new(*circuit);
            let zkir = compiled.get_zkir(&id).await.expect("compiled ZKIR");
            let (pk, vk) = keygen(engine, &zkir.0).await;
            let compiled_vk = compiled.get_verifier_key(&id).await.expect("compiled VK");
            assert!(
                vk == compiled_vk.0,
                "{circuit}: the regenerated verifier key is not compactc's"
            );
            prover_keys.insert((*circuit).to_owned(), pk);
        }
        RegeneratedProverKeys {
            compiled,
            prover_keys,
        }
    }

    pub(super) async fn prove_and_verify(deployed: &Deployed) {
        let engine = Arc::new(ProverEngine::from_env().expect("prover engine"));
        let mut ledger = LedgerState::<InMemoryDB>::new(NETWORK_ID);
        ledger.contract = ledger
            .contract
            .insert(deployed.address, deployed.state.clone());
        let tblock = Timestamp::from_secs(0);
        let mut strictness = WellFormedStrictness::default();
        strictness.enforce_balancing = false;

        // One circuit's prover key at a time: together they run to
        // gigabytes.
        for circuit in PROVEN {
            let keys = regenerated(&engine, &[circuit]).await;
            let prover = InProcessProofProvider::new(EngineProvingProvider::new(engine.clone()))
                .with_zk_config(Arc::new(keys));
            let data = Box::pin(call(deployed, circuit, &vector_for(circuit)["args"]))
                .await
                .unwrap_or_else(|e| panic!("{circuit} call: {e}"));
            let unproven = data
                .tx
                .unproven_tx
                .to_tagged_bytes()
                .expect("unproven serializes");
            let sealed = prover
                .prove_and_seal_tx(unproven)
                .await
                .unwrap_or_else(|e| panic!("{circuit} proves: {e}"));
            let tx: Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB> =
                moonproof_ledger::serialize::tagged_deserialize(&mut sealed.as_slice())
                    .expect("sealed tx deserializes");

            let verified = tx
                .well_formed(&ledger, strictness, tblock)
                .unwrap_or_else(|e| panic!("{circuit}: the ledger rejects the proof: {e}"));
            let context = TransactionContext {
                ref_state: ledger.clone(),
                block_context: BlockContext {
                    tblock,
                    ..BlockContext::default()
                },
                whitelist: None,
            };
            let (after, result) = ledger.apply(&verified, &context);
            assert!(
                matches!(result, TransactionResult::Success(_)),
                "{circuit}: applying the proven call fails: {result:?}"
            );
            let on_chain = after
                .index(deployed.address)
                .unwrap_or_else(|| panic!("{circuit}: contract gone after the call"));
            assert_eq!(
                on_chain.data, data.result.public.next_contract_state.data,
                "{circuit}: the ledger's state after the call is not the executor's"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
    #[serial_test::serial(harness)]
    async fn a_secp256k1_signature_check_lands_in_a_block() {
        use moonproof_contracts::contract::{deploy_contract, DeployOptions};
        use moonproof_contracts::fee_balancing::FeeBalancingConfig;
        use moonproof_contracts::providers::{
            ErasedProviders, FacadeWalletProvider, InMemoryPrivateStateProvider,
            IndexerPublicDataProvider, NodeClientMidnightProvider, PublicDataProvider,
        };
        use moonproof_contracts::tx_interfaces::CallOptions;
        use moonproof_contracts::TxStatus;
        use moonproof_ledger::base_crypto::time::Duration;
        use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
        use moonproof_test_fixtures::require_local_dev;
        use moonproof_wallet::shielded::ShieldedState;
        use moonproof_wallet::{
            abstractions::NetworkId, fetch_chain_parameters, fold_dust_events,
            fold_unshielded_ticks, DustState, FacadeState, UnshieldedState, Wallet,
        };
        use rand::Rng;

        const CIRCUIT: &str = "verifyK1";

        let Some(endpoints) = require_local_dev().await else {
            return;
        };
        let sender = Wallet::genesis(NetworkId::Undeployed).expect("genesis wallet");
        let indexer_http = endpoints.indexer_graphql_url();
        let dust_sk = sender.dust_secret_key();
        let zswap_keys = sender.zswap_secret_keys();

        let synced_fees = || async {
            let params = fetch_chain_parameters(&indexer_http)
                .await
                .expect("chain parameters");
            let block_ts = Timestamp::from_secs(params.chain_time_secs);
            let facade = FacadeState::new(
                ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
                UnshieldedState::empty(),
                DustState::init_empty(
                    params.ledger_parameters.dust,
                    &dust_sk,
                    NetworkId::Undeployed,
                ),
                NetworkId::Undeployed,
            );
            let ticks = harness::drain_unshielded(&indexer_http, &sender.bech32_address).await;
            let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), ticks)
                .expect("fold unshielded ticks");
            let dust = harness::drain_dust(&indexer_http).await;
            let (facade, _) =
                fold_dust_events(facade, &dust_sk, &dust, block_ts).expect("fold dust events");
            let fees = FeeBalancingConfig::new(
                facade.dust,
                dust_sk.clone(),
                block_ts,
                block_ts + Duration::from_secs(3_600),
                params.ledger_parameters.clone(),
            );
            (block_ts, fees)
        };

        let engine = Arc::new(ProverEngine::from_env().expect("prover engine"));
        let zk_config = Arc::new(regenerated(&engine, &[CIRCUIT]).await);
        let public_data =
            Arc::new(IndexerPublicDataProvider::new(&indexer_http).expect("indexer provider"));
        let node_client = Arc::new(
            PolkadotNodeClient::connect(NodeClientConfig::new(
                url::Url::parse(&endpoints.node_ws_url()).expect("node url"),
            ))
            .await
            .expect("connect to the local node"),
        );
        let providers = Arc::new(
            ErasedProviders::builder()
                .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
                .public_data(public_data.clone())
                .zk_config(zk_config.clone())
                .proof(Arc::new(
                    InProcessProofProvider::new(EngineProvingProvider::new(engine))
                        .with_zk_config(zk_config),
                ))
                .wallet(Arc::new(FacadeWalletProvider::new(
                    CoinPublicKey([0u8; 32]),
                    moonproof_runtime::types::EncPublicKey([0u8; 32]),
                )))
                .midnight(Arc::new(NodeClientMidnightProvider::new(node_client)))
                .build(),
        );

        let seed: u64 = rand::thread_rng().r#gen();
        eprintln!("rng seed={seed:#x}");
        let mut rng = StdRng::seed_from_u64(seed);
        let (block_ts, fees) = synced_fees().await;
        let deployed = Box::pin(deploy_contract(
            &mut rng,
            Arc::new(executable().await),
            providers,
            DeployOptions {
                constructor_args: Value::Null,
                initial_private_state: Value::Null,
                signing_key: None,
                additional_coin_enc_public_key_mappings: None,
                current_time: block_ts,
                network_id: "undeployed".to_owned(),
                persistent_state: None,
                fee_balancing: Some(fees),
                // All thirteen verifier keys write 36 KB, 72% of a
                // block's 50 KB write budget before the fee payment adds
                // its own, and the node admits no transaction weighing
                // over 75% of a block. The called circuit's key fits.
                register_circuits: Some(vec![CircuitId::new(CIRCUIT)]),
            },
        ))
        .await
        .expect("deploy");
        assert_eq!(
            deployed.finalized_deploy_tx().status,
            TxStatus::SucceedEntirely
        );

        let args = match value_of(&vector_for(CIRCUIT)["args"]) {
            Value::Array(items) => Value::Array(items),
            other => panic!("{CIRCUIT} takes several arguments, got {other:?}"),
        };
        let (block_ts, fees) = synced_fees().await;
        let called = Box::pin(deployed.calls().call(
            &mut rng,
            &CircuitId::new(CIRCUIT),
            args,
            CallOptions {
                current_time: block_ts,
                network_id: "undeployed".to_owned(),
                fee_balancing: Some(fees),
                initial_private_state: Some(Value::Null),
                ..CallOptions::default()
            },
        ))
        .await
        .expect("call verifyK1");
        assert_eq!(called.finalized.status, TxStatus::SucceedEntirely);
        assert_eq!(called.result.private.result, Value::Bool(true));
        eprintln!(
            "{CIRCUIT} landed: tx {} in block {}",
            called.finalized.tx_id, called.finalized.block_height
        );

        let on_chain = public_data
            .query_contract_state(deployed.contract_address(), None)
            .await
            .expect("query contract state")
            .expect("contract state after the call");
        assert_eq!(on_chain.data, called.result.public.next_contract_state.data);
    }
}

/// Indexer reads for the local-network test, as the other
/// live-harness tests in this crate do them.
#[cfg(not(feature = "ledger8"))]
mod harness {
    use std::time::Duration;

    use futures::StreamExt;
    use moonproof_indexer_client::{
        subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
    };

    const SYNC_TIMEOUT: Duration = Duration::from_secs(60);

    pub(super) async fn drain_unshielded(
        indexer_url: &str,
        bech32_address: &str,
    ) -> Vec<UnshieldedTxRaw> {
        let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, None)
            .await
            .expect("open unshieldedTransactions subscription");
        let mut collected = Vec::new();
        let mut last_applied: i64 = 0;
        let mut highest_seen: i64 = 0;
        let deadline = tokio::time::Instant::now() + SYNC_TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, stream.next()).await {
                Err(_) | Ok(None) => break,
                Ok(Some(Err(e))) => panic!("unshieldedTransactions error: {e}"),
                Ok(Some(Ok(tick))) => {
                    if tick.is_progress() {
                        if let Some(h) = tick.highest_transaction_id {
                            highest_seen = highest_seen.max(h);
                        }
                        collected.push(tick);
                        if last_applied >= highest_seen {
                            break;
                        }
                        continue;
                    }
                    if let Some(id) = tick.transaction_id {
                        last_applied = last_applied.max(id);
                    }
                    collected.push(tick);
                }
            }
        }
        collected
    }

    pub(super) async fn drain_dust(indexer_url: &str) -> Vec<String> {
        let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
            .await
            .expect("open dustLedgerEvents subscription");
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + SYNC_TIMEOUT;
        let mut max_id: i64 = -1;
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, stream.next()).await {
                Err(_) | Ok(None) => break,
                Ok(Some(Err(e))) => panic!("dust event stream error: {e}"),
                Ok(Some(Ok(ev))) => {
                    if ev.id > max_id {
                        out.push(ev.raw.clone());
                        max_id = ev.id;
                    }
                    if ev.max_id <= ev.id {
                        break;
                    }
                }
            }
        }
        out
    }
}
