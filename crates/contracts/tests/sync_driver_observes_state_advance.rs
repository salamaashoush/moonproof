//! Live-harness integration test for [`moonproof_contracts::sync::spawn`].
//!
//! Deploy the counter contract, spawn the long-lived sync driver
//! against the real indexer, observe the initial state, submit an
//! `increment` call, wait for the watcher to advance, and assert the
//! post-call state differs from the deploy state. Finally drop the
//! watcher and verify the spawned task exits cleanly.
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use moonproof_contracts::contract::{deploy_contract, DeployOptions};
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider,
};
use moonproof_contracts::sync::spawn;
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::state::ContractRuntimeState;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, UnshieldedState, Wallet,
};
use url::Url;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;
const WATCHER_OBSERVE_TIMEOUT_SECS: u64 = 120;

fn counter_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/counter");
    p
}

fn counter_ir_path() -> PathBuf {
    let mut p = counter_fixture_root();
    p.push("runtime-ir.cbor");
    p
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn sync_driver_observes_state_advance() {
    use moonproof_contracts::providers::ZkConfigProvider;

    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/8] harness reachable");

    let sender =
        Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet from hex seed");

    let indexer_http = endpoints.indexer_graphql_url();
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

    let dust_sk = sender.dust_secret_key();
    let zswap_keys = sender.zswap_secret_keys();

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
    eprintln!("[2/8] genesis wallet derived");

    let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    let dust_blobs = drain_dust(&indexer_http).await;
    let (facade, _) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    eprintln!("[3/8] facade synced");

    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(counter_fixture_root()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (MIDNIGHT_PP)"));
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );
    let wallet = Arc::new(FacadeWalletProvider::new(
        CoinPublicKey([0u8; 32]),
        EncPublicKey([0u8; 32]),
    ));
    let node_url = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
    let node_client = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(node_url))
            .await
            .expect("connect to local harness node"),
    );
    let midnight = Arc::new(NodeClientMidnightProvider::new(node_client));
    let providers = Arc::new(
        ErasedProviders::builder()
            .private_state(private_state)
            .public_data(public_data)
            .zk_config(zk_config.clone())
            .proof(proof)
            .wallet(wallet)
            .midnight(midnight)
            .build(),
    );

    let counter_vk = zk_config
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter verifier key");
    let counter = Arc::new(
        IrExecutable::from_path(counter_ir_path(), Arc::new(NoWitnesses))
            .expect("counter runtime-ir.cbor loads")
            .with_verifier_key("increment", counter_vk),
    );

    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing = FeeBalancingConfig::new(
        facade.dust,
        dust_sk.clone(),
        block_ts,
        ttl,
        params.ledger_parameters.clone(),
    );
    let seed: u64 = rand::thread_rng().r#gen();
    let mut rng = StdRng::seed_from_u64(seed);
    eprintln!("[4/8] deploying counter (rng seed {seed:#x})");
    let deployed = Box::pin(deploy_contract(
        &mut rng,
        counter.clone(),
        providers.clone(),
        DeployOptions {
            constructor_args: Value::Null,
            initial_private_state: Value::Null,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: Some(fee_balancing.clone()),
            register_circuits: None,
        },
    ))
    .await
    .expect("deploy_contract");
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );
    let contract_address = *deployed.contract_address();
    eprintln!(
        "[5/8] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    let initial_state =
        ContractRuntimeState::new(contract_address, deployed.initial_contract_state().clone());
    let watcher = spawn(&indexer_http, initial_state, None)
        .await
        .expect("sync::spawn");
    let mut rx = watcher.watch();
    let initial_observed = rx.borrow_and_update().clone();
    assert_eq!(initial_observed.address(), &contract_address);
    eprintln!("[6/8] sync driver spawned, initial state observed");

    let params2 = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters post-deploy");
    let block_ts2 = Timestamp::from_secs(params2.chain_time_secs);
    let facade2 = FacadeState::new(
        ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(
            params2.ledger_parameters.dust,
            &dust_sk,
            NetworkId::Undeployed,
        ),
        NetworkId::Undeployed,
    );
    let unshielded_ticks2 = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade2 = fold_unshielded_ticks(facade2, sender.owner_bytes(), unshielded_ticks2)
        .expect("fold unshielded ticks post-deploy");
    let dust_blobs2 = drain_dust(&indexer_http).await;
    let (facade2, _) = fold_dust_events(facade2, &dust_sk, &dust_blobs2, block_ts2)
        .expect("fold dust events post-deploy");
    let ttl2 = block_ts2 + Duration::from_secs(3_600);
    let fee_balancing2 = FeeBalancingConfig::new(
        facade2.dust,
        dust_sk.clone(),
        block_ts2,
        ttl2,
        params2.ledger_parameters.clone(),
    );

    eprintln!("[7/8] submitting increment call");
    let call_result = Box::pin(deployed.calls().call(
        &mut rng,
        &CircuitId::new("increment"),
        Value::Null,
        CallOptions {
            current_time: block_ts2,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(fee_balancing2),
            initial_private_state: Some(Value::Null),
            ..CallOptions::default()
        },
    ))
    .await
    .expect("call_tx.call increment");
    assert_eq!(call_result.finalized.status, TxStatus::SucceedEntirely);

    let initial_state_bytes = serialize_state(&initial_observed);
    let deadline =
        tokio::time::Instant::now() + StdDuration::from_secs(WATCHER_OBSERVE_TIMEOUT_SECS);
    let mut observed_advance = false;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, rx.changed()).await {
            Err(_) | Ok(Err(_)) => break,
            Ok(Ok(())) => {
                let next = rx.borrow_and_update().clone();
                let next_bytes = serialize_state(&next);
                if next_bytes != initial_state_bytes {
                    observed_advance = true;
                    break;
                }
            }
        }
    }
    assert!(
        observed_advance,
        "sync driver must observe the post-call state diff within {WATCHER_OBSERVE_TIMEOUT_SECS}s"
    );
    eprintln!("[8/8] sync driver observed state advance");

    watcher.abort();
    let join_result = watcher.join().await;
    match join_result {
        Ok(()) => {}
        Err(err) => {
            let msg = format!("{err}");
            assert!(
                msg.contains("driver task join failed") || msg.contains("cancelled"),
                "unexpected watcher exit: {msg}"
            );
        }
    }
}

fn serialize_state(state: &ContractRuntimeState) -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(state.current_state(), &mut bytes)
        .expect("serialize ContractState");
    bytes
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
