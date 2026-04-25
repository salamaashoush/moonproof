//! Worked example: deploy the mint contract against a local-dev
//! harness and print the resulting contract address + tx id.
//!
//! This is the simplest end-to-end "I want to use moonproof to deploy
//! a contract" demo. Mirrors what
//! [`crates/runtime/tests/mint_then_shielded_transfer_reaches_in_block.rs`]
//! does, but distilled to the minimum: harness sync → providers
//! bundle → deploy → print result.
//!
//! # Usage
//!
//! ```bash
//! # The harness must be up — see scripts/start-local-dev.sh.
//! scripts/local-dev-status.sh
//! cargo run -p moonproof-runtime --example mint_deploy
//!
//! # Or against a custom harness URL set:
//! INDEXER_HTTP=http://localhost:8088/api/v4/graphql \
//!   NODE_WS=ws://localhost:9944 \
//!   cargo run -p moonproof-runtime --example mint_deploy
//! ```
//!
//! # What it prints
//!
//! On success:
//! ```text
//! mint contract deployed: address=<hex>, tx_id=<hash>, block=<height>
//! ```
//!
//! On failure: a structured `ContractRuntimeError` with the
//! diagnostic.
//!
//! # Why this exists
//!
//! Downstream Rust crates that want to use moonproof's runtime can
//! copy this file as a template. The full type-machinery on display
//! here (provider construction, fee balancing, executable wiring) is
//! the same surface a real app would write — there's no hidden helper
//! crate to depend on.

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use anyhow::Context;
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
use moonproof_runtime::{
    contract_address_to_hex, deploy_contract, ContractProviders, DeployContractOptions,
    FacadeWalletProvider, FeeBalancingConfig, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, IndexerPublicDataProvider, MintExecutable,
    MoonproofProofProvider, NodeClientMidnightProvider, TxStatus,
};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    fetch_chain_parameters, fold_dust_events, fold_unshielded_ticks, DustState, FacadeState,
    FundedTestWallet, UnshieldedState,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let indexer_http = env::var("INDEXER_HTTP")
        .unwrap_or_else(|_| "http://127.0.0.1:8088/api/v4/graphql".to_owned());
    let node_ws = env::var("NODE_WS").unwrap_or_else(|_| "ws://127.0.0.1:9944".to_owned());
    eprintln!("=> harness: indexer={indexer_http}, node={node_ws}");

    // Genesis wallet (`0x00..01` 32-byte seed) — has 250M NIGHT
    // pre-minted on local-dev. Real apps would derive their own
    // wallet via `FundedTestWallet::from_hex_seed` or build a wallet
    // from a BIP44 mnemonic.
    let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
        .context("derive genesis wallet from hex seed")?;
    eprintln!("=> wallet: {}", sender.bech32_address);

    // -----------------------------------------------------------------
    // Step 1: Sync facade state — needed for dust-fee balancing.
    // -----------------------------------------------------------------
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .context("fetch chain parameters")?;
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
        .context("fold unshielded ticks")?;
    if facade.unshielded.available_len() == 0 {
        anyhow::bail!("genesis wallet has no NIGHT UTXOs — is the harness seeded?");
    }
    let dust_blobs = drain_dust(&indexer_http).await;
    let (facade, _) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).context("fold dust events")?;
    eprintln!(
        "=> synced: {} NIGHT UTXOs, {} dust events",
        facade.unshielded.available_len(),
        dust_blobs.len()
    );

    // -----------------------------------------------------------------
    // Step 2: Build the ContractProviders bundle.
    // -----------------------------------------------------------------
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&indexer_http).context("build IndexerPublicDataProvider")?,
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(mint_fixture_root()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().context("init ProverEngine from MIDNIGHT_DATA_DIR")?);
    let proof = Arc::new(
        MoonproofProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );
    // Mint emits coins addressed to the calling wallet → wallet
    // provider needs the wallet's real shielded keys so the freshly
    // minted output is encrypted to a key the wallet can decrypt.
    use midnight_serialize::Serializable;
    let mut epk_bytes = Vec::with_capacity(32);
    zswap_keys
        .enc_public_key()
        .serialize(&mut epk_bytes)
        .context("serialize encryption public key")?;
    let wallet =
        Arc::new(FacadeWalletProvider::new(
            moonproof_runtime::CoinPublicKey(zswap_keys.coin_public_key().0 .0),
            moonproof_runtime::EncPublicKey(epk_bytes.try_into().map_err(|_| {
                anyhow::anyhow!("encryption public key did not serialize to 32 bytes")
            })?),
        ));
    let node_client = Arc::new(
        PolkadotNodeClient::connect(NodeClientConfig::new(
            Url::parse(&node_ws).context("invalid node ws url")?,
        ))
        .await
        .context("connect to node")?,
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
    // Step 3: Deploy the mint contract.
    // -----------------------------------------------------------------
    let executable = Arc::new(MintExecutable::new());
    let ttl = block_ts + Duration::from_secs(3_600);
    let fee_balancing = FeeBalancingConfig::new(facade.dust, dust_sk.clone(), block_ts, ttl);
    let mut rng = StdRng::seed_from_u64(rand::thread_rng().r#gen());
    eprintln!("=> submitting deploy tx (this may take a few minutes — proving)");
    let deployed = deploy_contract(
        &mut rng,
        executable,
        providers.clone(),
        DeployContractOptions::<MintExecutable> {
            constructor_args: (),
            initial_private_state: (),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: block_ts,
            network_id: "undeployed".to_owned(),
            persistent_state: None,
            fee_balancing: Some(fee_balancing),
        },
    )
    .await
    .context("deploy_contract")?;

    // -----------------------------------------------------------------
    // Step 4: Print the result. A real app would now hold the
    // returned [`DeployedContract::call_tx`] and use
    // `.call(rng, &mint_circuit_id(), MintArgs { ... }.to_aligned_values(), CallOptions { ... })`
    // to mint coins.
    // -----------------------------------------------------------------
    if !matches!(
        deployed.deploy_tx_data.public.finalized.status,
        TxStatus::SucceedEntirely
    ) {
        anyhow::bail!(
            "deploy did not succeed — status: {:?}",
            deployed.deploy_tx_data.public.finalized.status
        );
    }

    println!(
        "mint contract deployed: address={}, tx_id={}, block={}",
        contract_address_to_hex(&deployed.deploy_tx_data.public.contract_address),
        deployed.deploy_tx_data.public.finalized.tx_id,
        deployed.deploy_tx_data.public.finalized.block_height,
    );
    Ok(())
}

fn mint_fixture_root() -> PathBuf {
    // The vendored mint fixture lives under
    // `crates/test-fixtures/contracts/mint/`. Resolved relative to
    // CARGO_MANIFEST_DIR so the example works regardless of where the
    // user runs it from.
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/mint");
    p
}

const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Vec<UnshieldedTxRaw> {
    let mut stream =
        match subscribe_unshielded_transactions(indexer_url, bech32_address, None).await {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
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
            Ok(Some(Err(_))) => break,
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
    let mut stream = match subscribe_dust_ledger_events(indexer_url, Some(0)).await {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
    let mut max_id: i64 = -1;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) => break,
            Ok(None) => break,
            Ok(Some(Err(_))) => break,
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
