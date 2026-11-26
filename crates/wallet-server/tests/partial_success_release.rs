//! A host that submits a transaction the chain includes as a partial
//! success releases what the failed segment booked, without being told.
//!
//! The transaction books one of the genesis wallet's NIGHT UTXOs into
//! the fallible offer at segment 1, next to a UTXO that does not exist,
//! so the guaranteed segment pays the fee and segment 1 fails.

use std::time::Duration as StdDuration;

use moonproof_indexer_client::PublicDataProvider;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Duration;
use moonproof_ledger::coin_structure::coin::{UserAddress, NIGHT};
use moonproof_ledger::ledger::structure::{
    Intent, IntentHash, UnshieldedOffer, UtxoOutput, UtxoSpend,
};
use moonproof_ledger::signatures::Signature;
use moonproof_node_client::SubmissionStage;
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::dust::ledger_adapter::sign_dust_intent;
use moonproof_wallet::session::{build_engine_provider, WalletSessionBuilder};
use moonproof_wallet::unshielded::ledger_adapter::{build_transaction, to_ledger_intent_hash};
use moonproof_wallet::{
    build_dust_balancing_tx, finalize_recipe, serialize_finalized, FeeContext,
    FinalizedTransactionRecipe, UnprovenTransactionRecipe,
};
use moonproof_wallet_server::WalletHost;
use rand::rngs::OsRng;

const RELEASE_TIMEOUT: StdDuration = StdDuration::from_secs(180);

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn the_host_releases_a_failed_segment_once_the_indexer_reports_it() {
    if require_local_dev().await.is_none() {
        return;
    }
    let session = WalletSessionBuilder::new()
        .network_preset("localdev")
        .expect("localdev preset")
        .genesis_test_wallet()
        .build()
        .await
        .expect("connect the genesis wallet");
    let host = Box::pin(WalletHost::bootstrap(
        session,
        None,
        StdDuration::from_secs(3),
    ))
    .await
    .expect("bootstrap the host");
    let wallet = host.session().await.wallet.clone();
    let synced = host.runtime.current().await;

    let booked_utxo = synced
        .unshielded
        .available()
        .filter(|u| u.utxo.token_type.as_str() == "native")
        .min_by_key(|u| u.utxo.value)
        .cloned()
        .expect("the genesis wallet holds NIGHT");
    let mut inputs = vec![
        UtxoSpend {
            value: booked_utxo.utxo.value,
            owner: wallet.verifying_key.clone(),
            type_: NIGHT,
            intent_hash: to_ledger_intent_hash(booked_utxo.utxo.id.intent_hash),
            output_no: booked_utxo.utxo.id.output_no,
        },
        UtxoSpend {
            value: 1,
            owner: wallet.verifying_key.clone(),
            type_: NIGHT,
            intent_hash: IntentHash(HashOutput([0xED; 32])),
            output_no: 0,
        },
    ];
    inputs.sort();
    let fallible = UnshieldedOffer::<Signature, _> {
        inputs: inputs.into(),
        outputs: vec![UtxoOutput {
            value: booked_utxo.utxo.value + 1,
            owner: UserAddress::from(wallet.verifying_key.clone()),
            type_: NIGHT,
        }]
        .into(),
        signatures: Vec::<Signature>::new().into(),
    };

    let now = synced.chain_tip_ts();
    let ttl = now + Duration::from_secs(600);
    let mut rng = OsRng;
    let intent = Intent::new(
        &mut rng,
        None,
        Some(fallible),
        vec![],
        vec![],
        vec![],
        None,
        ttl,
    );
    let intent = sign_dust_intent(intent, 1, &wallet.signing_key, &mut rng).expect("sign intent");
    let network_id = synced.network_id().as_str().to_owned();
    let base = build_transaction(intent, 1, network_id.clone());
    let (dust_after, leg) = build_dust_balancing_tx(
        &mut rng,
        synced.dust.clone(),
        &wallet.dust_secret_key(),
        &base,
        &FeeContext {
            current_time: now,
            ttl,
            network_id: &network_id,
            ledger_parameters: synced.ledger_parameters(),
        },
    )
    .expect("the genesis wallet's Dust covers the fee");
    let unproven = base
        .merge(&leg.expect("a fallible offer pays a fee"))
        .expect("merge the fee leg");
    let finalized = finalize_recipe(
        &UnprovenTransactionRecipe {
            transaction: unproven,
        },
        build_engine_provider().expect("init ProverEngine from env"),
    )
    .await
    .expect("prove and seal")
    .transaction;
    let bytes = serialize_finalized(&FinalizedTransactionRecipe {
        transaction: finalized,
    })
    .expect("serialize");

    let booked_unshielded = synced
        .unshielded
        .clone()
        .spend(&booked_utxo)
        .expect("book the UTXO");
    host.runtime
        .set(
            synced
                .with_dust(dust_after)
                .with_unshielded(booked_unshielded),
        )
        .await;

    let event = host
        .submit_finalized_tx(bytes, SubmissionStage::InBlock)
        .await
        .expect("the node includes a transaction whose guaranteed segment applies");
    eprintln!("  included: {:?}", event.block());

    let deadline = tokio::time::Instant::now() + RELEASE_TIMEOUT;
    loop {
        let state = host.runtime.current().await;
        if state
            .unshielded
            .available()
            .any(|u| u.id() == booked_utxo.id())
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the failed segment's UTXO was not released within {RELEASE_TIMEOUT:?}"
        );
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    }
    host.shutdown().await;
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn a_transfer_through_the_host_lands_and_keeps_its_change_booked() {
    if require_local_dev().await.is_none() {
        return;
    }
    let session = WalletSessionBuilder::new()
        .network_preset("localdev")
        .expect("localdev preset")
        .genesis_test_wallet()
        .build()
        .await
        .expect("connect the genesis wallet");
    let recipient = moonproof_wallet::Wallet::from_hex_seed(
        "0000000000000000000000000000000000000000000000000000000000000007",
        session.network.network_id.clone(),
    )
    .expect("derive the recipient")
    .bech32_address;
    let host = Box::pin(WalletHost::bootstrap(
        session,
        None,
        StdDuration::from_secs(3),
    ))
    .await
    .expect("bootstrap the host");

    let event = Box::pin(host.transfer(&recipient, 1_000, "NIGHT", SubmissionStage::InBlock))
        .await
        .expect("the transfer lands");
    assert_eq!(event.stage(), SubmissionStage::InBlock);
    assert!(
        host.runtime.current().await.unshielded.pending_len() > 0,
        "the transfer's inputs stay booked until sync settles them"
    );

    // A wallet synced before the indexer reaches this block would pick
    // the Dust it spent again.
    let (_, height) = event.block().expect("an included transaction has a block");
    let indexer = moonproof_indexer_client::HttpIndexerClient::new(
        &host.session().await.network.indexer_http,
    )
    .expect("indexer url");
    let deadline = tokio::time::Instant::now() + RELEASE_TIMEOUT;
    while indexer
        .block(None)
        .await
        .ok()
        .flatten()
        .is_none_or(|tip| tip.height < i64::try_from(height).unwrap_or(i64::MAX))
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the indexer stalled"
        );
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    }
    host.shutdown().await;
}
