//! Live-harness integration tests for the three maintenance entry
//! points:
//!
//! - `submit_insert_verifier_key_tx`
//! - `submit_remove_verifier_key_tx`
//! - `submit_replace_authority_tx`
//!
//! Each sub-test deploys the counter contract, submits a maintenance
//! tx, and asserts `InBlock` + the on-chain post-state reflects the
//! change.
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

use moonproof_contracts::contract::{deploy_contract, Contract, DeployOptions};
use moonproof_contracts::error::ContractRuntimeError;
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider, ZkConfigProvider,
};
use moonproof_contracts::submit_insert_vk_tx::{
    submit_insert_verifier_key_tx, SubmitInsertVerifierKeyTxOptions,
};
use moonproof_contracts::submit_remove_vk_tx::{
    submit_remove_verifier_key_tx, SubmitRemoveVerifierKeyTxOptions,
};
use moonproof_contracts::submit_replace_authority_tx::{
    submit_replace_authority_tx, SubmitReplaceAuthorityTxOptions,
};
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_test_fixtures::{require_local_dev, LocalDevEndpoints};
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, UnshieldedState, Wallet,
};
use rand::RngCore;
use url::Url;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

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

struct Harness {
    providers: Arc<ErasedProviders>,
    zk_config: Arc<FileSystemZkConfigProvider>,
    facade: FacadeState,
    block_ts: Timestamp,
    fee_balancing: FeeBalancingConfig,
    indexer_http: String,
    sender: Wallet,
    seed: u64,
}

impl Harness {
    async fn build(endpoints: &LocalDevEndpoints) -> Self {
        const MAX_DUST_SYNC_ATTEMPTS: usize = 6;
        const DUST_RETRY_DELAY_SECS: u64 = 10;
        for attempt in 1..=MAX_DUST_SYNC_ATTEMPTS {
            match Self::try_build(endpoints).await {
                Ok(harness) => return harness,
                Err(reason) => {
                    eprintln!(
                        "WARN: harness build attempt {attempt}/{MAX_DUST_SYNC_ATTEMPTS} \
                         not ready ({reason}); retrying after {DUST_RETRY_DELAY_SECS}s"
                    );
                    tokio::time::sleep(StdDuration::from_secs(DUST_RETRY_DELAY_SECS)).await;
                }
            }
        }
        panic!(
            "Harness::build never observed any dust events for the genesis wallet \
             across {MAX_DUST_SYNC_ATTEMPTS} retries"
        );
    }

    async fn try_build(endpoints: &LocalDevEndpoints) -> std::result::Result<Self, &'static str> {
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
        let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
        let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
            .expect("fold unshielded ticks");
        let dust_blobs = drain_dust(&indexer_http).await;
        if dust_blobs.is_empty() {
            return Err("dust subscription returned zero events");
        }
        let (facade, _) =
            fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");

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

        let ttl = block_ts + Duration::from_secs(3_600);
        let fee_balancing = FeeBalancingConfig::new(
            facade.dust.clone(),
            dust_sk,
            block_ts,
            ttl,
            params.ledger_parameters.clone(),
        );

