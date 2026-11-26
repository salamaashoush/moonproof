//! Live-harness integration test: deploy the `schnorr_gate` contract and
//! invoke `gatedBump(s)` through the full submit pipeline against a
//! running local-dev harness.
//!
//! This is the e2e cousin of `crates/runtime/tests/schnorr_ir_executable.rs`.
//! Where that test confirms the seven `JubJub` native arms produce the
//! right values off-chain, this one confirms the same circuit body
//! flows through compactc's ZK pipeline, the local proof-server, and
//! lands in a real block — exercising `ecMulGenerator`, `ecMul`,
//! `ecAdd`, `jubjubPointX`, `jubjubPointY`, and `constructJubjubPoint`
//! end-to-end.
//!
//! `jubjubScalarFromNative` is not exercised here — invoking it from
//! non-stdlib code currently triggers a compactc internal-error in the
//! merged fork (separate compiler bug; off-chain executor coverage in
//! `schnorr_ir_executable.rs` is sufficient to verify the runtime arm).
//!
//! Gated behind `#[ignore]` + `require_local_dev`; runs under
//! `cargo test -- --ignored`.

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
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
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

fn schnorr_gate_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/schnorr_gate");
    p
}

fn schnorr_gate_ir_path() -> PathBuf {
    let mut p = schnorr_gate_fixture_root();
    p.push("runtime-ir.cbor");
    p
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn schnorr_gate_deploy_and_call_reaches_in_block() {
    use moonproof_contracts::providers::PublicDataProvider;
    use moonproof_contracts::providers::ZkConfigProvider;

    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/9] harness reachable");

    let sender =
        Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet from hex seed");
    eprintln!("[2/9] genesis wallet derived: {}", sender.bech32_address);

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

    eprintln!("[3/9] syncing unshielded from indexer");
    let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    assert!(facade.unshielded.available_len() > 0);
    eprintln!("[4/9] unshielded synced");

    eprintln!("[5/9] syncing dust events");
    let dust_blobs = drain_dust(&indexer_http).await;
    assert_ne!(dust_blobs, [] as [String; 0]);
    let (facade, _) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    eprintln!("[6/9] dust state synced");

    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(schnorr_gate_fixture_root()));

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
            .private_state(private_state.clone())
            .public_data(public_data.clone())
            .zk_config(zk_config.clone())
            .proof(proof.clone())
            .wallet(wallet.clone())
            .midnight(midnight.clone())
            .build(),
    );

    let gated_vk = zk_config
        .get_verifier_key(&CircuitId::new("gatedBump"))
        .await
        .expect("schnorr_gate fixture gatedBump.verifier must load");
    let executable = Arc::new(
        IrExecutable::from_path(schnorr_gate_ir_path(), Arc::new(NoWitnesses))
            .expect("schnorr_gate runtime-ir.cbor loads")
            .with_verifier_key("gatedBump", gated_vk),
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
    eprintln!("[7/9] submitting deploy tx — rng seed={seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let deploy_opts = DeployOptions {
        constructor_args: Value::Null,
        initial_private_state: Value::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing.clone()),
        register_circuits: None,
    };
    let deployed = Box::pin(deploy_contract(
        &mut rng,
        executable.clone(),
        providers.clone(),
        deploy_opts,
    ))
    .await
    .expect("deploy_contract");

    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely,
    );
    eprintln!(
        "  schnorr_gate deployed at {} — deploy tx {}",
        moonproof_runtime::state::contract_address_to_hex(deployed.contract_address()),
        deployed.finalized_deploy_tx().tx_id
    );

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

    // Pick a non-zero scalar so `ecMulGenerator(s)` produces a non-identity
    // point — the contract's `assert(jubjubPointX(reconstructed) == x)`
    // round-trip then exercises every other JubJub native arm.
    let scalar = Value::Int(7);

    eprintln!("[8/9] submitting gatedBump call (scalar = 7)");
    let call_result = Box::pin(deployed.calls().call(
        &mut rng,
        &CircuitId::new("gatedBump"),
        scalar,
        CallOptions {
            current_time: block_ts2,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(fee_balancing2),
            initial_private_state: Some(Value::Null),
            ..CallOptions::default()
        },
    ))
    .await
    .expect("call_tx.call gatedBump");

    assert_eq!(
        call_result.finalized.status,
        TxStatus::SucceedEntirely,
        "gatedBump call must succeed — status: {:?}",
        call_result.finalized.status
    );
    eprintln!(
        "  gatedBump call landed in block: tx {} (block {}, height {})",
        call_result.finalized.tx_id,
        call_result.finalized.block_hash.as_str(),
        call_result.finalized.block_height,
    );

    let post_call_state = public_data
        .query_contract_state(deployed.contract_address(), None)
        .await
        .expect("query_contract_state")
        .expect("contract state must be present after call");
    let fresh_bytes = {
        let mut b = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&deployed.initial_contract_state(), &mut b)
            .expect("serialize fresh deploy state");
        b
    };
    let post_bytes = {
        let mut b = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&post_call_state, &mut b)
            .expect("serialize post-call state");
        b
    };
    assert_ne!(
        fresh_bytes, post_bytes,
        "bumps counter must have advanced after gatedBump"
    );
    eprintln!("[9/9] post-call contract state differs from deploy state — gatedBump applied");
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
            }
        }
    }
    out
}
