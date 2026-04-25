//! Live-harness integration test: deploy the counter contract and
//! invoke `increment` through the full submit pipeline against a
//! running local-dev harness.
//!
//! This is the Phase-7 capstone — proves that the concrete providers
//! (`IndexerPublicDataProvider`, `FacadeWalletProvider`,
//! `MoonproofProofProvider`, `NodeClientMidnightProvider`) compose
//! correctly with the runtime's submit pipeline under real network
//! conditions. Previously blocked by contract-tx dust-fee balancing;
//! unblocked by `FeeBalancingConfig` + `balance_dust_fee` at the
//! preimage stage.
//!
//! Gated behind `#[ignore]` + `require_local_dev`; runs under
//! `cargo test -- --ignored`. Serialised with `serial_test` to avoid
//! racing the wallet-crate integration tests that share the same
//! genesis wallet.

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
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey, TxStatus};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, FundedTestWallet, UnshieldedState,
};
use url::Url;

use std::path::PathBuf;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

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
async fn contract_deploy_and_call_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/9] harness reachable");

    let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
        .expect("derive genesis wallet from hex seed");
    eprintln!("[2/9] genesis wallet derived: {}", sender.bech32_address);

    // -----------------------------------------------------------------
    // Step 1: Sync the facade state from the indexer so we have dust
    // coverage for fee balancing.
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

    eprintln!("[3/9] syncing unshielded from indexer (up to {UNSHIELDED_SYNC_TIMEOUT_SECS}s)");
    let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    assert!(
        facade.unshielded.available_len() > 0,
        "genesis wallet must have NIGHT UTXOs — is the harness seeded?"
    );
    eprintln!(
        "[4/9] unshielded synced: {} UTXOs available",
        facade.unshielded.available_len()
    );

    eprintln!("[5/9] syncing dust events (up to {DUST_EVENT_TIMEOUT_SECS}s)");
    let dust_blobs = drain_dust(&indexer_http).await;
    assert!(
        !dust_blobs.is_empty(),
        "harness must have at least the master registration's dust events"
    );
    let (facade, _changes) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    eprintln!("[6/9] dust state synced ({} blobs)", dust_blobs.len());

    // -----------------------------------------------------------------
    // Step 2: Assemble the ContractProviders bundle.
    // -----------------------------------------------------------------
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(counter_fixture_root()));

    // Proof provider (in-process prover). Pre-fetches SRS for the
    // counter's `k` on demand — first deploy/call is slow.
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine from MIDNIGHT_DATA_DIR"));
    let proof = Arc::new(
        MoonproofProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );

    // The counter contract doesn't emit coins, so zero-keys are safe —
    // no output will be addressed to us via the Zswap key path.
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
        private_state.clone(),
        public_data.clone(),
        zk_config.clone(),
        proof.clone(),
        wallet.clone(),
        midnight.clone(),
    ));

    // -----------------------------------------------------------------
    // Step 3: Load the counter executable with its embedded VK.
    // -----------------------------------------------------------------
    use moonproof_runtime::providers::ZkConfigProvider;
    let counter_vk = zk_config
        .get_verifier_key(&increment_circuit_id())
        .await
        .expect("counter fixture increment.verifier must load");
    let counter = Arc::new(CounterExecutable::with_verifier_key(counter_vk));

    // -----------------------------------------------------------------
    // Step 4: Deploy.
    // -----------------------------------------------------------------
    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing = FeeBalancingConfig::new(facade.dust, dust_sk.clone(), block_ts, ttl);

    // Seed from wall-clock entropy so each harness run produces a
    // fresh contract address (and a fresh signing key). Deterministic
    // seeding across runs would reuse the same ContractDeploy nonce →
    // same derived address → `TransactionInvalid::ContractAlreadyDeployed`
    // on the second run against a harness that persists state.
    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!(
        "[7/9] submitting deploy tx (may take a few minutes for proving) — rng seed={seed:#x}"
    );
    let mut rng = StdRng::seed_from_u64(seed);
    let deploy_opts = DeployContractOptions::<CounterExecutable> {
        constructor_args: (),
        initial_private_state: (),
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing.clone()),
    };
    let deployed = deploy_contract(&mut rng, counter.clone(), providers.clone(), deploy_opts)
        .await
        .expect("deploy_contract");

    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely,
        "deploy tx must succeed entirely — status: {:?}",
        deployed.deploy_tx_data.public.finalized.status
    );
    eprintln!(
        "  counter deployed at {} — deploy tx {}",
        moonproof_runtime::state::contract_address_to_hex(
            &deployed.deploy_tx_data.public.contract_address
        ),
        deployed.deploy_tx_data.public.finalized.tx_id
    );

    // -----------------------------------------------------------------
    // Step 5: Re-sync the facade's dust state after the deploy spent
    // some dust. We drain again and re-fold so the subsequent call tx
    // has an up-to-date DustState for its own fee-balancing pass.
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
    // Step 6: Call `increment`.
    // -----------------------------------------------------------------
    eprintln!("[8/9] submitting increment call");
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
                // Counter is stateless — PrivateState = (). Pass
                // Some(()) so `create_unproven_call_tx` takes the
                // "caller supplied explicit initial state" branch
                // instead of raising `IncompleteCallTxPrivateStateConfig`.
                initial_private_state: Some(()),
                serialize_next_private_state: None,
                additional_coin_enc_public_key_mappings: None,
            },
        )
        .await
        .expect("call_tx.call increment");

    assert_eq!(
        call_result.finalized.status,
        TxStatus::SucceedEntirely,
        "increment call must succeed — status: {:?}",
        call_result.finalized.status
    );
    eprintln!(
        "  increment call landed in block: tx {} (block {}, height {})",
        call_result.finalized.tx_id,
        call_result.finalized.block_hash.as_str(),
        call_result.finalized.block_height,
    );

    // -----------------------------------------------------------------
    // Step 7: Verify the on-chain state advanced — the counter cell
    // should now hold value 1. Queried via the public-data provider.
    // -----------------------------------------------------------------
    use moonproof_runtime::providers::PublicDataProvider;
    let post_call_state = public_data
        .query_contract_state(&deployed.deploy_tx_data.public.contract_address, None)
        .await
        .expect("query_contract_state")
        .expect("contract state must be present after call");
    // Smoke check: the state serializes to different bytes than the
    // fresh deploy state. A deeper invariant check (decoding the cell
    // at path [u8(0)] and asserting == 1) requires a VM fold helper;
    // for this test the state diff is enough to prove the call
    // applied.
    let fresh_bytes = {
        let mut b = Vec::new();
        midnight_serialize::tagged_serialize(
            &deployed.deploy_tx_data.public.initial_contract_state,
            &mut b,
        )
        .expect("serialize fresh deploy state");
        b
    };
    let post_bytes = {
        let mut b = Vec::new();
        midnight_serialize::tagged_serialize(&post_call_state, &mut b)
            .expect("serialize post-call state");
        b
    };
    assert_ne!(
        fresh_bytes, post_bytes,
        "counter state must have advanced after increment"
    );
    eprintln!("[9/9] post-call contract state differs from deploy state — increment applied");
}

// =====================================================================
// Subscription drain helpers — shared pattern with genesis integration tests.
// =====================================================================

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
