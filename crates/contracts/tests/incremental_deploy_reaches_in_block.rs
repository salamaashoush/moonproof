//! Live-harness integration test for [`deploy_contract_incremental`].
//!
//! Deploys the merged `OwlID` predicate registry — a 13-circuit contract
//! whose full verifier-key set is split across a deploy + several
//! maintenance transactions by a deliberately small `max_tx_bytes`. The
//! contract is the counter-example to `OwlID`'s one-predicate-per-contract
//! layout, which exists only to keep each deploy under the per-tx byte
//! limit; the incremental deployer removes that constraint.
//!
//! Asserts the deploy reaches `InBlock`, the plan actually splits (≥1
//! maintenance pass), and every circuit is present on-chain afterwards.
//!
//! Gated `#[ignore]` + `#[serial(harness)]` + `require_local_dev`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use moonproof_contracts::error::{ContractRuntimeError, Result as ContractResult};
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, HasPublicData,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider, ZkConfigProvider,
};
use moonproof_contracts::{
    deploy_contract_incremental, DeployOptions, IncrementalDeployOptions, PassFee, PassFees,
    PlannedCircuit,
};
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue;
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, UnshieldedState, Wallet,
};
use url::Url;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

/// Small enough to force the 13-circuit registry across several
/// transactions, while staying well above the maintenance-tx overhead.
const TEST_MAX_TX_BYTES: usize = 12_000;

fn fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/predicate_registry");
    p
}

fn ir_path() -> PathBuf {
    fixture_root().join("runtime-ir.cbor")
}

/// The merged registry's `register_operations` — every exported,
/// provable circuit. Mirrors the IR; asserted against the IR at runtime.
const CIRCUITS: &[&str] = &[
    "attestAgeGte",
    "attestAgeRange",
    "attestEmailVerified",
    "attestKycGte",
    "attestUniquePersonhood",
    "attestResidencyIn",
    "attestNationalityIn",
    "isAttested",
    "pause",
    "unpause",
    "transferOwnership",
    "owner",
    "isPaused",
];

/// Build the `Either<Bytes<32>, ContractAddress>` constructor argument
/// (the contract owner), as the left variant carrying an account
/// identifier.
///
/// `OpenZeppelin` Ownable v0.3.0-alpha derives the owner's identity from
/// the `wit_OwnableSK` witness as `persistentHash(secretKey)` rather
/// than from a coin public key, so the left branch is a bare
/// `Bytes<32>` and not a `ZswapCoinPublicKey` struct. This suite never
/// calls an owner-gated circuit, so any 32 bytes serve.
fn owner_arg(account_id: [u8; 32]) -> RuntimeValue {
    let mut right = BTreeMap::new();
    right.insert("bytes".to_owned(), RuntimeValue::Bytes(vec![0u8; 32]));
    let mut either = BTreeMap::new();
    either.insert("is_left".to_owned(), RuntimeValue::Bool(true));
    either.insert("left".to_owned(), RuntimeValue::Bytes(account_id.to_vec()));
    either.insert("right".to_owned(), RuntimeValue::Object(right));
    RuntimeValue::Object(either)
}

/// Derive the genesis wallet and fold the current unshielded + dust
/// ledger state from the indexer into a balanced fee config.
async fn sync_genesis_fees(
    indexer_http: &str,
) -> std::result::Result<(Wallet, Timestamp, FeeBalancingConfig), String> {
    let sender =
        Wallet::genesis(NetworkId::Undeployed).map_err(|e| format!("derive genesis: {e}"))?;
    let params = fetch_chain_parameters(indexer_http)
        .await
        .map_err(|e| format!("fetch chain parameters: {e}"))?;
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
    let unshielded_ticks = try_drain_unshielded(indexer_http, &sender.bech32_address).await?;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .map_err(|e| format!("fold unshielded: {e}"))?;
    let dust_blobs = drain_dust(indexer_http).await;
    if dust_blobs.is_empty() {
        return Err("dust subscription returned zero events".to_owned());
    }
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)
        .map_err(|e| format!("fold dust: {e}"))?;

    let ttl = block_ts + Duration::from_secs(3_600);
    let fee = FeeBalancingConfig::new(
        facade.dust.clone(),
        dust_sk,
        block_ts,
        ttl,
        params.ledger_parameters.clone(),
    );
    Ok((sender, block_ts, fee))
}

/// Fee source for maintenance passes — re-derives + re-folds the genesis
/// wallet's dust on each call so successive passes don't double-spend.
struct GenesisPassFees {
    indexer_http: String,
}

