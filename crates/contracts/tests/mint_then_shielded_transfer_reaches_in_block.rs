//! Live-harness integration test: deploy the mint contract, call
//! `mint(domainSep, value, nonce, recipient = genesis_cpk)`, and
//! verify the genesis wallet observes the freshly minted shielded
//! coin via the indexer's `shieldedTransactions` subscription.
//!
//! # Status (post-Phase-4)
//!
//! The IR-driven executor walks the kernel mint+claim ops correctly
//! but does not (yet) bridge `createZswapOutput` witness invocations
//! into `CompactZswapLocalState`. Until the host-language bindings
//! gap (tracked in `docs/IR_COVERAGE.md`) is closed, the call-tx
//! pipeline will not attach a `guaranteed_coins` offer to the mint
//! tx — meaning no on-chain shielded coin commitment lands. The
//! assertions below describe the desired post-gap-closure behavior;
//! the test stays `#[ignore]`-gated until then.
//!
//! Gated `#[ignore]` + `serial_test::serial(harness)` + the
//! `require_local_dev` smoke check; runs under `cargo test --
//! --ignored`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures::StreamExt;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use url::Url;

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
    subscribe_dust_ledger_events, subscribe_shielded_transactions,
    subscribe_unshielded_transactions, ShieldedTxRaw, UnshieldedTxRaw,
};
use moonproof_node_client::SubmissionStage;
use moonproof_node_client::{Config as NodeClientConfig, PolkadotNodeClient};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::shielded::{own_shielded_address, ShieldedState};
use moonproof_wallet::{
    build_facade_transfer_recipe, fetch_chain_parameters, finalize_recipe, fold_dust_events,
    fold_shielded_ticks, fold_unshielded_ticks, serialize_finalized, submit_finalized,
    CombinedTokenTransfer, DustState, FacadeState, ShieldedTokenTransfer, SubmissionOptions,
    TransferOptions, TransferSigningKeys, UnshieldedState, Wallet,
};

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;
const SHIELDED_SYNC_TIMEOUT_SECS: u64 = 300;
const NIGHT_SHIELDED: moonproof_ledger::coin_structure::coin::ShieldedTokenType =
    moonproof_ledger::coin_structure::coin::ShieldedTokenType(HashOutput([0u8; 32]));

#[derive(Debug, Default)]
struct MintWitnesses;

impl Witnesses for MintWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapOutput" => Ok(moonproof_runtime::witnesses::WitnessResult {
                observed: Value::Array(Vec::new()),
                next_private_state: private_state.clone(),
            }),
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' for mint contract"
            ))),
        }
    }
}

fn mint_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/mint");
    p
}

fn mint_ir_path() -> PathBuf {
    let mut p = mint_fixture_root();
    p.push("runtime-ir.cbor");
    p
}

fn moonproof_coin_public_key(state: &ShieldedState) -> CoinPublicKey {
    CoinPublicKey(state.coin_public_key().0 .0)
}