        let seed: u64 = rand::thread_rng().r#gen();
        Ok(Self {
            providers,
            zk_config,
            facade,
            block_ts,
            fee_balancing,
            indexer_http,
            sender,
            seed,
        })
    }

    async fn refresh_fee_balancing(&mut self) {
        let params = match fetch_chain_parameters(&self.indexer_http).await {
            Ok(p) => p,
            Err(e) => {
                eprintln!(
                    "WARN: fetch_chain_parameters failed during refresh: {e}; reusing prior fee_balancing config"
                );
                return;
            }
        };
        let block_ts = Timestamp::from_secs(params.chain_time_secs);
        let dust_sk = self.sender.dust_secret_key();
        let zswap_keys = self.sender.zswap_secret_keys();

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

        let unshielded_ticks = match try_drain_unshielded(
            &self.indexer_http,
            &self.sender.bech32_address,
        )
        .await
        {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                        "WARN: drain_unshielded failed during refresh ({e}); keeping prior fee_balancing"
                    );
                return;
            }
        };
        let facade =
            match fold_unshielded_ticks(facade, self.sender.owner_bytes(), unshielded_ticks) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!(
                        "WARN: fold_unshielded_ticks failed: {e}; keeping prior fee_balancing"
                    );
                    return;
                }
            };
        let dust_blobs = drain_dust(&self.indexer_http).await;
        let (facade, _) = match fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("WARN: fold_dust_events failed: {e}; keeping prior fee_balancing");
                return;
            }
        };
        self.facade = facade;
        self.block_ts = block_ts;
        let ttl = self.block_ts + Duration::from_secs(3_600);
        self.fee_balancing = FeeBalancingConfig::new(
            self.facade.dust.clone(),
            dust_sk,
            self.block_ts,
            ttl,
            params.ledger_parameters.clone(),
        );
    }

    fn rng(&self) -> StdRng {
        StdRng::seed_from_u64(self.seed)
    }

    async fn deploy_counter_with_dust_retry<R: Rng + rand::CryptoRng>(
        &mut self,
        rng: &mut R,
        counter: Arc<IrExecutable<NoWitnesses>>,
    ) -> Contract<NoWitnesses> {
        const MAX_DEPLOY_ATTEMPTS: usize = 4;
        const DEPLOY_RETRY_DELAY_SECS: u64 = 30;
        for attempt in 1..=MAX_DEPLOY_ATTEMPTS {
            let opts = DeployOptions {
                constructor_args: Value::Null,
                initial_private_state: Value::Null,
                signing_key: None,
                additional_coin_enc_public_key_mappings: None,
                current_time: self.block_ts,
                network_id: "undeployed".to_owned(),
                persistent_state: None,
                fee_balancing: Some(self.fee_balancing.clone()),
                register_circuits: None,
            };
            match Box::pin(deploy_contract(
                rng,
                counter.clone(),
                self.providers.clone(),
                opts,
            ))
            .await
            {
                Ok(d) => return d,
                Err(ContractRuntimeError::Wallet(
                    moonproof_wallet::WalletError::InsufficientFunds { token },
                )) if token == "dust" => {
                    assert!(
                        attempt != MAX_DEPLOY_ATTEMPTS,
                        "deploy_contract: InsufficientFunds(dust) persisted across \
                         {MAX_DEPLOY_ATTEMPTS} attempts"
                    );
                    eprintln!(
                        "WARN: deploy attempt {attempt}/{MAX_DEPLOY_ATTEMPTS} hit \
                         InsufficientFunds(dust); waiting {DEPLOY_RETRY_DELAY_SECS}s"
                    );
                    tokio::time::sleep(StdDuration::from_secs(DEPLOY_RETRY_DELAY_SECS)).await;
                    self.refresh_fee_balancing().await;
                }
                Err(other) => panic!("deploy_contract: {other:?}"),
            }
        }
        unreachable!()
    }
}