#[moonproof_macros::async_trait]
impl PassFees for GenesisPassFees {
    async fn next_pass(&self) -> ContractResult<PassFee> {
        let (_, block_ts, fee) = sync_genesis_fees(&self.indexer_http).await.map_err(|e| {
            ContractRuntimeError::Provider {
                provider: "incremental-deploy-test",
                message: format!("re-sync for maintenance pass: {e}"),
            }
        })?;
        Ok(PassFee {
            fee_balancing: fee,
            current_time: block_ts,
        })
    }
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn incremental_deploy_lands_all_circuits_across_passes() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let indexer_http = endpoints.indexer_graphql_url();

    // Genesis wallet + initial fee config (retry until dust shows up).
    let (sender, block_ts, fee_balancing) = {
        let mut attempt = 0;
        loop {
            attempt += 1;
            match sync_genesis_fees(&indexer_http).await {
                Ok(v) => break v,
                Err(e) if attempt < 6 => {
                    eprintln!(
                        "WARN: genesis fee sync attempt {attempt}/6 not ready ({e}); retry in 10s"
                    );
                    tokio::time::sleep(StdDuration::from_secs(10)).await;
                }
                Err(e) => panic!("genesis fee sync never ready: {e}"),
            }
        }
    };
    let coin_pk = sender.zswap_secret_keys().coin_public_key().0 .0;

    // Providers — proof + zk-config point at the registry fixture.
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data =
        Arc::new(IndexerPublicDataProvider::new(&indexer_http).expect("public data provider"));
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(fixture_root()));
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

    // Executable + planned circuits — every circuit's verifier key.
    let base_exec = IrExecutable::from_path(ir_path(), Arc::new(NoWitnesses))
        .expect("predicate_registry runtime-ir.cbor loads");
    let ir_ops: Vec<String> = base_exec.ir().constructor.register_operations.clone();
    assert_eq!(
        ir_ops.len(),
        CIRCUITS.len(),
        "fixture circuit count drifted from the test's expectation"
    );

    let mut planned = Vec::new();
    let mut vk_map = std::collections::HashMap::new();
    for name in &ir_ops {
        let id = CircuitId::new(name.clone());
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .unwrap_or_else(|e| panic!("verifier key for {name}: {e}"));
        vk_map.insert(name.clone(), vk.clone());
        planned.push(PlannedCircuit { id, vk });
    }
    let executable = Arc::new(base_exec.with_verifier_keys(vk_map));

    let ledger_parameters = fee_balancing.ledger_parameters.clone();
    let deploy_opts = DeployOptions {
        constructor_args: owner_arg(coin_pk),
        initial_private_state: RuntimeValue::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
        register_circuits: None,
    };

    let pass_fees = GenesisPassFees {
        indexer_http: indexer_http.clone(),
    };
    let opts = IncrementalDeployOptions {
        deploy: deploy_opts,
        circuits: planned,
        max_tx_bytes: TEST_MAX_TX_BYTES,
        ledger_parameters,
        network_id: "undeployed".to_owned(),
        pass_fees: &pass_fees,
        sync_timeout: StdDuration::from_secs(180),
    };

    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[incremental] deploying 13-circuit registry, max_tx_bytes={TEST_MAX_TX_BYTES}, rng seed {seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);

    let outcome = Box::pin(deploy_contract_incremental(
        &mut rng,
        executable,
        providers.clone(),
        opts,
    ))
    .await
    .expect("incremental deploy");

    let address = *outcome.contract.contract_address();
    eprintln!(
        "[incremental] deployed at {} across {} tx(s): 1 deploy ({} circuit(s)) + {} maintenance pass(es)",
        moonproof_runtime::state::contract_address_to_hex(&address),
        outcome.plan.total_transactions(),
        outcome.plan.deploy_batch.len(),
        outcome.maintenance_passes.len(),
    );

    // The small budget must have forced at least one maintenance pass.
    assert!(
        !outcome.plan.maintenance_batches.is_empty(),
        "expected the small budget to split the deploy, but it fit in one transaction"
    );
    assert_eq!(outcome.plan.total_circuits(), CIRCUITS.len());

    // Every circuit must now be present on-chain.
    let state = providers
        .public_data()
        .query_contract_state(&address, None)
        .await
        .expect("query final contract state")
        .expect("contract state present");
    for name in CIRCUITS {
        let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf = name.as_bytes().into();
        assert!(
            state.operations.get(&entry).is_some(),
            "circuit `{name}` missing from on-chain operations after incremental deploy"
        );
    }
    eprintln!(
        "[incremental] all {} circuits present on-chain ✓",
        CIRCUITS.len()
    );
}

