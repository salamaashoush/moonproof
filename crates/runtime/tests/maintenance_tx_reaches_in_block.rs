//! Live-harness integration tests for the three maintenance entry
//! points exposed by `moonproof_runtime`:
//!
//! - `submit_insert_verifier_key_tx`
//! - `submit_remove_verifier_key_tx`
//! - `submit_replace_authority_tx`
//!
//! Each sub-test deploys the counter contract, submits a maintenance
//! tx, asserts InBlock + the on-chain post-state reflects the change.
//! All three use real fee balancing (FeeBalancingConfig populated from
//! a synced facade DustState).
//!
//! Gated behind `#[ignore]` + `#[serial(harness)]` + `require_local_dev`;
//! runs under `cargo test -- --ignored`. Serialised against other
//! live-harness tests (the genesis wallet is shared).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::deploy_contract::{
    deploy_contract, DeployContractOptions, DeployedContract,
};
use moonproof_runtime::error::ContractRuntimeError;
use moonproof_runtime::executables::{increment_circuit_id, CounterExecutable};
use moonproof_runtime::fee_balancing::FeeBalancingConfig;
use moonproof_runtime::providers::{
    ContractProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, IndexerPublicDataProvider, MoonproofProofProvider,
    NodeClientMidnightProvider, ZkConfigProvider,
};
use moonproof_runtime::submit_insert_vk_tx::{
    submit_insert_verifier_key_tx, SubmitInsertVerifierKeyTxOptions,
};
use moonproof_runtime::submit_remove_vk_tx::{
    submit_remove_verifier_key_tx, SubmitRemoveVerifierKeyTxOptions,
};
use moonproof_runtime::submit_replace_authority_tx::{
    submit_replace_authority_tx, SubmitReplaceAuthorityTxOptions,
};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey, TxStatus};
use moonproof_test_fixtures::{require_local_dev, LocalDevEndpoints};
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, FundedTestWallet, UnshieldedState,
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

/// Live-harness scaffolding shared across every sub-test. Returns the
/// providers bundle, fresh facade state, and a ready-to-go
/// FeeBalancingConfig.
struct Harness {
    providers: Arc<ContractProviders>,
    zk_config: Arc<FileSystemZkConfigProvider>,
    facade: FacadeState,
    block_ts: Timestamp,
    fee_balancing: FeeBalancingConfig,
    indexer_http: String,
    sender: FundedTestWallet,
    seed: u64,
}