fn build_counter_executable(
    vk: moonproof_runtime::types::VerifierKey,
) -> Arc<IrExecutable<NoWitnesses>> {
    Arc::new(
        IrExecutable::from_path(counter_ir_path(), Arc::new(NoWitnesses))
            .expect("counter runtime-ir.cbor loads")
            .with_verifier_key("increment", vk),
    )
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn insert_verifier_key_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    let counter_vk = harness
        .zk_config
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter verifier key");
    let counter = build_counter_executable(counter_vk.clone());

    eprintln!(
        "[insert_vk/1/4] deploying counter (rng seed {:#x})",
        harness.seed
    );
    let deployed =
        Box::pin(harness.deploy_counter_with_dust_retry(&mut rng, counter.clone())).await;
    let contract_address = *deployed.contract_address();
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );

    harness.refresh_fee_balancing().await;

    eprintln!("[insert_vk/3/4] submitting insert-vk for circuit 'extra'");
    let finalized = submit_insert_verifier_key_tx(
        &mut rng,
        &harness.providers,
        SubmitInsertVerifierKeyTxOptions {
            contract_address,
            circuit_id: CircuitId::new("extra"),
            new_vk: counter_vk,
            current_time: harness.block_ts,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(harness.fee_balancing.clone()),
        },
    )
    .await
    .expect("submit_insert_verifier_key_tx");
    assert_eq!(finalized.status, TxStatus::SucceedEntirely);

    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-insert state")
        .expect("contract state present");
    let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf = b"extra"[..].into();
    let op = post_state
        .operations
        .get(&entry)
        .expect("'extra' op must be installed after insert-vk");
    assert!(op.latest().is_some());
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn remove_verifier_key_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    let counter_vk = harness
        .zk_config
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter verifier key");
    let counter = build_counter_executable(counter_vk);

    let deployed =
        Box::pin(harness.deploy_counter_with_dust_retry(&mut rng, counter.clone())).await;
    let contract_address = *deployed.contract_address();
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );

    harness.refresh_fee_balancing().await;

    let finalized = submit_remove_verifier_key_tx(
        &mut rng,
        &harness.providers,
        SubmitRemoveVerifierKeyTxOptions {
            contract_address,
            circuit_id: CircuitId::new("increment"),
            current_time: harness.block_ts,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(harness.fee_balancing.clone()),
        },
    )
    .await
    .expect("submit_remove_verifier_key_tx");
    assert_eq!(finalized.status, TxStatus::SucceedEntirely);

    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-remove state")
        .expect("contract state present");
    let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf = b"increment"[..].into();
    if let Some(op) = post_state.operations.get(&entry) {
        assert!(op.latest().is_none());
    }
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn replace_authority_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    let counter_vk = harness
        .zk_config
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter verifier key");
    let counter = build_counter_executable(counter_vk);

    let deployed =
        Box::pin(harness.deploy_counter_with_dust_retry(&mut rng, counter.clone())).await;
    let contract_address = *deployed.contract_address();
    let original_authority =
        moonproof_ledger::signatures::maintenance_verifying_key(deployed.signing_key());
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely
    );

    harness.refresh_fee_balancing().await;
    let mut fresh_rng = rand::thread_rng();
    let mut new_sk_bytes = [0u8; 32];
    fresh_rng.fill_bytes(&mut new_sk_bytes);
    let new_sk =
        moonproof_ledger::signatures::schnorr_signing_key(&new_sk_bytes).expect("32 bytes parse");
    let new_vk = moonproof_ledger::signatures::maintenance_verifying_key(&new_sk);
    assert_ne!(new_vk, original_authority);

    let finalized = submit_replace_authority_tx(
        &mut rng,
        &harness.providers,
        SubmitReplaceAuthorityTxOptions {
            contract_address,
            new_authority: new_sk,
            current_time: harness.block_ts,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(harness.fee_balancing.clone()),
        },
    )
    .await
    .expect("submit_replace_authority_tx");
    assert_eq!(finalized.status, TxStatus::SucceedEntirely);

    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-replace state")
        .expect("contract state present");
    assert_eq!(post_state.maintenance_authority.committee.len(), 1);
    let new_committee_vk = &post_state.maintenance_authority.committee[0];
    assert_eq!(*new_committee_vk, new_vk);
    assert_ne!(*new_committee_vk, original_authority);
}

async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Vec<UnshieldedTxRaw> {
    try_drain_unshielded(indexer_url, bech32_address)
        .await
        .expect("open unshieldedTransactions subscription")
}

async fn try_drain_unshielded(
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
            Ok(Some(Err(e))) => {
                return Err(format!("unshieldedTransactions error: {e}"));
            }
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