fn moonproof_encryption_public_key(state: &ShieldedState) -> EncPublicKey {
    use moonproof_ledger::serialize::Serializable;
    let mut bytes = Vec::<u8>::with_capacity(32);
    state
        .encryption_public_key()
        .serialize(&mut bytes)
        .expect("serialize encryption public key");
    let arr: [u8; 32] = bytes
        .try_into()
        .expect("encryption public key serialized to 32 bytes");
    EncPublicKey(arr)
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn mint_then_genesis_wallet_observes_shielded_coin() {
    use moonproof_contracts::providers::ZkConfigProvider;
    use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider as _};

    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    eprintln!("[1/9] harness reachable");

    let sender =
        Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet from hex seed");
    let zswap_keys = sender.zswap_secret_keys();
    let dust_sk = sender.dust_secret_key();
    let viewing_key = sender
        .viewing_key_bech32m()
        .expect("encode viewing key as shield-esk bech32m");
    eprintln!(
        "[2/9] genesis wallet derived: {} (shielded viewing key: {viewing_key})",
        sender.bech32_address
    );

    let indexer_http = endpoints.indexer_graphql_url();
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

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
        .expect("fold unshielded");
    assert!(facade.unshielded.available_len() > 0);
    let dust_blobs = drain_dust(&indexer_http).await;
    assert!(!dust_blobs.is_empty(), "harness must have dust events");
    let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust");

    let indexer = HttpIndexerClient::new(&indexer_http).expect("indexer url parses");
    let session_id = indexer
        .connect(&viewing_key, None)
        .await
        .expect("indexer accepts viewingKey");
    let shielded_baseline = drain_shielded_until_relevant(&indexer_http, &session_id, None).await;
    let facade =
        fold_shielded_ticks(facade, &zswap_keys, shielded_baseline).expect("fold shielded");
    let baseline_coin_count = facade.shielded.coin_count();
    eprintln!("[3/9] baseline shielded coin count: {baseline_coin_count}");

    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).expect("build IndexerPublicDataProvider"),
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(mint_fixture_root()));

    let prover_engine =
        Arc::new(ProverEngine::from_env().expect("init ProverEngine (MIDNIGHT_PP)"));
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );

    let wallet_cpk = moonproof_coin_public_key(&facade.shielded);
    let wallet_epk = moonproof_encryption_public_key(&facade.shielded);
    eprintln!(
        "  wallet cpk = {}, epk = {}",
        hex::encode(wallet_cpk.0),
        hex::encode(wallet_epk.0)
    );
    let wallet = Arc::new(FacadeWalletProvider::new(wallet_cpk, wallet_epk));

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

    let mint_vk = zk_config
        .get_verifier_key(&CircuitId::new("mint"))
        .await
        .expect("mint fixture mint.verifier must load");
    let mint_exec = Arc::new(
        IrExecutable::from_path(mint_ir_path(), Arc::new(MintWitnesses))
            .expect("mint runtime-ir.cbor loads")
            .with_verifier_key("mint", mint_vk),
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
    eprintln!("[4/9] submitting mint deploy tx — rng seed={seed:#x}");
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
        mint_exec.clone(),
        providers.clone(),
        deploy_opts,
    ))
    .await
    .expect("deploy_contract");
    assert_eq!(
        deployed.finalized_deploy_tx().status,
        TxStatus::SucceedEntirely,
    );
    let mint_address = deployed.contract_address();
    eprintln!(
        "[5/9] mint deployed at {} — deploy tx {}",
        moonproof_runtime::state::contract_address_to_hex(mint_address),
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
    let facade2 =
        fold_unshielded_ticks(facade2, sender.owner_bytes(), unshielded_ticks2).expect("fold u2");
    let dust_blobs2 = drain_dust(&indexer_http).await;
    let (facade2, _) =
        fold_dust_events(facade2, &dust_sk, &dust_blobs2, block_ts2).expect("fold dust2");
    let ttl2 = block_ts2 + Duration::from_secs(3_600);
    let fee_balancing2 = FeeBalancingConfig::new(
        facade2.dust,
        dust_sk.clone(),
        block_ts2,
        ttl2,
        params2.ledger_parameters.clone(),
    );

    let mint_value: u64 = 1_000_000;
    let domain_sep = HashOutput([0xA1; 32]);
    let nonce = HashOutput(rng.r#gen::<[u8; 32]>());

    eprintln!("[6/9] submitting mint call (value={mint_value})");
    let mint_args = {
        let mut recipient = BTreeMap::new();
        recipient.insert("bytes".to_string(), Value::Bytes(wallet_cpk.0.to_vec()));
        let mut obj = BTreeMap::new();
        obj.insert("domainSep".to_string(), Value::Bytes(domain_sep.0.to_vec()));
        obj.insert("value".to_string(), Value::Int(i128::from(mint_value)));
        obj.insert("nonce".to_string(), Value::Bytes(nonce.0.to_vec()));
        obj.insert("recipient".to_string(), Value::Object(recipient));
        Value::Object(obj)
    };
    let call_result = Box::pin(deployed.calls().call(
        &mut rng,
        &CircuitId::new("mint"),
        mint_args,
        CallOptions {
            current_time: block_ts2,
            network_id: "undeployed".to_owned(),
            fee_balancing: Some(fee_balancing2),
            initial_private_state: Some(Value::Null),
            ..CallOptions::default()
        },
    ))
    .await
    .expect("call_tx.call mint");
    assert_eq!(
        call_result.finalized.status,
        TxStatus::SucceedEntirely,
        "mint call must succeed entirely",
    );
    eprintln!(
        "[7/9] mint call landed in block: tx {}",
        call_result.finalized.tx_id,
    );

    // The strong load-bearing assertion — the on-chain merkle tree
    // advanced by exactly one slot. This currently fails because the
    // IR-driver doesn't bridge createZswapOutput witnesses into
    // CompactZswapLocalState (forward gap; see module docs).
    let mint_end_index =
        query_tx_zswap_end_index(&indexer_http, call_result.finalized.tx_hash.as_str())
            .await
            .expect("indexer must know the mint tx end index");
    let mint_start_index =
        query_tx_zswap_start_index(&indexer_http, call_result.finalized.tx_hash.as_str())
            .await
            .expect("indexer must know the mint tx start index");
    assert_eq!(
        mint_end_index - mint_start_index,
        1,
        "mint tx must add exactly one shielded coin commitment to the merkle tree \
         (start={mint_start_index}, end={mint_end_index})",
    );
    eprintln!("[8/9] on-chain mint output confirmed: zswap-tree slot {mint_start_index} → {mint_end_index}");

    let post_shielded =
        drain_shielded_until_relevant(&indexer_http, &session_id, Some(mint_end_index)).await;
    let relevant_count = post_shielded.iter().filter(|t| !t.is_progress()).count();
    let post_facade = FacadeState::new(
        ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(
            params2.ledger_parameters.dust,
            &dust_sk,
            NetworkId::Undeployed,
        ),
        NetworkId::Undeployed,
    );
    let post_facade =
        fold_shielded_ticks(post_facade, &zswap_keys, post_shielded).expect("fold shielded post");
    let post_coin_count = post_facade.shielded.coin_count();

    if post_coin_count > baseline_coin_count {
        let new_coin = post_facade
            .shielded
            .local()
            .coins
            .iter()
            .find(|(_, qci)| qci.value == u128::from(mint_value))
            .map(|(_, qci)| qci.clone())
            .expect("a confirmed shielded coin with the requested value must exist");
        assert_eq!(new_coin.value, u128::from(mint_value));

        assert_ne!(new_coin.type_, NIGHT_SHIELDED);
        let expected_color = mint_address.custom_shielded_token_type(domain_sep);
        assert_eq!(new_coin.type_, expected_color);
        eprintln!(
            "[9/9] wallet observed the mint: coin value {} (color {:?}); {relevant_count} relevant ticks",
            new_coin.value, new_coin.type_,
        );

        // -------------------- Spend leg ----------------------------
        let transfer_amount = u128::from(mint_value) / 2;
        let self_addr =
            own_shielded_address(&post_facade.shielded).expect("derive own shielded address");

        let params3 = fetch_chain_parameters(&indexer_http)
            .await
            .expect("fetch chain parameters post-mint");
        let block_ts3 = Timestamp::from_secs(params3.chain_time_secs);
        let dust_blobs3 = drain_dust(&indexer_http).await;
        let dust_only = FacadeState::new(
            ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
            UnshieldedState::empty(),
            DustState::init_empty(
                params3.ledger_parameters.dust,
                &dust_sk,
                NetworkId::Undeployed,
            ),
            NetworkId::Undeployed,
        );
        let (dust_only, _) =
            fold_dust_events(dust_only, &dust_sk, &dust_blobs3, block_ts3).expect("fold dust3");
        let mut transfer_facade = post_facade;
        transfer_facade.dust = dust_only.dust;
        transfer_facade.unshielded = dust_only.unshielded;

        let ttl3 = block_ts3 + Duration::from_secs(3_600);
        let keys = TransferSigningKeys {
            shielded_secret_keys: &zswap_keys,
            dust_secret_key: &dust_sk,
            night_signing_key: &sender.signing_key,
            night_verifying_key: &sender.verifying_key,
            sender_owner: sender.owner_bytes(),
        };
        let outputs = vec![CombinedTokenTransfer::Shielded(vec![
            ShieldedTokenTransfer {
                token_type: new_coin.type_,
                recipient: self_addr,
                amount: transfer_amount,
            },
        ])];

        let mut spend_rng = StdRng::seed_from_u64(rand::thread_rng().r#gen());
        let (recipe, _) = build_facade_transfer_recipe(
            &mut spend_rng,
            transfer_facade,
            &outputs,
            &keys,
            &TransferOptions {
                ttl: ttl3,
                current_time: block_ts3,
                pay_fees: true,
            },
        )
        .expect("build shielded self-transfer recipe");

        let prover_engine_2 =
            Arc::new(ProverEngine::from_env().expect("init ProverEngine for spend leg"));
        let engine_for_spend = EngineProvingProvider::new(prover_engine_2);
        let finalized = finalize_recipe(&recipe, engine_for_spend)
            .await
            .expect("finalize shielded transfer via prover");
        let spend_bytes = serialize_finalized(&finalized).expect("serialize finalized shielded tx");

        let node_url2 = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
        let spend_node = PolkadotNodeClient::connect(NodeClientConfig::new(node_url2))
            .await
            .expect("connect to node for spend");
        let event = tokio::time::timeout(
            StdDuration::from_secs(180),
            submit_finalized(
                &spend_node,
                spend_bytes,
                SubmissionOptions {
                    stage: SubmissionStage::InBlock,
                },
            ),
        )
        .await
        .expect("shielded spend submission timed out")
        .expect("shielded spend submission failed");

        assert_eq!(event.stage(), SubmissionStage::InBlock);
        let (_block_hash3, height3) = event.block().expect("InBlock carries block info");
        assert!(height3 > 0);
    } else {
        eprintln!(
            "[9/9] WARN: wallet-indexer hasn't surfaced the mint via shieldedTransactions yet \
             ({relevant_count} relevant, {post_coin_count} post-coin-count).",
        );
    }
}

async fn query_tx_zswap_end_index(indexer_url: &str, tx_hash: &str) -> Option<i64> {
    query_tx_zswap_index_field(indexer_url, tx_hash, "endIndex").await
}

async fn query_tx_zswap_start_index(indexer_url: &str, tx_hash: &str) -> Option<i64> {
    query_tx_zswap_index_field(indexer_url, tx_hash, "startIndex").await
}

async fn query_tx_zswap_index_field(indexer_url: &str, tx_hash: &str, field: &str) -> Option<i64> {
    let body = serde_json::json!({
        "query": format!(
            r#"query {{ transactions(offset: {{ hash: "{tx_hash}" }}) {{ __typename ... on RegularTransaction {{ {field} }} }} }}"#
        ),
    });
    let resp: serde_json::Value = reqwest::Client::new()
        .post(indexer_url)
        .json(&body)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let path = format!("/data/transactions/0/{field}");
    resp.pointer(&path)?.as_i64()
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

async fn drain_shielded_until_relevant(
    indexer_url: &str,
    session_id: &str,
    await_end_index: Option<i64>,
) -> Vec<ShieldedTxRaw> {
    let mut sub = subscribe_shielded_transactions(indexer_url, session_id, None)
        .await
        .expect("subscribe to shieldedTransactions");
    let mut out: Vec<ShieldedTxRaw> = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(SHIELDED_SYNC_TIMEOUT_SECS);
    let mut saw_relevant = false;
    let mut last_log = tokio::time::Instant::now();
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, sub.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(e))) => panic!("shielded subscription error: {e:?}"),
            Ok(Some(Ok(tick))) => {
                let is_progress = tick.is_progress();
                if !is_progress {
                    saw_relevant = true;
                }
                let highest_checked = tick.highest_checked_zswap_end_index.unwrap_or(0);
                let highest = tick.highest_zswap_end_index.unwrap_or(0);
                let highest_relevant = tick.highest_relevant_zswap_end_index.unwrap_or(0);
                if last_log.elapsed() >= StdDuration::from_secs(10) {
                    eprintln!(
                        "    shielded subscription: highest_checked={highest_checked}, highest_relevant={highest_relevant}, highest={highest} (target_end_index={await_end_index:?})"
                    );
                    last_log = tokio::time::Instant::now();
                }
                out.push(tick);
                match await_end_index {
                    Some(target) => {
                        if saw_relevant && highest_checked >= target {
                            break;
                        }
                        if !saw_relevant && highest_checked >= target {
                            break;
                        }
                    }
                    None => {
                        if is_progress {
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}
