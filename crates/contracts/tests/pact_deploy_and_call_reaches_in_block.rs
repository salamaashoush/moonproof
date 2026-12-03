//! Live-harness integration test: compile a Pact 5 contract (`shielded-vault`)
//! directly from `MoonIr` to ZKIR v3.2 + Halo2 keys (no `compactc`, no JS),
//! deploy it with a typed constructor argument (`initial_owner`), invoke the
//! Halo2-proven `deposit(25)` circuit against a running local Midnight node,
//! and verify the live on-chain `total` counter equals `25` via the indexer.
//!
//! Gated behind `#[ignore]` + `require_local_dev`; runs under
//! `cargo test -p moonproof-contracts --test pact_deploy_and_call_reaches_in_block -- --ignored --nocapture`.

#![cfg(not(feature = "ledger8"))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_contracts::contract::{deploy_contract, DeployOptions};
use moonproof_contracts::fee_balancing::FeeBalancingConfig;
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, InProcessProofProvider, IndexerPublicDataProvider,
    NodeClientMidnightProvider, PublicDataProvider, ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::TxStatus;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::ledger_read;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrExecutable, ScriptedWitnesses};
use moonproof_runtime_ir::{FrontendLanguage, MoonIr, RuntimeValue as Value};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks,
    DustState, FacadeState, UnshieldedState, Wallet,
};
use moonproof_zkir_compiler::{
    compile_contract_to_zkir, emit_contract_artifacts_from_compiled, keygen_circuit,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use url::Url;

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

fn pact_shielded_vault_mpir_path() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("zkir-compiler/tests/fixtures/pact_shielded_vault.mpir");
    p
}

