//! Live-harness integration tests for call transactions that carry more
//! than one contract call or an unshielded payout:
//!
//! - two `increment` calls to the counter inside one scoped transaction
//!   land as one transaction, the second call running against the state
//!   the first leaves;
//! - `payout` on the `unshielded_payout` fixture mints unshielded tokens
//!   straight to the genesis wallet, which only lands if the intent
//!   carries the user output the circuit claims.
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev`. The
//! harness's dust is shared with any other client, so a submission that
//! loses its dust to one is retried against a fresh sync.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_contracts::contract::{deploy_contract, Contract, DeployOptions};
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider, PublicDataProvider, ZkConfigProvider,
};
use moonproof_contracts::transaction::{
    with_contract_scoped_transaction, ScopedTransactionOptions,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey, VerifierKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use moonproof_test_fixtures::{require_local_dev, LocalDevEndpoints};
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
const ATTEMPTS: usize = 4;

fn fixture_root(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

/// The genesis wallet's fee config, folded from the indexer's current
/// unshielded and dust state.
async fn sync_fees(
    indexer_http: &str,
) -> std::result::Result<(Wallet, Timestamp, FeeBalancingConfig), String> {
    let sender =
        Wallet::genesis(NetworkId::Undeployed).map_err(|e| format!("derive genesis: {e}"))?;
    let params = fetch_chain_parameters(indexer_http)
        .await
        .map_err(|e| format!("fetch chain parameters: {e}"))?;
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
    let ticks = drain_unshielded(indexer_http, &sender.bech32_address).await?;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), ticks)
        .map_err(|e| format!("fold unshielded: {e}"))?;
    let dust_blobs = drain_dust(indexer_http).await?;
    if dust_blobs.is_empty() {
        return Err("dust subscription returned zero events".to_owned());
    }
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)
        .map_err(|e| format!("fold dust: {e}"))?;
    let fee = FeeBalancingConfig::new(
        facade.dust.clone(),
        dust_sk,
        block_ts,
        block_ts + Duration::from_secs(3_600),
        params.ledger_parameters.clone(),
    );
    Ok((sender, block_ts, fee))
}

async fn fresh_fees(indexer_http: &str) -> (Wallet, Timestamp, FeeBalancingConfig) {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match sync_fees(indexer_http).await {
            Ok(v) => return v,
            Err(e) if attempt < 6 => {
                eprintln!("WARN: fee sync attempt {attempt}/6 not ready ({e}); retry in 10s");
                tokio::time::sleep(StdDuration::from_secs(10)).await;
            }
            Err(e) => panic!("fee sync never ready: {e}"),
        }
    }
}

async fn providers(
    endpoints: &LocalDevEndpoints,
    zk_root: PathBuf,
) -> (Arc<ErasedProviders>, Arc<FileSystemZkConfigProvider>) {
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(zk_root));
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (MIDNIGHT_PP)"));
    let node_client = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(
            Url::parse(&endpoints.node_ws_url()).expect("valid ws url"),
        ))
        .await
        .expect("connect to local harness node"),
    );
    let providers = ErasedProviders::builder()
        .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
        .public_data(Arc::new(
            IndexerPublicDataProvider::new(&endpoints.indexer_graphql_url())
                .expect("public data provider"),
        ))
        .zk_config(zk_config.clone())
        .proof(Arc::new(
            InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
                .with_zk_config(zk_config.clone()),
        ))
        .wallet(Arc::new(FacadeWalletProvider::new(
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
        )))
        .midnight(Arc::new(NodeClientMidnightProvider::new(node_client)))
        .build();
    (Arc::new(providers), zk_config)
}

async fn executable_with_keys(
    zk_config: &FileSystemZkConfigProvider,
    ir: PathBuf,
) -> Arc<IrExecutable<NoWitnesses>> {
    let base = IrExecutable::from_path(ir, Arc::new(NoWitnesses)).expect("runtime IR loads");
    let mut keys: std::collections::HashMap<String, VerifierKey> = std::collections::HashMap::new();
    for id in base.provable_circuit_ids() {
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .unwrap_or_else(|e| panic!("verifier key for {}: {e}", id.as_str()));
        keys.insert(id.as_str().to_owned(), vk);
    }
    Arc::new(base.with_verifier_keys(keys))
}

/// Deploy `executable`, retrying against a fresh dust sync.
async fn deploy(
    indexer_http: &str,
    rng: &mut StdRng,
    executable: Arc<IrExecutable<NoWitnesses>>,
    providers: Arc<ErasedProviders>,
) -> Contract<NoWitnesses> {
    let mut last = None;
    for attempt in 1..=ATTEMPTS {
        let (_, block_ts, fee) = Box::pin(fresh_fees(indexer_http)).await;
        let options = DeployOptions {
            constructor_args: Value::Null,
            initial_private_state: Value::Null,
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: Some(fee),
            register_circuits: None,
        };
        match Box::pin(deploy_contract(
            rng,
            executable.clone(),
            providers.clone(),
            options,
        ))
        .await
        {
            Ok(contract) => return contract,
            Err(e) => {
                eprintln!("WARN: deploy attempt {attempt}/{ATTEMPTS} failed: {e}; retrying");
                last = Some(e);
                tokio::time::sleep(StdDuration::from_secs(6)).await;
            }
        }
    }
    panic!("deploy never landed: {last:?}");
}

fn call_options(block_ts: Timestamp, fee: FeeBalancingConfig) -> CallOptions {
    CallOptions {
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        fee_balancing: Some(fee),
        initial_private_state: Some(Value::Null),
        ..CallOptions::default()
    }
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn two_calls_in_one_scoped_transaction_land_together() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let indexer_http = endpoints.indexer_graphql_url();
    let (providers, zk_config) = providers(&endpoints, fixture_root("counter")).await;
    let executable =
        executable_with_keys(&zk_config, fixture_root("counter").join("runtime-ir.cbor")).await;

    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[scoped] rng seed {seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let counter = Box::pin(deploy(
        &indexer_http,
        &mut rng,
        executable,
        providers.clone(),
    ))
    .await;
    let address = *counter.contract_address();
    eprintln!(
        "[scoped] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&address)
    );

    let mut last = None;
    for attempt in 1..=ATTEMPTS {
        let (_, block_ts, fee) = Box::pin(fresh_fees(&indexer_http)).await;
        let second_next_state = std::sync::Mutex::new(None);
        let result = Box::pin(with_contract_scoped_transaction(
            providers.clone(),
            |ctx| {
                let rng = &mut rng;
                let counter = &counter;
                let second_next_state = &second_next_state;
                let fee = fee.clone();
                async move {
                    counter
                        .calls()
                        .call_with_optional_scope(
                            rng,
                            "increment",
                            Value::Null,
                            call_options(block_ts, fee.clone()),
                            Some(&ctx),
                        )
                        .await?;
                    let second = counter
                        .calls()
                        .call_with_optional_scope(
                            rng,
                            "increment",
                            Value::Null,
                            call_options(block_ts, fee),
                            Some(&ctx),
                        )
                        .await?;
                    assert!(
                        second.finalized.is_none(),
                        "a scoped call defers submission"
                    );
                    *second_next_state.lock().unwrap() =
                        Some(second.unsubmitted.result.public.next_contract_state.data);
                    Ok(())
                }
            },
            ScopedTransactionOptions {
                scope_name: Some("two increments".to_owned()),
                ..ScopedTransactionOptions::default()
            },
        ))
        .await;
        match result {
            Ok(finalized) => {
                assert_eq!(finalized.finalized.status, TxStatus::SucceedEntirely);
                eprintln!(
                    "[scoped] both increments landed in tx {} (block {})",
                    finalized.finalized.tx_id, finalized.finalized.block_height
                );
                let on_chain = providers
                    .public_data
                    .query_contract_state(&address, None)
                    .await
                    .expect("query contract state")
                    .expect("contract state present");
                let expected = second_next_state
                    .lock()
                    .unwrap()
                    .take()
                    .expect("the second call ran");
                assert_eq!(
                    on_chain.data, expected,
                    "the chain holds the state the second increment, run against the first's, left"
                );
                return;
            }
            Err(e) => {
                eprintln!("WARN: scoped attempt {attempt}/{ATTEMPTS} failed: {e}; retrying");
                last = Some(e);
                tokio::time::sleep(StdDuration::from_secs(6)).await;
            }
        }
    }
    panic!("the scoped transaction never landed: {last:?}");
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn a_payout_to_a_user_lands_with_its_unshielded_output() {
    if !moonproof_ledger::HAS_ZKIR_V3 {
        return;
    }
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let indexer_http = endpoints.indexer_graphql_url();
    let root = fixture_root("unshielded_payout");
    let (providers, zk_config) = providers(&endpoints, root.clone()).await;
    let executable = executable_with_keys(&zk_config, root.join("runtime-ir.cbor")).await;

    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[payout] rng seed {seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let contract = Box::pin(deploy(
        &indexer_http,
        &mut rng,
        executable,
        providers.clone(),
    ))
    .await;
    let address = *contract.contract_address();

    let domain_sep: [u8; 32] = rng.r#gen();
    let amount: u64 = 4_321;
    let token = address.custom_unshielded_token_type(HashOutput(domain_sep));
    let mut last = None;
    for attempt in 1..=ATTEMPTS {
        let (sender, block_ts, fee) = Box::pin(fresh_fees(&indexer_http)).await;
        let recipient = sender.owner_bytes();
        let args = Value::Object(BTreeMap::from([
            ("domainSep".to_owned(), Value::Bytes(domain_sep.to_vec())),
            ("amount".to_owned(), Value::Int(i128::from(amount))),
            (
                "recipient".to_owned(),
                Value::Object(BTreeMap::from([(
                    "bytes".to_owned(),
                    Value::Bytes(recipient.to_vec()),
                )])),
            ),
        ]));
        match Box::pin(contract.calls().call(
            &mut rng,
            CircuitId::new("payout"),
            args,
            call_options(block_ts, fee),
        ))
        .await
        {
            Ok(result) => {
                assert_eq!(result.finalized.status, TxStatus::SucceedEntirely);
                eprintln!(
                    "[payout] payout landed in tx {} (block {}); unshielded created {:?}",
                    result.finalized.tx_id,
                    result.finalized.block_height,
                    result.finalized.unshielded.created
                );
                assert!(
                    result.finalized.unshielded.created.iter().any(|utxo| {
                        utxo.owner.0 .0 == recipient
                            && utxo.token_type == token.0 .0
                            && utxo.value == u128::from(amount)
                    }),
                    "the recipient holds a {amount} UTXO of the minted token"
                );
                return;
            }
            Err(e) => {
                eprintln!("WARN: payout attempt {attempt}/{ATTEMPTS} failed: {e}; retrying");
                last = Some(e);
                tokio::time::sleep(StdDuration::from_secs(6)).await;
            }
        }
    }
    panic!("the payout never landed: {last:?}");
}

async fn drain_unshielded(
    indexer_url: &str,
    bech32_address: &str,
) -> std::result::Result<Vec<UnshieldedTxRaw>, String> {
    let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, None)
        .await
        .map_err(|e| format!("open unshieldedTransactions subscription: {e}"))?;
    let mut collected = Vec::new();
    let mut last_applied: i64 = 0;
    let mut highest_seen: i64 = 0;
    let deadline =
        tokio::time::Instant::now() + StdDuration::from_secs(UNSHIELDED_SYNC_TIMEOUT_SECS);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(e))) => return Err(format!("unshieldedTransactions error: {e}")),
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
    Ok(collected)
}

async fn drain_dust(indexer_url: &str) -> std::result::Result<Vec<String>, String> {
    let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
        .await
        .map_err(|e| format!("open dustLedgerEvents subscription: {e}"))?;
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
    let mut max_id: i64 = -1;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(e))) => return Err(format!("dust event stream error: {e}")),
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
    Ok(out)
}
