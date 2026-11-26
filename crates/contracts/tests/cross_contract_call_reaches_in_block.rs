//! Live-harness integration test: deploy the `adder` fixture and an
//! `adder_caller` bound to it, then call `adder_caller.add`, whose
//! circuit calls `adder.add`. The transaction carries both calls, the
//! callee claimed by its caller, and both contracts' states advance.
//!
//! Gated behind `#[ignore]` + `require_local_dev`; runs under
//! `cargo test -- --ignored`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_contracts::contract::{deploy_contract, DeployOptions};
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ContractModule, ContractModuleRegistry, ErasedProviders, FacadeWalletProvider,
    FileSystemZkConfigProvider, InMemoryPrivateStateProvider, InProcessProofProvider,
    IndexerPublicDataProvider, NodeClientMidnightProvider, PublicDataProvider, ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey, VerifierKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue as Value;
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, UnshieldedState, Wallet,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use url::Url;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

fn fixture(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

async fn executable(
    name: &str,
    zk_config: &FileSystemZkConfigProvider,
) -> Arc<IrExecutable<NoWitnesses>> {
    let exec =
        IrExecutable::from_path(fixture(name).join("runtime-ir.cbor"), Arc::new(NoWitnesses))
            .unwrap_or_else(|e| panic!("{name} runtime-ir.cbor loads: {e}"));
    let mut keys = HashMap::<String, VerifierKey>::new();
    for id in exec.provable_circuit_ids() {
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .unwrap_or_else(|e| panic!("{name} {} verifier key: {e}", id.as_str()));
        keys.insert(id.as_str().to_owned(), vk);
    }
    Arc::new(exec.with_verifier_keys(keys))
}

fn address_value(address: ContractAddress) -> Value {
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("bytes".to_owned(), Value::Bytes(address.0 .0.to_vec()));
    Value::Object(obj)
}

/// A field value read back from the ledger, as a `u64`.
fn field_at(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::Db>,
    index: usize,
) -> u64 {
    let cell = moonproof_runtime::ledger::field_at(state, index).unwrap();
    let atoms = moonproof_runtime::ledger::cell_atoms(&cell).unwrap();
    match moonproof_runtime::walker::walk_cell(&TypeDescriptor::Field, &atoms).unwrap() {
        Value::Int(n) => u64::try_from(n).unwrap(),
        Value::Bytes(le) => {
            assert!(le[8..].iter().all(|b| *b == 0));
            u64::from_le_bytes(le[..8].try_into().unwrap())
        }
        other => panic!("not a field value: {other}"),
    }
}

/// Fee balancing against a fresh sync of the genesis wallet: each
/// transaction spends Dust the previous one's sync did not see spent.
async fn fresh_fee_balancing(
    indexer_http: &str,
    sender: &Wallet,
) -> (FeeBalancingConfig, Timestamp) {
    let params = fetch_chain_parameters(indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);
    let dust_sk = sender.dust_secret_key();
    let facade = FacadeState::new(
        ShieldedState::init_empty(&sender.zswap_secret_keys(), NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(
            params.ledger_parameters.dust,
            &dust_sk,
            NetworkId::Undeployed,
        ),
        NetworkId::Undeployed,
    );
    let ticks = drain_unshielded(indexer_http, &sender.bech32_address).await;
    let facade =
        fold_unshielded_ticks(facade, sender.owner_bytes(), ticks).expect("fold unshielded ticks");
    let dust_blobs = drain_dust(indexer_http).await;
    assert!(!dust_blobs.is_empty(), "the genesis wallet holds Dust");
    let (facade, _) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    let ttl = block_ts + Duration::from_secs(3_600);
    (
        FeeBalancingConfig::new(
            facade.dust,
            dust_sk,
            block_ts,
            ttl,
            params.ledger_parameters.clone(),
        ),
        block_ts,
    )
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn cross_contract_call_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let indexer_http = endpoints.indexer_graphql_url();
    let sender = Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet");

    let adder_zk = Arc::new(FileSystemZkConfigProvider::new(fixture("adder")));
    let caller_zk = Arc::new(FileSystemZkConfigProvider::new(fixture("adder_caller")));
    let adder = executable("adder", &adder_zk).await;
    let caller = executable("adder_caller", &caller_zk).await;

    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (MIDNIGHT_PP)"));
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(caller_zk.clone())
            .with_zk_config(adder_zk.clone()),
    );
    let node_client = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(
            Url::parse(&endpoints.node_ws_url()).expect("valid ws url"),
        ))
        .await
        .expect("connect to local harness node"),
    );
    let providers = |zk_config: Arc<FileSystemZkConfigProvider>| {
        ErasedProviders::builder()
            .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
            .public_data(public_data.clone())
            .zk_config(zk_config)
            .proof(proof.clone())
            .wallet(Arc::new(FacadeWalletProvider::new(
                CoinPublicKey([0u8; 32]),
                EncPublicKey([0u8; 32]),
            )))
            .midnight(Arc::new(NodeClientMidnightProvider::new(
                node_client.clone(),
            )))
            .build()
    };

    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[1/4] rng seed={seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let deploy_options =
        |args: Value, fee_balancing: FeeBalancingConfig, now: Timestamp| DeployOptions {
            constructor_args: args,
            initial_private_state: Value::Null,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: now,
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: Some(fee_balancing),
            register_circuits: None,
        };

    let (fees, now) = fresh_fee_balancing(&indexer_http, &sender).await;
    let deployed_adder = Box::pin(deploy_contract(
        &mut rng,
        adder.clone(),
        Arc::new(providers(adder_zk.clone())),
        deploy_options(Value::Null, fees, now),
    ))
    .await
    .expect("deploy adder");
    assert_eq!(
        deployed_adder.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );
    let adder_address = *deployed_adder.contract_address();
    eprintln!(
        "[2/4] adder deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&adder_address)
    );

    // The caller resolves `adder` from this registry when its circuit
    // calls out.
    let modules = ContractModuleRegistry::new().with(
        adder_address,
        ContractModule {
            ir: Arc::new(adder.ir().clone()),
            zk_config: adder_zk.clone(),
        },
    );
    let caller_providers =
        Arc::new(providers(caller_zk.clone()).with_contract_modules(Arc::new(modules)));

    let (fees, now) = fresh_fee_balancing(&indexer_http, &sender).await;
    let deployed_caller = Box::pin(deploy_contract(
        &mut rng,
        caller.clone(),
        caller_providers.clone(),
        deploy_options(address_value(adder_address), fees, now),
    ))
    .await
    .expect("deploy adder_caller");
    assert_eq!(
        deployed_caller.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );
    eprintln!(
        "[3/4] adder_caller deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(deployed_caller.contract_address())
    );

    let (fees, now) = fresh_fee_balancing(&indexer_http, &sender).await;
    let call = Box::pin(
        deployed_caller
            .calls()
            .call(
                &mut rng,
                &CircuitId::new("add"),
                Value::Int(5),
                CallOptions {
                    current_time: now,
                    network_id: "undeployed".to_owned(),
                    fee_balancing: Some(fees),
                    initial_private_state: Some(Value::Null),
                    ..CallOptions::default()
                },
            ),
    )
    .await
    .expect("adder_caller.add");
    assert_eq!(
        call.finalized.status,
        TxStatus::SucceedEntirely,
        "the cross-contract call must succeed: {:?}",
        call.finalized.status
    );
    eprintln!(
        "[4/4] cross-contract call landed: tx {} (block {}, height {})",
        call.finalized.tx_id,
        call.finalized.block_hash.as_str(),
        call.finalized.block_height,
    );

    let adder_state = public_data
        .query_contract_state(&adder_address, None)
        .await
        .expect("query adder state")
        .expect("adder state is present");
    assert_eq!(
        field_at(&adder_state, 0),
        5,
        "the callee added to its total"
    );
    let caller_state = public_data
        .query_contract_state(deployed_caller.contract_address(), None)
        .await
        .expect("query adder_caller state")
        .expect("adder_caller state is present");
    assert_eq!(
        field_at(&caller_state, 1),
        5,
        "the caller stored the callee's result"
    );
}

async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Vec<UnshieldedTxRaw> {
    let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, None)
        .await
        .expect("open unshieldedTransactions subscription");
    let mut collected = Vec::new();
    let mut last_applied: i64 = 0;
    let mut highest_seen: i64 = 0;
    let deadline =
        tokio::time::Instant::now() + StdDuration::from_secs(UNSHIELDED_SYNC_TIMEOUT_SECS);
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

async fn drain_dust(indexer_url: &str) -> Vec<String> {
    let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
        .await
        .expect("open dustLedgerEvents subscription");
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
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
