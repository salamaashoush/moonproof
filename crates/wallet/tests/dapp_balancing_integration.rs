//! `balanceSealedTransaction` completes the counterparty side of a
//! `makeIntent` swap from the balancing wallet's own coins, as
//! midnight-wallet's `balanceFinalizedTransaction` does.
//!
//! A maker offers NIGHT for a shielded token; a taker holding that token
//! balances the maker's sealed intent, supplying the token, collecting
//! the NIGHT and paying the fee in Dust. Both wallets are fresh, funded
//! from the genesis wallet for this test alone.

#[path = "support/funding.rs"]
mod funding;

use std::time::Duration as StdDuration;

use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::connector::{
    DesiredInput, DesiredOutput, MakeIntentOptions, SegmentOutcome, TxStatus,
};
use moonproof_wallet::session::{ConnectedWallet, ProvingBackend};
use moonproof_wallet::FinalizedTransaction;
use serde_json::json;

use funding::{fresh_session, fund, genesis_session, genesis_shielded_token, Grant, SYNC_INTERVAL};

const NIGHT: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const SETTLE_TIMEOUT: StdDuration = StdDuration::from_secs(180);
const OFFERED_NIGHT: u128 = 2_000_000;
const WANTED_SHIELDED: u128 = 1_000;

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn balancing_a_sealed_intent_completes_the_counterparty_side_of_a_swap() {
    if require_local_dev().await.is_none() {
        return;
    }
    let genesis = genesis_session().await.expect("genesis session");
    let (token, held) = genesis_shielded_token(&genesis)
        .await
        .expect("a shielded token");
    assert!(
        held >= 2 * WANTED_SHIELDED,
        "genesis holds too little of its shielded token"
    );
    let maker = fresh_session(&genesis).unwrap();
    let taker = fresh_session(&genesis).unwrap();
    fund(
        &genesis,
        &[
            (
                &maker,
                Grant {
                    night: 5 * OFFERED_NIGHT,
                    shielded: None,
                    dust: false,
                },
            ),
            (
                &taker,
                Grant {
                    night: 50_000_000_000,
                    shielded: Some((token, 2 * WANTED_SHIELDED)),
                    dust: true,
                },
            ),
        ],
    )
    .await
    .expect("fund the maker and the taker");

    let maker = ConnectedWallet::open(maker, ProvingBackend::InProcess)
        .await
        .expect("open the maker");
    let taker = ConnectedWallet::open(taker, ProvingBackend::InProcess)
        .await
        .expect("open the taker");
    let token_hex = hex::encode(token.0 .0);
    let maker_night_before = maker.unshielded_balances().await.unwrap()[NIGHT];
    let taker_night_before = taker.unshielded_balances().await.unwrap()[NIGHT];
    let taker_token_before = taker.shielded_balances().await[&token_hex];

    let intent = maker
        .make_intent(
            &serde_json::from_value::<Vec<DesiredInput>>(json!([
                { "kind": "unshielded", "type": NIGHT, "value": OFFERED_NIGHT.to_string() },
            ]))
            .unwrap(),
            &serde_json::from_value::<Vec<DesiredOutput>>(json!([{
                "kind": "shielded",
                "type": token_hex,
                "value": WANTED_SHIELDED.to_string(),
                "recipient": maker.addresses().unwrap().shielded_address,
            }]))
            .unwrap(),
            serde_json::from_value::<MakeIntentOptions>(
                json!({ "intentId": "random", "payFees": false }),
            )
            .unwrap(),
        )
        .await
        .expect("makeIntent");
    let intent: FinalizedTransaction =
        moonproof_ledger::serialize::tagged_deserialize(intent.as_slice()).unwrap();

    let completed = taker
        .balance_sealed(intent, true)
        .await
        .expect("balanceSealedTransaction");
    taker
        .submit_transaction(completed)
        .await
        .expect("submitTransaction");

    let deadline = tokio::time::Instant::now() + SETTLE_TIMEOUT;
    let entry = loop {
        let page = taker.tx_history(0, 10).await.unwrap();
        if let Some(entry) = page.into_iter().find(|e| e.tx_status != TxStatus::Pending) {
            break entry;
        }
        assert!(tokio::time::Instant::now() < deadline, "no outcome in time");
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    };
    match &entry.tx_status {
        TxStatus::Finalized { execution_status } => assert!(
            execution_status
                .values()
                .all(|s| *s == SegmentOutcome::Success),
            "{entry:?}"
        ),
        other => panic!("expected the completed swap to land, got {other:?}"),
    }

    let deadline = tokio::time::Instant::now() + SETTLE_TIMEOUT;
    loop {
        maker.sync().await.unwrap();
        taker.sync().await.unwrap();
        let maker_token = maker
            .shielded_balances()
            .await
            .get(&token_hex)
            .copied()
            .unwrap_or(0);
        let maker_night = maker.unshielded_balances().await.unwrap()[NIGHT];
        let taker_token = taker
            .shielded_balances()
            .await
            .get(&token_hex)
            .copied()
            .unwrap_or(0);
        let taker_night = taker.unshielded_balances().await.unwrap()[NIGHT];
        // The maker receives the token and pays the NIGHT it offered;
        // the taker supplies the token and collects the NIGHT.
        if maker_token == WANTED_SHIELDED
            && maker_night == maker_night_before - OFFERED_NIGHT
            && taker_token == taker_token_before - WANTED_SHIELDED
            && taker_night == taker_night_before + OFFERED_NIGHT
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "maker holds {maker_token} of the token and {maker_night} NIGHT, \
             taker {taker_token} of the token and {taker_night} NIGHT"
        );
        tokio::time::sleep(SYNC_INTERVAL).await;
    }
}
