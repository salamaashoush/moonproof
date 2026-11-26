//! Live-harness integration test for the registry contract — proves
//! the runtime's private-state machinery round-trips end-to-end.
//!
//! Sequence:
//!
//! 1. Deploy the registry contract with `persistent_state` set to the
//!    serialized initial private state (u64 → 8 LE bytes).
//! 2. Call `incrementBy(amount=3)` with the private state and a
//!    serializer. On `SucceedEntirely`, the runtime fires the
//!    serializer and writes the rotated state.
//! 3. Read provider; assert persisted u64 is now 1.
//! 4. Call `incrementBy(amount=5)` with the deserialized value as
//!    initial. Witness observes 1, returns 1 as result; provider
//!    rotates to 2.
//! 5. Read provider; assert it now stores 2.
//! 6. Verify on-chain state advanced.
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev`.


macro_rules! rv {
    ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
}

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use moonproof_runtime_ir::RuntimeValue as Value;
use url::Url;

use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_contracts::contract::{deploy_contract, DeployOptions};
use moonproof_contracts::error::ContractRuntimeError;
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider, PrivateStateProvider, ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey, PrivateStateId};
use moonproof_contracts::TxStatus;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, Wallet, UnshieldedState,
};

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Default)]
struct LocalCountWitnesses;

impl Witnesses for LocalCountWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        if witness_name != "localCount" {
            return Err(IrDriverError::Witness(format!(
                "unexpected witness '{witness_name}'"
            )));
        }
        let current = private_state.as_u64().unwrap_or(0);
        let next = current.saturating_add(1);
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: Value::Int(i128::from(current)),
            next_private_state: Value::Int(i128::from(next)),
        })
    }
}

fn registry_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/registry");
    p
}

fn registry_ir_path() -> PathBuf {
    let mut p = registry_fixture_root();
    p.push("runtime-ir.cbor");
    p
}

fn encode_state(state: u64) -> Vec<u8> {
    state.to_le_bytes().to_vec()
}

fn decode_state(bytes: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    buf.copy_from_slice(bytes);
    u64::from_le_bytes(buf)
}

type RegistrySerializer =
    Box<dyn Fn(&Value) -> moonproof_contracts::error::Result<Vec<u8>> + Send + Sync>;

fn registry_serializer() -> RegistrySerializer {
    Box::new(|state: &Value| Ok(encode_state(state.as_u64().unwrap_or(0))))
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn registry_two_calls_round_trip_private_state() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/9] harness reachable");

    let sender = Wallet::genesis(NetworkId::Undeployed)
        .expect("derive genesis wallet from hex seed");
    let indexer_http = endpoints.indexer_graphql_url();
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);
    let dust_sk = sender.dust_secret_key();
    let zswap_keys = sender.zswap_secret_keys();

    let facade = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.ledger_parameters.dust,
        block_ts,
    )
    .await;
    eprintln!("[2/9] facade synced");

    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(registry_fixture_root()));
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

    let vk = zk_config
        .get_verifier_key(&CircuitId::new("incrementBy"))
        .await
        .expect("registry verifier key");
    let registry = Arc::new(
        IrExecutable::from_path(registry_ir_path(), Arc::new(LocalCountWitnesses))
            .expect("registry runtime-ir.cbor loads")
            .with_verifier_key("incrementBy", vk),
    );

    let psi = PrivateStateId::new("registry-state");
    let initial_state: u64 = 0;
    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing =
        FeeBalancingConfig::new(
            facade.dust.clone(),
            dust_sk.clone(),
            block_ts,
            ttl,
            params.ledger_parameters.clone(),
        );
    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[3/9] deploying registry (rng seed {seed:#x})");
    let mut rng = StdRng::seed_from_u64(seed);
    let deployed = Box::pin(deploy_registry_with_dust_retry(
        &mut rng,
        registry.clone(),
        providers.clone(),
        psi.clone(),
        initial_state,
        block_ts,
        fee_balancing,
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.ledger_parameters.dust,
    ))
    .await;
    let contract_address = *deployed.contract_address();
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );

    private_state
        .set_contract_address(&contract_address)
        .await
        .unwrap();
    let stored = private_state
        .get(&psi)
        .await
        .expect("provider get")
        .expect("initial state must be persisted at deploy time");
    assert_eq!(decode_state(&stored), initial_state);

    let (block_ts2, ledger_parameters2) = refresh_chain(&indexer_http).await;
    let facade2 = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.ledger_parameters.dust,
        block_ts2,
    )
    .await;
    let ttl2 = block_ts2 + Duration::from_secs(3_600);
    let fee_balancing2 =
        FeeBalancingConfig::new(facade2.dust.clone(), dust_sk.clone(), block_ts2, ttl2, ledger_parameters2);

    eprintln!("[5/9] submitting incrementBy(amount=3) — call 1");
    let call1 = Box::pin(
        deployed
            .calls()
            .call(
                &mut rng,
                &CircuitId::new("incrementBy"),
                rv!(3u16),
                CallOptions {
                    current_time: block_ts2,
                    network_id: "undeployed".to_owned(),
                    fee_balancing: Some(fee_balancing2),
                    initial_private_state: Some(Value::Int(i128::from(initial_state))),
                    serialize_next_private_state: Some(registry_serializer()),
                    ..CallOptions::default()
                },
            ),
    )
    .await
    .expect("call_tx.call incrementBy(3)");
    assert_eq!(call1.finalized.status, TxStatus::SucceedEntirely);
    assert_eq!(call1.result.private.next_private_state.as_u64(), Some(1u64));
    let post1 = private_state
        .get(&psi)
        .await
        .expect("provider get after call 1")
        .expect("serializer must have persisted next_private_state");
    assert_eq!(decode_state(&post1), 1);

    let observed_into_call2 = decode_state(&post1);
    let (block_ts3, ledger_parameters3) = refresh_chain(&indexer_http).await;
    let facade3 = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.ledger_parameters.dust,
        block_ts3,
    )
    .await;
    let ttl3 = block_ts3 + Duration::from_secs(3_600);
    let fee_balancing3 =
        FeeBalancingConfig::new(facade3.dust.clone(), dust_sk.clone(), block_ts3, ttl3, ledger_parameters3);

    eprintln!(
        "[7/9] submitting incrementBy(amount=5) — call 2 (initial_private_state={observed_into_call2})"
    );
    let call2 = Box::pin(
        deployed
            .calls()
            .call(
                &mut rng,
                &CircuitId::new("incrementBy"),
                rv!(5u16),
                CallOptions {
                    current_time: block_ts3,
                    network_id: "undeployed".to_owned(),
                    fee_balancing: Some(fee_balancing3),
                    initial_private_state: Some(Value::Int(i128::from(observed_into_call2))),
                    serialize_next_private_state: Some(registry_serializer()),
                    ..CallOptions::default()
                },
            ),
    )
    .await
    .expect("call_tx.call incrementBy(5)");
    assert_eq!(call2.finalized.status, TxStatus::SucceedEntirely);
    assert_eq!(call2.result.private.next_private_state.as_u64(), Some(2u64));
    assert_eq!(call2.result.private.result.as_u64(), Some(1u64));

    let post2 = private_state
        .get(&psi)
        .await
        .expect("provider get after call 2")
        .expect("serializer must have persisted next_private_state");
    assert_eq!(decode_state(&post2), 2);

    let post_state = providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-call state")
        .expect("contract state present");
    let mut deploy_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(
        &deployed.initial_contract_state(),
        &mut deploy_bytes,
    )
    .unwrap();
    moonproof_ledger::serialize::tagged_serialize(&post_state, &mut post_bytes).unwrap();
    assert_ne!(deploy_bytes, post_bytes);
}

async fn refresh_chain(
    indexer_url: &str,
) -> (Timestamp, moonproof_ledger::ledger::structure::LedgerParameters) {
    let params = fetch_chain_parameters(indexer_url)
        .await
        .expect("fetch chain parameters");
    (
        Timestamp::from_secs(params.chain_time_secs),
        params.ledger_parameters,
    )
}

async fn sync_genesis_wallet(
    indexer_url: &str,
    sender: &Wallet,
    dust_sk: &moonproof_ledger::ledger::dust::DustSecretKey,
    zswap_keys: &moonproof_ledger::zswap::keys::SecretKeys,
    dust_params: moonproof_ledger::ledger::dust::DustParameters,
    block_ts: Timestamp,
) -> FacadeState {
    let facade = FacadeState::new(
        ShieldedState::init_empty(zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(dust_params, dust_sk, NetworkId::Undeployed),
        NetworkId::Undeployed,
    );
    let unshielded_ticks = drain_unshielded(indexer_url, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    let dust_blobs = drain_dust(indexer_url).await;
    let (facade, _) =
        fold_dust_events(facade, dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    facade
}

#[allow(clippy::too_many_arguments)]
async fn deploy_registry_with_dust_retry(
    rng: &mut StdRng,
    executable: Arc<IrExecutable<LocalCountWitnesses>>,
    providers: Arc<ErasedProviders>,
    psi: PrivateStateId,
    initial_state: u64,
    initial_block_ts: Timestamp,
    initial_fee: FeeBalancingConfig,
    indexer_url: &str,
    sender: &Wallet,
    dust_sk: &moonproof_ledger::ledger::dust::DustSecretKey,
    zswap_keys: &moonproof_ledger::zswap::keys::SecretKeys,
    dust_params: moonproof_ledger::ledger::dust::DustParameters,
) -> moonproof_contracts::Contract<LocalCountWitnesses> {
    const MAX_DEPLOY_ATTEMPTS: usize = 4;
    const DEPLOY_RETRY_DELAY_SECS: u64 = 30;

    let mut block_ts = initial_block_ts;
    let mut fee = initial_fee;
    for attempt in 1..=MAX_DEPLOY_ATTEMPTS {
        let opts = DeployOptions {
            constructor_args: Value::Null,
            initial_private_state: Value::Int(i128::from(initial_state)),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: Some((psi.clone(), encode_state(initial_state))),
            fee_balancing: Some(fee.clone()),
            register_circuits: None,
        };
        match Box::pin(deploy_contract(rng, executable.clone(), providers.clone(), opts)).await {
            Ok(d) => return d,
            Err(ContractRuntimeError::Wallet(
                moonproof_wallet::WalletError::InsufficientFunds { token },
            )) if token == "dust" => {
                assert!(attempt != MAX_DEPLOY_ATTEMPTS, 
                    "deploy_contract: InsufficientFunds(dust) persisted across \
                     {MAX_DEPLOY_ATTEMPTS} attempts"
                );
                eprintln!(
                    "WARN: deploy attempt {attempt}/{MAX_DEPLOY_ATTEMPTS} hit \
                     InsufficientFunds(dust); waiting {DEPLOY_RETRY_DELAY_SECS}s"
                );
                tokio::time::sleep(StdDuration::from_secs(DEPLOY_RETRY_DELAY_SECS)).await;
                let (refreshed_ts, ledger_parameters) = refresh_chain(indexer_url).await;
                block_ts = refreshed_ts;
                let facade = sync_genesis_wallet(
                    indexer_url,
                    sender,
                    dust_sk,
                    zswap_keys,
                    dust_params,
                    block_ts,
                )
                .await;
                let ttl = block_ts + Duration::from_secs(3_600);
                fee = FeeBalancingConfig::new(
                    facade.dust.clone(),
                    dust_sk.clone(),
                    block_ts,
                    ttl,
                    ledger_parameters,
                );
            }
            Err(other) => panic!("deploy_contract: {other:?}"),
        }
    }
    unreachable!()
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
