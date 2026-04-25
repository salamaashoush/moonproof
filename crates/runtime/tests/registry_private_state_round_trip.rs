//! Live-harness integration test for the registry contract — proves
//! the runtime's private-state machinery round-trips end-to-end.
//!
//! Sequence:
//!
//! 1. Deploy the registry contract with `persistent_state =
//!    Some((PrivateStateId::new("registry"), encoded(0u64)))`. The
//!    deploy persists the initial private state.
//! 2. Call `incrementBy(amount=3)` with
//!    `initial_private_state: Some(0)` and a `serialize_next_private_state`
//!    closure that encodes the u64 to LE bytes. On
//!    `SucceedEntirely`, the runtime fires the serializer and writes
//!    the rotated state under the same `PrivateStateId`.
//! 3. Read the provider back; deserialize; assert the persisted u64
//!    is now 1 (= 0 + 1, per the witness-rotation rule baked into
//!    `RegistryExecutable::execute_circuit`).
//! 4. Call `incrementBy(amount=5)` with the deserialized value as the
//!    new `initial_private_state`. The on-chain `round` advances by
//!    5 + 3 = 8; the witness observes the previously-persisted 1 and
//!    returns 1 as the circuit result.
//! 5. Read the provider back again; assert it now stores 2.
//! 6. Verify the on-chain post-state differs from the deploy state
//!    (counter advanced).
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev`;
//! runs under `cargo test -- --ignored`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use midnight_base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use url::Url;

use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::deploy_contract::{deploy_contract, DeployContractOptions};
use moonproof_runtime::error::ContractRuntimeError;
use moonproof_runtime::executables::{
    increment_by_circuit_id, IncrementByArgs, RegistryExecutable,
};
use moonproof_runtime::fee_balancing::FeeBalancingConfig;
use moonproof_runtime::providers::{
    ContractProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, IndexerPublicDataProvider, MoonproofProofProvider,
    NodeClientMidnightProvider, PrivateStateProvider, ZkConfigProvider,
};
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey, PrivateStateId, TxStatus};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, FundedTestWallet, UnshieldedState,
};

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

fn registry_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/registry");
    p
}

/// Encode a u64 private state for the provider. Little-endian fixed
/// width — round-trips byte-stable so `decode_state` can read it back.
fn encode_state(state: u64) -> Vec<u8> {
    state.to_le_bytes().to_vec()
}

fn decode_state(bytes: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    buf.copy_from_slice(bytes);
    u64::from_le_bytes(buf)
}

/// One-line type alias — `clippy::type_complexity` flags the inline
/// closure type otherwise. Matches the runtime's
/// `PrivateStateSerializer<u64>` shape exactly.
type RegistrySerializer =
    Box<dyn Fn(&u64) -> moonproof_runtime::error::Result<Vec<u8>> + Send + Sync>;

/// Build a serializer closure for the registry's `u64` private
/// state. `Box<dyn Fn>` so the runtime can call it on every
/// `SucceedEntirely`.
fn registry_serializer() -> RegistrySerializer {
    Box::new(|state: &u64| Ok(encode_state(*state)))
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn registry_two_calls_round_trip_private_state() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/9] harness reachable");

    let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
        .expect("derive genesis wallet from hex seed");
    let indexer_http = endpoints.indexer_graphql_url();
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);
    let dust_sk = sender.dust_secret_key();
    let zswap_keys = sender.zswap_secret_keys();

    // -----------------------------------------------------------------
    // Sync the genesis wallet's facade state. Same boilerplate as the
    // existing live tests; we retry the dust drain a few times in case
    // the wallet-indexer hasn't surfaced events yet on a freshly-reset
    // harness.
    // -----------------------------------------------------------------
    let facade = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.dust,
        block_ts,
    )
    .await;
    eprintln!(
        "[2/9] facade synced ({} dust events)",
        facade.dust.parameters().night_dust_ratio
    );

    // -----------------------------------------------------------------
    // Provider bundle. The private-state provider is the live
    // InMemoryPrivateStateProvider that the runtime fires the
    // serializer against on success.
    // -----------------------------------------------------------------
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(registry_fixture_root()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine from MIDNIGHT_DATA_DIR"));
    let proof = Arc::new(
        MoonproofProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );
    // The registry contract emits no shielded coins, so a zero wallet
    // is sufficient.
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
    // Load the registry executable with its embedded VK.
    // -----------------------------------------------------------------
    let vk = zk_config
        .get_verifier_key(&increment_by_circuit_id())
        .await
        .expect("registry verifier key");
    let registry = Arc::new(RegistryExecutable::with_verifier_key(vk));

    // -----------------------------------------------------------------
    // Deploy the contract with `persistent_state` so the runtime
    // installs the initial private state under "registry-state" and
    // the resulting CircuitCallTx is bound to that PrivateStateId
    // (without it the serializer closure never fires — both id +
    // serializer must be present).
    // -----------------------------------------------------------------
    let psi = PrivateStateId::new("registry-state");
    let initial_state: u64 = 0;
    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing =
        FeeBalancingConfig::new(facade.dust.clone(), dust_sk.clone(), block_ts, ttl);
    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!(
        "[3/9] deploying registry contract (rng seed {seed:#x}, initial_private_state={initial_state})"
    );
    let mut rng = StdRng::seed_from_u64(seed);
    let deployed = deploy_registry_with_dust_retry(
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
        params.dust,
    )
    .await;
    let contract_address = deployed.deploy_tx_data.public.contract_address;
    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    );
    eprintln!(
        "[4/9] registry deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    // The private-state provider must now have the initial state under
    // our chosen id.
    private_state
        .set_contract_address(&contract_address)
        .await
        .unwrap();
    let stored = private_state
        .get(&psi)
        .await
        .expect("provider get")
        .expect("initial state must be persisted at deploy time");
    assert_eq!(
        decode_state(&stored),
        initial_state,
        "deploy must persist the initial private state under the chosen id"
    );
    eprintln!(
        "  initial private state persisted: {}",
        decode_state(&stored)
    );

    // -----------------------------------------------------------------
    // Call 1: incrementBy(amount=3). Initial private state = 0
    // (caller-supplied). Serializer fires on success and persists 1.
    // -----------------------------------------------------------------
    let block_ts2 = refresh_block_ts(&indexer_http).await;
    let facade2 = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.dust,
        block_ts2,
    )
    .await;
    let ttl2 = block_ts2 + Duration::from_secs(3_600);
    let fee_balancing2 =
        FeeBalancingConfig::new(facade2.dust.clone(), dust_sk.clone(), block_ts2, ttl2);

    eprintln!("[5/9] submitting incrementBy(amount=3) — call 1");
    let call1 = deployed
        .call_tx
        .call(
            &mut rng,
            &increment_by_circuit_id(),
            IncrementByArgs { amount: 3 }.to_aligned_values(),
            CallOptions::<u64> {
                current_time: block_ts2,
                network_id: "undeployed".to_owned(),
                fee_balancing: Some(fee_balancing2),
                initial_private_state: Some(initial_state),
                serialize_next_private_state: Some(registry_serializer()),
                additional_coin_enc_public_key_mappings: None,
            },
        )
        .await
        .expect("call_tx.call incrementBy(3)");
    assert_eq!(call1.finalized.status, TxStatus::SucceedEntirely);
    assert_eq!(
        call1.result.private.next_private_state, 1,
        "witness rotation must produce 1 from initial 0"
    );
    let post1 = private_state
        .get(&psi)
        .await
        .expect("provider get after call 1")
        .expect("serializer must have persisted next_private_state");
    assert_eq!(
        decode_state(&post1),
        1,
        "call 1's serializer must have written 1 to the provider"
    );
    eprintln!(
        "[6/9] call 1 landed; provider now stores private state = {}",
        decode_state(&post1)
    );

    // -----------------------------------------------------------------
    // Call 2: incrementBy(amount=5). Read the provider, deserialize,
    // pass as initial_private_state. Witness observes the persisted
    // value (1); next_private_state rotates to 2; on-chain `round`
    // is now 0 + 3 + 5 = 8.
    // -----------------------------------------------------------------
    let observed_into_call2 = decode_state(&post1);
    let block_ts3 = refresh_block_ts(&indexer_http).await;
    let facade3 = sync_genesis_wallet(
        &indexer_http,
        &sender,
        &dust_sk,
        &zswap_keys,
        params.dust,
        block_ts3,
    )
    .await;
    let ttl3 = block_ts3 + Duration::from_secs(3_600);
    let fee_balancing3 =
        FeeBalancingConfig::new(facade3.dust.clone(), dust_sk.clone(), block_ts3, ttl3);

    eprintln!(
        "[7/9] submitting incrementBy(amount=5) — call 2 (initial_private_state={observed_into_call2})"
    );
    let call2 = deployed
        .call_tx
        .call(
            &mut rng,
            &increment_by_circuit_id(),
            IncrementByArgs { amount: 5 }.to_aligned_values(),
            CallOptions::<u64> {
                current_time: block_ts3,
                network_id: "undeployed".to_owned(),
                fee_balancing: Some(fee_balancing3),
                initial_private_state: Some(observed_into_call2),
                serialize_next_private_state: Some(registry_serializer()),
                additional_coin_enc_public_key_mappings: None,
            },
        )
        .await
        .expect("call_tx.call incrementBy(5)");
    assert_eq!(call2.finalized.status, TxStatus::SucceedEntirely);
    assert_eq!(
        call2.result.private.next_private_state, 2,
        "witness rotation must produce 2 from input 1"
    );
    // The witness's circuit-result return value is the OBSERVED value
    // (i.e. the input private state). Round-trip via serde.
    let observed_from_witness = call2.result.private.result.as_u64().unwrap();
    assert_eq!(
        observed_from_witness, 1,
        "witness must have observed the persisted-after-call-1 value"
    );

    let post2 = private_state
        .get(&psi)
        .await
        .expect("provider get after call 2")
        .expect("serializer must have persisted next_private_state");
    assert_eq!(
        decode_state(&post2),
        2,
        "call 2's serializer must have rotated the provider to 2"
    );
    eprintln!(
        "[8/9] call 2 landed; provider now stores private state = {}",
        decode_state(&post2)
    );

    // -----------------------------------------------------------------
    // On-chain check: the `round` ledger field has advanced. We don't
    // decode the cell value (would need a VM fold helper); instead we
    // rely on the call's post-state differing from the deploy's
    // initial state — same pattern as the counter live test.
    // -----------------------------------------------------------------
    let post_state = providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-call state")
        .expect("contract state present");
    let mut deploy_bytes = Vec::new();
    let mut post_bytes = Vec::new();
    midnight_serialize::tagged_serialize(
        &deployed.deploy_tx_data.public.initial_contract_state,
        &mut deploy_bytes,
    )
    .unwrap();
    midnight_serialize::tagged_serialize(&post_state, &mut post_bytes).unwrap();
    assert_ne!(
        deploy_bytes, post_bytes,
        "two incrementBy calls must advance the on-chain registry state"
    );
    eprintln!("[9/9] on-chain state advanced past deploy snapshot");
}

// =====================================================================
// Helpers
// =====================================================================

async fn refresh_block_ts(indexer_url: &str) -> Timestamp {
    let params = fetch_chain_parameters(indexer_url)
        .await
        .expect("fetch chain parameters");
    Timestamp::from_secs(params.chain_time_secs)
}

async fn sync_genesis_wallet(
    indexer_url: &str,
    sender: &FundedTestWallet,
    dust_sk: &midnight_ledger::dust::DustSecretKey,
    zswap_keys: &midnight_zswap::keys::SecretKeys,
    dust_params: midnight_ledger::dust::DustParameters,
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

/// Deploy with up to 4 retries on `InsufficientFunds(dust)` —
/// specialized to `RegistryExecutable` so we can rebuild the options
/// struct (which doesn't impl `Clone`) on each retry. Mirrors the
/// pattern in `maintenance_tx_reaches_in_block::Harness::deploy_counter_with_dust_retry`.
#[allow(clippy::too_many_arguments)]
async fn deploy_registry_with_dust_retry(
    rng: &mut StdRng,
    executable: Arc<RegistryExecutable>,
    providers: Arc<ContractProviders>,
    psi: PrivateStateId,
    initial_state: u64,
    initial_block_ts: Timestamp,
    initial_fee: FeeBalancingConfig,
    indexer_url: &str,
    sender: &FundedTestWallet,
    dust_sk: &midnight_ledger::dust::DustSecretKey,
    zswap_keys: &midnight_zswap::keys::SecretKeys,
    dust_params: midnight_ledger::dust::DustParameters,
) -> moonproof_runtime::deploy_contract::DeployedContract<RegistryExecutable> {
    const MAX_DEPLOY_ATTEMPTS: usize = 4;
    const DEPLOY_RETRY_DELAY_SECS: u64 = 30;

    let mut block_ts = initial_block_ts;
    let mut fee = initial_fee;
    for attempt in 1..=MAX_DEPLOY_ATTEMPTS {
        let opts = DeployContractOptions::<RegistryExecutable> {
            constructor_args: (),
            initial_private_state: initial_state,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: Some((psi.clone(), encode_state(initial_state))),
            fee_balancing: Some(fee.clone()),
        };
        match deploy_contract(rng, executable.clone(), providers.clone(), opts).await {
            Ok(d) => return d,
            Err(ContractRuntimeError::Wallet(
                moonproof_wallet::WalletError::InsufficientFunds { token },
            )) if token == "dust" => {
                if attempt == MAX_DEPLOY_ATTEMPTS {
                    panic!(
                        "deploy_contract: InsufficientFunds(dust) persisted across \
                         {MAX_DEPLOY_ATTEMPTS} attempts"
                    );
                }
                eprintln!(
                    "WARN: deploy attempt {attempt}/{MAX_DEPLOY_ATTEMPTS} hit \
                     InsufficientFunds(dust); waiting {DEPLOY_RETRY_DELAY_SECS}s and re-syncing"
                );
                tokio::time::sleep(StdDuration::from_secs(DEPLOY_RETRY_DELAY_SECS)).await;
                block_ts = refresh_block_ts(indexer_url).await;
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
                fee = FeeBalancingConfig::new(facade.dust.clone(), dust_sk.clone(), block_ts, ttl);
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