fn foreign_curves_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir/tests/fixtures/extracted_foreign_curves_provable");
    p
}

/// The 13-circuit foreign-curves contract: its deploy is a few dozen
/// kilobytes, far under the byte limit, yet writes more state than one
/// transaction may. Planned by the ledger's cost model with no byte cap,
/// it lands across a deploy and maintenance passes, every circuit
/// installed.
#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn foreign_curves_deploy_lands_split_by_the_cost_limits() {
    if !moonproof_ledger::HAS_ZKIR_V3 {
        return;
    }
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let indexer_http = endpoints.indexer_graphql_url();

    let (_sender, block_ts, fee_balancing) = {
        let mut attempt = 0;
        loop {
            attempt += 1;
            match sync_genesis_fees(&indexer_http).await {
                Ok(v) => break v,
                Err(e) if attempt < 6 => {
                    eprintln!(
                        "WARN: genesis fee sync attempt {attempt}/6 not ready ({e}); retry in 10s"
                    );
                    tokio::time::sleep(StdDuration::from_secs(10)).await;
                }
                Err(e) => panic!("genesis fee sync never ready: {e}"),
            }
        }
    };

    let zk_config = Arc::new(FileSystemZkConfigProvider::new(foreign_curves_root()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (MIDNIGHT_PP)"));
    let node_url = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
    let node_client = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(node_url))
            .await
            .expect("connect to local harness node"),
    );
    let providers = Arc::new(
        ErasedProviders::builder()
            .private_state(Arc::new(InMemoryPrivateStateProvider::new()))
            .public_data(Arc::new(
                IndexerPublicDataProvider::new(&indexer_http).expect("public data provider"),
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
            .build(),
    );

    let mut ir_path = foreign_curves_root();
    ir_path.set_extension("cbor");
    let base_exec =
        IrExecutable::from_path(ir_path, Arc::new(NoWitnesses)).expect("foreign curves IR loads");
    let mut planned = Vec::new();
    let mut vk_map = std::collections::HashMap::new();
    for id in base_exec.provable_circuit_ids() {
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .unwrap_or_else(|e| panic!("verifier key for {}: {e}", id.as_str()));
        vk_map.insert(id.as_str().to_owned(), vk.clone());
        planned.push(PlannedCircuit { id, vk });
    }
    assert_eq!(planned.len(), 13);
    let names: Vec<CircuitId> = planned.iter().map(|c| c.id.clone()).collect();
    let executable = Arc::new(base_exec.with_verifier_keys(vk_map));

    let ledger_parameters = fee_balancing.ledger_parameters.clone();
    let deploy_opts = DeployOptions {
        constructor_args: RuntimeValue::Null,
        initial_private_state: RuntimeValue::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
        register_circuits: None,
    };
    let pass_fees = GenesisPassFees {
        indexer_http: indexer_http.clone(),
    };
    let opts = IncrementalDeployOptions::new(
        deploy_opts,
        planned,
        ledger_parameters,
        "undeployed".to_owned(),
        &pass_fees,
    );
    let seed: u64 = rand::thread_rng().r#gen();
    eprintln!("[foreign-curves] incremental deploy, rng seed {seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let outcome = Box::pin(deploy_contract_incremental(
        &mut rng,
        executable,
        providers.clone(),
        opts,
    ))
    .await
    .expect("incremental deploy");

    let address = *outcome.contract.contract_address();
    eprintln!(
        "[foreign-curves] deployed at {} across {} tx(s): deploy carries {:?}, maintenance {:?}",
        moonproof_runtime::state::contract_address_to_hex(&address),
        outcome.plan.total_transactions(),
        outcome.plan.deploy_batch,
        outcome.plan.maintenance_batches,
    );
    assert!(!outcome.plan.is_single_shot());
    assert_eq!(outcome.plan.total_circuits(), 13);

    let state = providers
        .public_data()
        .query_contract_state(&address, None)
        .await
        .expect("query final contract state")
        .expect("contract state present");
    for id in &names {
        let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf =
            id.as_str().as_bytes().into();
        assert!(
            state.operations.get(&entry).is_some(),
            "circuit `{}` missing from on-chain operations after incremental deploy",
            id.as_str()
        );
    }
}

// ── Indexer draining helpers (mirror maintenance_tx_reaches_in_block) ──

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

async fn drain_dust(indexer_url: &str) -> Vec<String> {
    let Ok(mut stream) = subscribe_dust_ledger_events(indexer_url, Some(0)).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
    let mut max_id: i64 = -1;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) | Ok(None | Some(Err(_))) => break,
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
