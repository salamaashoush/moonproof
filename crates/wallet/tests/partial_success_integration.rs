//! A transaction the chain includes as a partial success releases only
//! what its failed segment booked.
//!
//! The genesis wallet books one of its NIGHT UTXOs into the fallible
//! offer of the intent at segment 1, next to a UTXO that does not
//! exist. The node validates only the guaranteed segment before
//! including a transaction, so it lands: the guaranteed segment pays
//! the Dust fee, and segment 1 fails on the missing input. The UTXO the
//! wallet booked is never spent, and must come back.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use moonproof_indexer_client::HttpIndexerClient;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Duration;
use moonproof_ledger::coin_structure::coin::{UserAddress, NIGHT};
use moonproof_ledger::ledger::structure::{
    Intent, IntentHash, UnshieldedOffer, UtxoOutput, UtxoSpend,
};
use moonproof_ledger::signatures::Signature;
use moonproof_node_client::SubmissionStage;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::dust::ledger_adapter::sign_dust_intent;
use moonproof_wallet::session::{sync_wallet_resumable, WalletSessionBuilder};
use moonproof_wallet::unshielded::ledger_adapter::{build_transaction, to_ledger_intent_hash};
use moonproof_wallet::{
    build_dust_balancing_tx, ended_transaction_result, finalize_recipe, FeeContext,
    PendingTransactionStatus, SubmissionEnd, SubmissionWatch, UnprovenTransactionRecipe,
};
use rand::rngs::OsRng;

const INBLOCK_TIMEOUT: StdDuration = StdDuration::from_secs(180);

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn a_partial_success_releases_only_its_failed_segment() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let (session, synced) = Box::pin(
        WalletSessionBuilder::new()
            .network_preset("localdev")
            .expect("localdev preset")
            .genesis_test_wallet()
            .build_and_sync(),
    )
    .await
    .expect("sync the genesis wallet");
    let wallet = &session.wallet;

    let booked_utxo = synced
        .unshielded
        .available()
        .filter(|u| u.utxo.token_type.as_str() == "native")
        .min_by_key(|u| u.utxo.value)
        .cloned()
        .expect("the genesis wallet holds NIGHT");
    let missing = UtxoSpend {
        value: 1,
        owner: wallet.verifying_key.clone(),
        type_: NIGHT,
        intent_hash: IntentHash(HashOutput([0xEE; 32])),
        output_no: 0,
    };
    let mut inputs = vec![
        UtxoSpend {
            value: booked_utxo.utxo.value,
            owner: wallet.verifying_key.clone(),
            type_: NIGHT,
            intent_hash: to_ledger_intent_hash(booked_utxo.utxo.id.intent_hash),
            output_no: booked_utxo.utxo.id.output_no,
        },
        missing,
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
    let leg = leg.expect("a transaction with a fallible offer pays a fee");
    let unproven = base.merge(&leg).expect("merge the fee leg");
    let engine = ProverEngine::from_env().expect("init ProverEngine from env");
    let finalized = finalize_recipe(
        &UnprovenTransactionRecipe {
            transaction: unproven,
        },
        EngineProvingProvider::new(Arc::new(engine)),
    )
    .await
    .expect("prove and seal")
    .transaction;
    let bytes =
        moonproof_wallet::serialize_finalized(&moonproof_wallet::FinalizedTransactionRecipe {
            transaction: finalized.clone(),
        })
        .expect("serialize");

    let booked_unshielded = synced
        .unshielded
        .clone()
        .spend(&booked_utxo)
        .expect("book the UTXO");
    let booked = synced
        .with_dust(dust_after)
        .with_unshielded(booked_unshielded);
    assert!(booked
        .unshielded
        .pending()
        .any(|u| u.id() == booked_utxo.id()));

    let mut watch = SubmissionWatch::submit(session.node.as_ref(), bytes).await;
    let event = tokio::time::timeout(INBLOCK_TIMEOUT, watch.wait_for(SubmissionStage::InBlock))
        .await
        .expect("inclusion within the timeout")
        .expect("the node includes a transaction whose guaranteed segment applies");
    eprintln!("  included: {:?}", event.block());
    let end = watch.end().await;
    assert_eq!(end, SubmissionEnd::Included);

    let indexer = HttpIndexerClient::new(&endpoints.indexer_url).expect("indexer url");
    let result = ended_transaction_result(&indexer, &finalized, end, INBLOCK_TIMEOUT)
        .await
        .expect("the indexer reports the included transaction's result");
    eprintln!("  result: {result:?}");
    assert_eq!(result.status, PendingTransactionStatus::PartialSuccess);
    assert!(
        result.segments.iter().any(|s| s.id == 1 && !s.success),
        "segment 1 failed: {result:?}"
    );

    let released = booked.release_ended(&finalized, &result);
    assert!(
        released
            .unshielded
            .available()
            .any(|u| u.id() == booked_utxo.id()),
        "the failed segment's UTXO is offered again"
    );

    let resynced = Box::pin(sync_wallet_resumable(&session, Some(released)))
        .await
        .expect("resync past the transaction");
    assert!(
        resynced
            .unshielded
            .available()
            .any(|u| u.id() == booked_utxo.id()),
        "the chain never spent it, and sync agrees"
    );
    assert!(resynced
        .unshielded
        .pending()
        .all(|u| u.id() != booked_utxo.id()));
}
