//! Live-harness integration test for [`moonproof_runtime::sync::spawn`].
//!
//! Deploy the counter contract, spawn the long-lived sync driver
//! against the real indexer, observe the initial state, submit an
//! `increment` call, wait for the watcher to advance, and assert the
//! post-call state differs from the deploy state. Finally drop the
//! watcher and verify the spawned task exits cleanly.
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev` —
//! same shape as `contract_deploy_and_call_reaches_in_block.rs`.
//! Runs under `cargo test -- --ignored`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use midnight_base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::executables::{increment_circuit_id, CounterExecutable};
use moonproof_runtime::fee_balancing::FeeBalancingConfig;
use moonproof_runtime::providers::{
    ContractProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, IndexerPublicDataProvider, MoonproofProofProvider,
    NodeClientMidnightProvider,
};
use moonproof_runtime::state::ContractRuntimeState;
use moonproof_runtime::sync::spawn;
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey, TxStatus};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, FundedTestWallet, UnshieldedState,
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

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn sync_driver_observes_state_advance() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/8] harness reachable");

    let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
        .expect("derive genesis wallet from hex seed");

    // -----------------------------------------------------------------
    // Sync facade state — boilerplate matching the existing live tests.
    // -----------------------------------------------------------------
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
        DustState::init_empty(params.dust, &dust_sk, NetworkId::Undeployed),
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

    // -----------------------------------------------------------------
    // Provider bundle.
    // -----------------------------------------------------------------
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(counter_fixture_root()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine from MIDNIGHT_DATA_DIR"));
    let proof = Arc::new(
        MoonproofProofProvider::new(EngineProvingProvider::new(prover_engine))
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
    let providers = Arc::new(ContractProviders::new(
        private_state,
        public_data,
        zk_config.clone(),
        proof,
        wallet,
        midnight,
    ));

    use moonproof_runtime::providers::ZkConfigProvider;
    let counter_vk = zk_config
        .get_verifier_key(&increment_circuit_id())
        .await
        .expect("counter verifier key");
    let counter = Arc::new(CounterExecutable::with_verifier_key(counter_vk));

    // -----------------------------------------------------------------
    // Deploy the counter contract.
    // -----------------------------------------------------------------
    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing = FeeBalancingConfig::new(facade.dust, dust_sk.clone(), block_ts, ttl);
    let seed: u64 = rand::thread_rng().r#gen();
    let mut rng = StdRng::seed_from_u64(seed);
    eprintln!("[4/8] deploying counter (rng seed {seed:#x})");
    let deployed = deploy_contract(
        &mut rng,
        counter.clone(),
        providers.clone(),
        DeployContractOptions::<CounterExecutable> {
            constructor_args: (),
            initial_private_state: (),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: Some(fee_balancing.clone()),
        },
    )
    .await
    .expect("deploy_contract");
    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    );
    let contract_address = deployed.deploy_tx_data.public.contract_address;
    eprintln!(
        "[5/8] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    // -----------------------------------------------------------------
    // Spawn the sync driver. Initial state seeded from the deploy's
    // post-state. We immediately borrow_and_update() to consume the
    // initial snapshot tick; subsequent changed() awaits should then
    // fire only when the increment lands.
    // -----------------------------------------------------------------
    let initial_state = ContractRuntimeState::new(
        contract_address,
        deployed
            .deploy_tx_data
            .public
            .initial_contract_state
            .clone(),
    );
    let watcher = spawn(&indexer_http, initial_state, None)
        .await
        .expect("sync::spawn");
    let mut rx = watcher.watch();
    let initial_observed = rx.borrow_and_update().clone();
    assert_eq!(
        initial_observed.address(),
        &contract_address,
        "watcher must observe the deployed address"
    );
    eprintln!("[6/8] sync driver spawned, initial state observed");

    // -----------------------------------------------------------------
    // Re-fold facade for the call's fee-balancing.
    // -----------------------------------------------------------------
    let params2 = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters post-deploy");
    let block_ts2 = Timestamp::from_secs(params2.chain_time_secs);
    let facade2 = FacadeState::new(
        ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(params2.dust, &dust_sk, NetworkId::Undeployed),
        NetworkId::Undeployed,
    );
    let unshielded_ticks2 = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade2 = fold_unshielded_ticks(facade2, sender.owner_bytes(), unshielded_ticks2)
        .expect("fold unshielded ticks post-deploy");
    let dust_blobs2 = drain_dust(&indexer_http).await;
    let (facade2, _) = fold_dust_events(facade2, &dust_sk, &dust_blobs2, block_ts2)
        .expect("fold dust events post-deploy");
    let ttl2 = block_ts2 + Duration::from_secs(3_600);
    let fee_balancing2 = FeeBalancingConfig::new(facade2.dust, dust_sk.clone(), block_ts2, ttl2);

    // -----------------------------------------------------------------
    // Submit the increment call.
    // -----------------------------------------------------------------
    eprintln!("[7/8] submitting increment call");
    let call_result = deployed
        .call_tx
        .call(
            &mut rng,
            &increment_circuit_id(),
            Vec::new(),
            CallOptions::<()> {
                current_time: block_ts2,
                network_id: "undeployed".to_owned(),
                fee_balancing: Some(fee_balancing2),
                initial_private_state: Some(()),
                serialize_next_private_state: None,
                additional_coin_enc_public_key_mappings: None,
            },
        )
        .await
        .expect("call_tx.call increment");
    assert_eq!(call_result.finalized.status, TxStatus::SucceedEntirely);
    eprintln!(
        "  increment tx {} (block height {})",
        call_result.finalized.tx_id, call_result.finalized.block_height,
    );

    // -----------------------------------------------------------------
    // Wait for the watcher to surface the post-call state. The driver
    // sees one tick per ContractActions update — we accept any tick
    // whose state differs from the initial deploy state.
    // -----------------------------------------------------------------
    let initial_state_bytes = serialize_state(&initial_observed);
    let deadline =
        tokio::time::Instant::now() + StdDuration::from_secs(WATCHER_OBSERVE_TIMEOUT_SECS);
    let mut observed_advance = false;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, rx.changed()).await {
            Err(_) => break,
            Ok(Err(_)) => break,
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

    // -----------------------------------------------------------------
    // Drop the watcher cleanly. abort() causes the driver task to
    // exit; join() returns either Ok(()) (clean stream end) or a
    // JoinError-derived Provider error (the abort case). Either is
    // acceptable: the contract is "no panic, no leak".
    // -----------------------------------------------------------------
    watcher.abort();
    let join_result = watcher.join().await;
    match join_result {
        Ok(()) => {} // clean exit
        Err(err) => {
            // Acceptable: aborted-task error. Reject any other shape.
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
    midnight_serialize::tagged_serialize(state.current_state(), &mut bytes)
        .expect("serialize ContractState");
    bytes
}

// Subscription drain helpers — same shape as
// `contract_deploy_and_call_reaches_in_block.rs`.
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
            Err(_) => break,
            Ok(None) => break,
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
            Err(_) => break,
            Ok(None) => break,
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