impl Harness {
    /// Initial harness build — syncs the genesis wallet and prepares
    /// providers + fee-balancing. The dust subscription on a freshly
    /// reset harness can return zero events for several seconds while
    /// the indexer's wallet-relevance scan warms up; we retry up to
    /// `MAX_DUST_SYNC_ATTEMPTS` times with a short delay between each
    /// attempt so the first sub-test of a fresh-harness run isn't
    /// fragile.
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
             across {MAX_DUST_SYNC_ATTEMPTS} retries — harness wallet-indexer is wedged"
        );
    }

    async fn try_build(endpoints: &LocalDevEndpoints) -> std::result::Result<Self, &'static str> {
        let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
            .expect("derive genesis wallet from hex seed");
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

        let ttl = block_ts + Duration::from_secs(3_600);
        let fee_balancing = FeeBalancingConfig::new(facade.dust.clone(), dust_sk, block_ts, ttl);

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

    /// Re-fold the genesis wallet's dust state from a fresh sync. Used
    /// after each tx that spent dust so the next tx's balancer config
    /// has up-to-date qualified UTXOs.
    ///
    /// The wallet-indexer's `unshieldedTransactions` subscription is
    /// known to return 5xx errors during pool-timeout windows on a
    /// freshly-reset harness — see `docs/VISION.md`. We log and reuse
    /// the previous balancing config rather than failing the test:
    /// the dust-balancer tolerates slightly-stale state because
    /// `apply_fee_balancing` selects a fresh QualifiedUtxo at sign
    /// time anyway. If the *next* tx then runs out of qualified
    /// inputs, that's a real failure and surfaces as a balancing
    /// error.
    async fn refresh_fee_balancing(&mut self) {
        let params = match fetch_chain_parameters(&self.indexer_http).await {
            Ok(p) => p,
            Err(e) => {
                eprintln!(
                    "WARN: fetch_chain_parameters failed during refresh: {e}; \
                     reusing prior fee_balancing config"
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
            DustState::init_empty(params.dust, &dust_sk, NetworkId::Undeployed),
            NetworkId::Undeployed,
        );

        let unshielded_ticks =
            match try_drain_unshielded(&self.indexer_http, &self.sender.bech32_address).await {
                Ok(t) => t,
                Err(e) => {
                    eprintln!(
                        "WARN: drain_unshielded failed during refresh ({e}) — likely \
                     wallet-indexer pool timeout; keeping prior fee_balancing"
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
        self.fee_balancing =
            FeeBalancingConfig::new(self.facade.dust.clone(), dust_sk, self.block_ts, ttl);
    }

    fn rng(&self) -> StdRng {
        StdRng::seed_from_u64(self.seed)
    }

    /// Deploy with up to `MAX_DEPLOY_ATTEMPTS` retries on
    /// `InsufficientFunds(dust)`. The genesis wallet's qualified dust
    /// matures over time after a fresh harness reset; the first
    /// deploy of a fresh-harness run is the most likely to hit the
    /// race. The wallet-indexer caveat allows us to wait + retry.
    async fn deploy_counter_with_dust_retry<R: Rng + rand::CryptoRng>(
        &mut self,
        rng: &mut R,
        counter: Arc<CounterExecutable>,
    ) -> DeployedContract<CounterExecutable> {
        const MAX_DEPLOY_ATTEMPTS: usize = 4;
        const DEPLOY_RETRY_DELAY_SECS: u64 = 30;
        for attempt in 1..=MAX_DEPLOY_ATTEMPTS {
            let opts = DeployContractOptions::<CounterExecutable> {
                constructor_args: (),
                initial_private_state: (),
                signing_key: None,
                additional_coin_enc_public_key_mappings: None,
                current_time: self.block_ts,
                network_id: "undeployed".to_owned(),
                persistent_state: None,
                fee_balancing: Some(self.fee_balancing.clone()),
            };
            match deploy_contract(rng, counter.clone(), self.providers.clone(), opts).await {
                Ok(d) => return d,
                Err(ContractRuntimeError::Wallet(
                    moonproof_wallet::WalletError::InsufficientFunds { token },
                )) if token == "dust" => {
                    if attempt == MAX_DEPLOY_ATTEMPTS {
                        panic!(
                            "deploy_contract: InsufficientFunds(dust) persisted across \
                             {MAX_DEPLOY_ATTEMPTS} attempts — harness wallet-indexer is \
                             not surfacing qualified UTXOs"
                        );
                    }
                    eprintln!(
                        "WARN: deploy attempt {attempt}/{MAX_DEPLOY_ATTEMPTS} hit \
                         InsufficientFunds(dust); waiting {DEPLOY_RETRY_DELAY_SECS}s \
                         for genesis dust to mature, then re-syncing"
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

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn insert_verifier_key_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    // Deploy the counter, then install a *new* circuit named "extra"
    // via insert-verifier-key. We re-use the existing increment
    // verifier key as the payload so the load-bearing cryptography
    // works; the contract code never invokes "extra", but the VK
    // installation is the only thing this sub-test verifies.
    let counter_vk = harness
        .zk_config
        .get_verifier_key(&increment_circuit_id())
        .await
        .expect("counter verifier key");
    let counter = Arc::new(CounterExecutable::with_verifier_key(counter_vk.clone()));

    eprintln!(
        "[insert_vk/1/4] deploying counter (rng seed {:#x})",
        harness.seed
    );
    let deployed = harness
        .deploy_counter_with_dust_retry(&mut rng, counter.clone())
        .await;
    let contract_address = deployed.deploy_tx_data.public.contract_address;
    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    );
    eprintln!(
        "[insert_vk/2/4] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    // Refresh fee-balancing for the maintenance tx — deploy spent dust.
    // IMPORTANT: continue using the SAME rng (not reseeded). Reseeding
    // to the harness seed produces the same byte stream the deploy
    // already consumed, which trips up signature randomness and (when
    // generating a new signing key) collides with the deploy authority.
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
    assert_eq!(
        finalized.status,
        TxStatus::SucceedEntirely,
        "insert-vk maintenance tx must succeed entirely — status: {:?}",
        finalized.status
    );

    // Post-state: the contract's operations map now has 'extra' with
    // a non-None VK.
    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-insert state")
        .expect("contract state present");
    let entry: midnight_onchain_runtime::state::EntryPointBuf = b"extra"[..].into();
    let op = post_state
        .operations
        .get(&entry)
        .expect("'extra' op must be installed after insert-vk");
    assert!(
        op.latest().is_some(),
        "'extra' op must carry the inserted verifier key"
    );
    eprintln!("[insert_vk/4/4] on-chain state shows 'extra' op with VK installed");
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn remove_verifier_key_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    let counter_vk = harness
        .zk_config
        .get_verifier_key(&increment_circuit_id())
        .await
        .expect("counter verifier key");
    let counter = Arc::new(CounterExecutable::with_verifier_key(counter_vk));

    eprintln!(
        "[remove_vk/1/4] deploying counter (rng seed {:#x})",
        harness.seed
    );
    let deployed = harness
        .deploy_counter_with_dust_retry(&mut rng, counter.clone())
        .await;
    let contract_address = deployed.deploy_tx_data.public.contract_address;
    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    );
    eprintln!(
        "[remove_vk/2/4] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    // Reuse the same rng across deploy + maintenance — see insert-vk
    // sub-test for why reseeding from the harness seed is wrong.
    harness.refresh_fee_balancing().await;

    eprintln!("[remove_vk/3/4] submitting remove-vk for circuit 'increment'");
    let finalized = submit_remove_verifier_key_tx(
        &mut rng,
        &harness.providers,
        SubmitRemoveVerifierKeyTxOptions {
            contract_address,
            circuit_id: increment_circuit_id(),
            current_time: harness.block_ts,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(harness.fee_balancing.clone()),
        },
    )
    .await
    .expect("submit_remove_verifier_key_tx");
    assert_eq!(
        finalized.status,
        TxStatus::SucceedEntirely,
        "remove-vk maintenance tx must succeed entirely — status: {:?}",
        finalized.status
    );

    // Post-state: 'increment' op may either be entirely gone or
    // present with a None VK depending on the ledger version. The
    // load-bearing assertion is that the verifier key is no longer
    // installed.
    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-remove state")
        .expect("contract state present");
    let entry: midnight_onchain_runtime::state::EntryPointBuf = b"increment"[..].into();
    if let Some(op) = post_state.operations.get(&entry) {
        assert!(
            op.latest().is_none(),
            "'increment' op must have its VK cleared after remove-vk"
        );
    }
    // op fully removed (i.e. None) is also acceptable — the
    // load-bearing claim is that the verifier key is no longer
    // installed.
    eprintln!("[remove_vk/4/4] on-chain state shows 'increment' VK cleared");
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn replace_authority_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let mut harness = Harness::build(&endpoints).await;
    let mut rng = harness.rng();

    let counter_vk = harness
        .zk_config
        .get_verifier_key(&increment_circuit_id())
        .await
        .expect("counter verifier key");
    let counter = Arc::new(CounterExecutable::with_verifier_key(counter_vk));

    eprintln!(
        "[replace_authority/1/4] deploying counter (rng seed {:#x})",
        harness.seed
    );
    let deployed = harness
        .deploy_counter_with_dust_retry(&mut rng, counter.clone())
        .await;
    let contract_address = deployed.deploy_tx_data.public.contract_address;
    let original_authority = deployed
        .deploy_tx_data
        .private
        .signing_key
        .clone()
        .verifying_key();
    assert_eq!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    );
    eprintln!(
        "[replace_authority/2/4] counter deployed at {}",
        moonproof_runtime::state::contract_address_to_hex(&contract_address)
    );

    harness.refresh_fee_balancing().await;
    // Reuse the same rng for tx randomness across deploy + replace.
    // Generate the *new* signing key from a fresh-entropy rng so it
    // doesn't collide with the byte stream the deploy already used.
    let mut fresh_rng = rand::thread_rng();
    let mut new_sk_bytes = [0u8; 32];
    fresh_rng.fill_bytes(&mut new_sk_bytes);
    let new_sk = SigningKey::from_bytes(&new_sk_bytes).expect("32 bytes parse");
    let new_vk = new_sk.verifying_key();
    assert_ne!(
        new_vk, original_authority,
        "fresh signing key must differ from the original deploy authority"
    );

    eprintln!("[replace_authority/3/4] submitting replace-authority tx");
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
    assert_eq!(
        finalized.status,
        TxStatus::SucceedEntirely,
        "replace-authority maintenance tx must succeed entirely — status: {:?}",
        finalized.status
    );

    // Post-state: committee replaced, counter incremented.
    let post_state = harness
        .providers
        .public_data
        .query_contract_state(&contract_address, None)
        .await
        .expect("query post-replace state")
        .expect("contract state present");
    assert_eq!(
        post_state.maintenance_authority.committee.len(),
        1,
        "single-signer authority maintained"
    );
    let new_committee_vk = &post_state.maintenance_authority.committee[0];
    assert_eq!(
        *new_committee_vk, new_vk,
        "post-state committee must contain the rotated verifying key"
    );
    assert_ne!(
        *new_committee_vk, original_authority,
        "committee must NOT still contain the original deploy authority"
    );
    eprintln!(
        "[replace_authority/4/4] on-chain committee rotated to new verifying key (counter={})",
        post_state.maintenance_authority.counter
    );
}

// =====================================================================
// Subscription drain helpers — copied from
// `contract_deploy_and_call_reaches_in_block.rs`. The repetition is
// tolerated because each integration-test binary owns its own driver
// loop; consolidating them into a shared helper crate is a follow-up
// once another live test needs the same pattern.
// =====================================================================

async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Vec<UnshieldedTxRaw> {
    try_drain_unshielded(indexer_url, bech32_address)
        .await
        .expect("open unshieldedTransactions subscription")
}

/// Same as [`drain_unshielded`] but returns the indexer error
/// instead of panicking. Used by the harness refresh path to
/// gracefully degrade when the wallet-indexer is in a pool-timeout
/// window on a freshly-reset harness.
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
            Err(_) => break,
            Ok(None) => break,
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