/// Compile `MoonIr` directly to ZKIR v3.2 `.bzkir` + Halo2 `.prover`/`.verifier`
/// keys and materialize a complete, manifest-verified `ZkConfig` directory on disk.
async fn compile_and_keygen_to_dir(
    ir: &MoonIr,
    prover_engine: &ProverEngine,
    root: &Path,
) -> BTreeMap<String, u8> {
    let compiled = compile_contract_to_zkir(ir).expect("compile Pact MoonIr to ZKIR v3.2");
    assert!(
        compiled.contains_key("deposit"),
        "expected compiled ZKIR for `deposit`"
    );

    let mut extra_keys: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut circuit_ks: BTreeMap<String, u8> = BTreeMap::new();
    for (name, circuit) in &compiled {
        let keys = keygen_circuit(&circuit.ir_source, prover_engine.params())
            .await
            .unwrap_or_else(|e| panic!("Halo2 keygen failed for `{name}`: {e}"));
        circuit_ks.insert(name.clone(), keys.k);
        extra_keys.insert(format!("{name}.prover"), keys.prover_key_bytes);
        extra_keys.insert(format!("{name}.verifier"), keys.verifier_key_bytes);
    }

    let artifacts = emit_contract_artifacts_from_compiled(ir, &compiled, Some(&extra_keys))
        .expect("emit contract artifacts + manifest");
    artifacts
        .write_to_dir(root)
        .expect("write compiler/ + zkir/ artifacts");

    // Root `contract.mpir` + `keys/<circuit>.{prover,verifier}` + `compiler/contract-info.json`.
    std::fs::write(root.join("contract.mpir"), &artifacts.runtime_ir_cbor)
        .expect("write root contract.mpir");

    let keys_dir = root.join("keys");
    std::fs::create_dir_all(&keys_dir).expect("create keys/");
    for (file_name, bytes) in &extra_keys {
        std::fs::write(keys_dir.join(file_name), bytes)
            .unwrap_or_else(|e| panic!("write keys/{file_name}: {e}"));
    }

    let contract_info = serde_json::json!({
        "compiler-version": ir.compiler_version,
        "language-version": ir.language_version,
        "runtime-version": ir.runtime_version,
        "circuits": ir.circuits.iter().map(|c| serde_json::json!({
            "name": c.name,
            "pure": false,
            "proof": true,
        })).collect::<Vec<_>>(),
        "witnesses": ir.witnesses.iter().map(|w| serde_json::json!({
            "name": w.name,
        })).collect::<Vec<_>>(),
        "ledger": ir.ledger.iter().map(|f| serde_json::json!({
            "name": f.name,
            "index": f.leaf_index(),
            "exported": f.exported,
        })).collect::<Vec<_>>(),
    });
    std::fs::write(
        root.join("compiler").join("contract-info.json"),
        serde_json::to_vec_pretty(&contract_info).expect("serialize contract-info.json"),
    )
    .expect("write compiler/contract-info.json");

    circuit_ks
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server"]
#[serial_test::serial(harness)]
async fn pact_deploy_and_call_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/10] local Midnight harness reachable");

    // Load Pact 5 compiled MoonIr v3 fixture.
    let mpir_path = pact_shielded_vault_mpir_path();
    let ir = Arc::new(
        moonproof_runtime_ir::from_path(&mpir_path)
            .unwrap_or_else(|e| panic!("load {}: {e}", mpir_path.display())),
    );
    assert_eq!(ir.schema_version, 3);
    assert_eq!(
        ir.frontend.as_ref().map(|f| &f.language),
        Some(&FrontendLanguage::Pact5)
    );
    assert_eq!(ir.constructor.register_operations, vec!["deposit"]);

    let total_field_index = usize::try_from(
        ir.ledger
            .iter()
            .find(|f| f.name == "total")
            .expect("Pact shielded-vault IR must declare `total` Counter field")
            .leaf_index(),
    )
    .expect("field index fits in usize");

    // Initialize in-process prover engine & compile MoonIr -> ZKIR v3.2 + Halo2 keys.
    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (SRS params)"));
    let zk_tempdir = tempfile::tempdir().expect("create temp ZkConfig dir");
    let circuit_ks = compile_and_keygen_to_dir(&ir, &prover_engine, zk_tempdir.path()).await;
    eprintln!(
        "[2/10] compiled Pact 5 MoonIr -> ZKIR v3.2 + Halo2 keys directly (zero compactc): {circuit_ks:?}"
    );

    // Derive genesis wallet and sync unshielded + dust state from the local indexer.
    let sender =
        Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet from hex seed");
    eprintln!("[3/10] genesis wallet derived: {}", sender.bech32_address);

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

    eprintln!("[4/10] syncing unshielded + dust state from indexer");
    let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    assert!(facade.unshielded.available_len() > 0);

    let dust_blobs = drain_dust(&indexer_http).await;
    assert_ne!(dust_blobs, [] as [String; 0]);
    let (facade, _) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");
    eprintln!("[5/10] unshielded + dust state synced");

    // Wire live providers (manifest-verified FileSystemZkConfigProvider + in-process Halo2 prover).
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(zk_tempdir.path()));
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

    // Owner secret key & OpenZeppelin v0.3-compatible account ID = persistentHash(owner_sk).
    let owner_sk = [0x42u8; 32];
    let mut hasher = PersistentHashWriter::default();
    owner_sk.binary_repr(&mut hasher);
    let HashOutput(owner_id) = hasher.finalize();

    let deposit_vk = zk_config
        .get_verifier_key(&CircuitId::new("deposit"))
        .await
        .expect("manifest-verified deposit.verifier must load");
    let witnesses = Arc::new(ScriptedWitnesses::new().with_const(
        "wit_guard_sk",
        Value::Bytes(owner_sk.to_vec()),
        Value::Null,
    ));
    let vault = Arc::new(
        IrExecutable::new(Arc::clone(&ir), witnesses).with_verifier_key("deposit", deposit_vk),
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
    eprintln!("[6/10] submitting Pact shielded-vault deploy tx — rng seed={seed:#x}");
    let mut rng = StdRng::seed_from_u64(seed);
    let deploy_opts = DeployOptions {
        constructor_args: Value::Bytes(owner_id.to_vec()),
        initial_private_state: Value::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: "undeployed".to_owned(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
        register_circuits: None,
    };
    let deployed = Box::pin(deploy_contract(
        &mut rng,
        vault.clone(),
        providers.clone(),
        deploy_opts,
    ))
    .await
    .expect("deploy_contract for Pact shielded-vault");

    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely,
        "deploy tx must succeed — status: {:?}",
        deployed.finalized_deploy_tx().status
    );
    eprintln!(
        "[7/10] Pact shielded-vault deployed at {} — tx {} (block {}, height {})",
        moonproof_runtime::state::contract_address_to_hex(deployed.contract_address()),
        deployed.finalized_deploy_tx().tx_id,
        deployed.finalized_deploy_tx().block_hash.as_str(),
        deployed.finalized_deploy_tx().block_height,
    );

    let initial_total = ledger_read::read_counter(
        deployed.initial_contract_state(),
        total_field_index,
        "total",
    )
    .expect("read initial `total` counter");
    assert_eq!(initial_total, 0, "initial counter must start at 0");

    // Re-sync dust state post-deploy before submitting the Halo2-proven deposit call.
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

    eprintln!("[8/10] proving (Halo2) & submitting `deposit(25)` call");
    let call_result = Box::pin(deployed.calls().call(
        &mut rng,
        &CircuitId::new("deposit"),
        Value::Int(25),
        CallOptions {
            current_time: block_ts2,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(fee_balancing2),
            initial_private_state: Some(Value::Null),
            ..CallOptions::default()
        },
    ))
    .await
    .expect("call_tx.call deposit(25)");

    assert_eq!(
        call_result.finalized.status,
        TxStatus::SucceedEntirely,
        "deposit(25) call must succeed — status: {:?}",
        call_result.finalized.status
    );
    eprintln!(
        "[9/10] deposit(25) landed in block: tx {} (block {}, height {})",
        call_result.finalized.tx_id,
        call_result.finalized.block_hash.as_str(),
        call_result.finalized.block_height,
    );

    // Query live on-chain ledger state back from midnight-indexer and assert total == 25.
    let post_call_state = public_data
        .query_contract_state(deployed.contract_address(), None)
        .await
        .expect("query_contract_state")
        .expect("contract state must be present after deposit");

    let on_chain_total =
        ledger_read::read_counter(&post_call_state, total_field_index, "total")
            .expect("read live on-chain `total` counter");
    assert_eq!(
        on_chain_total, 25,
        "live on-chain `total` counter must equal 25 after deposit(25)"
    );
    eprintln!(
        "[10/10] verified live on-chain ledger state from midnight-indexer: total == {on_chain_total}"
    );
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
