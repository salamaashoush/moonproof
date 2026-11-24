//! A [`ConnectedWallet`] answers the dApp connector surface end to end
//! against the local harness: what it builds lands, and its history
//! reports the outcome.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::connector::{
    DesiredInput, DesiredOutput, HistoryEntry, MakeIntentOptions, TxStatus,
};
use moonproof_wallet::session::{
    build_engine_provider, ttl_from, ConnectedWallet, ProvingBackend, WalletSessionBuilder,
};
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    finalize_recipe, init_swap, CombinedTokenTransfer, DustState, FacadeState,
    FinalizedTransaction, SwapInputs, SwapOptions, TransferSigningKeys, UnshieldedState,
    UnshieldedTokenTransfer, Wallet,
};
use serde_json::json;

const SETTLE_TIMEOUT: StdDuration = StdDuration::from_secs(180);
const NIGHT: &str = "0000000000000000000000000000000000000000000000000000000000000000";

async fn genesis() -> Arc<ConnectedWallet> {
    let session = WalletSessionBuilder::new()
        .network_preset("localdev")
        .expect("localdev preset")
        .genesis_test_wallet()
        .build()
        .await
        .expect("connect the genesis wallet");
    ConnectedWallet::open(session, ProvingBackend::InProcess)
        .await
        .expect("sync the genesis wallet")
}

/// The first history entry once it has left flight.
async fn settled(wallet: &ConnectedWallet) -> HistoryEntry {
    let deadline = tokio::time::Instant::now() + SETTLE_TIMEOUT;
    loop {
        let page = wallet.tx_history(0, 10).await.unwrap();
        if let Some(entry) = page.into_iter().next() {
            if entry.tx_status != TxStatus::Pending {
                return entry;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "no outcome in time");
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    }
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn a_transfer_it_makes_lands_and_is_finalized_in_its_history() {
    if require_local_dev().await.is_none() {
        return;
    }
    let wallet = genesis().await;
    let addresses = wallet.addresses().unwrap();
    assert!(addresses.dust_address.starts_with("mn_dust_undeployed1"));
    assert!(wallet.unshielded_balances().await.unwrap()[NIGHT] > 0);
    assert!(wallet.dust_balance().await.balance > 0);
    let recipient = Wallet::from_hex_seed(
        "000000000000000000000000000000000000000000000000000000000000000d",
        moonproof_wallet::NetworkId::Undeployed,
    )
    .unwrap()
    .bech32_address;
    let outputs: Vec<DesiredOutput> = serde_json::from_value(json!([{
        "kind": "unshielded", "type": NIGHT, "value": "1000000", "recipient": recipient,
    }]))
    .unwrap();

    let tx = wallet
        .make_transfer(&outputs, true)
        .await
        .expect("makeTransfer");
    wallet
        .submit_transaction(tx)
        .await
        .expect("submitTransaction");

    let entry = settled(&wallet).await;
    match entry.tx_status {
        TxStatus::Finalized { execution_status } => {
            assert!(!execution_status.is_empty());
            assert!(execution_status
                .values()
                .all(|s| *s == moonproof_wallet::connector::SegmentOutcome::Success));
        }
        other => panic!("expected a finalized transfer, got {other:?}"),
    }
}

/// The wallet's `makeIntent` half offers NIGHT, a fresh wallet's half
/// asks for it, and `balanceSealedTransaction` pays for the merged swap.
#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn its_make_intent_half_settles_once_merged_and_balanced() {
    if require_local_dev().await.is_none() {
        return;
    }
    let wallet = genesis().await;
    let offer = wallet
        .make_intent(
            &serde_json::from_value::<Vec<DesiredInput>>(json!([
                { "kind": "unshielded", "type": NIGHT, "value": "2000000" },
            ]))
            .unwrap(),
            &[],
            serde_json::from_value::<MakeIntentOptions>(
                json!({ "intentId": "random", "payFees": false }),
            )
            .unwrap(),
        )
        .await
        .expect("makeIntent");
    let offer: FinalizedTransaction =
        moonproof_ledger::serialize::tagged_deserialize(offer.as_slice()).unwrap();

    let offered_at: Vec<u16> = match &offer {
        moonproof_ledger::ledger::structure::Transaction::Standard(stx) => {
            stx.intents.keys().collect()
        }
        moonproof_ledger::ledger::structure::Transaction::ClaimRewards(_) => Vec::new(),
    };
    let taker_segment = if offered_at.contains(&1) { 2 } else { 1 };
    let synced = wallet.facade().await;
    let network = synced.network_id().clone();
    let taker = Wallet::from_seed(&[0x6B; 32], network.clone()).unwrap();
    let taker_keys = taker.zswap_secret_keys();
    let taker_dust = taker.dust_secret_key();
    let now = synced.chain_tip_ts();
    let (take, _) = init_swap(
        &mut rand::rngs::OsRng,
        FacadeState::new(
            ShieldedState::init_empty(&taker_keys, network.clone()),
            UnshieldedState::empty(),
            DustState::init_empty(
                synced.ledger_parameters().dust,
                &taker_dust,
                network.clone(),
            ),
            network,
        ),
        &SwapInputs::default(),
        &[CombinedTokenTransfer::Unshielded(vec![
            UnshieldedTokenTransfer {
                token_type: moonproof_wallet::TokenType::new("native"),
                recipient: taker.owner_bytes(),
                amount: 2_000_000,
            },
        ])],
        &TransferSigningKeys {
            shielded_secret_keys: &taker_keys,
            dust_secret_key: &taker_dust,
            night_signing_key: &taker.signing_key,
            night_verifying_key: &taker.verifying_key,
            sender_owner: taker.owner_bytes(),
        },
        &SwapOptions {
            ttl: ttl_from(now),
            current_time: now,
            pay_fees: false,
        },
        taker_segment,
    )
    .expect("the taker's half");
    let take = finalize_recipe(&take, build_engine_provider().unwrap())
        .await
        .expect("prove the taker's half")
        .transaction;
    let merged = offer
        .merge(&take)
        .expect("the halves sit at different segments");

    let paid = wallet
        .balance_sealed(merged, true)
        .await
        .expect("balanceSealedTransaction");
    wallet
        .submit_transaction(paid)
        .await
        .expect("submitTransaction");

    let entry = settled(&wallet).await;
    assert!(
        matches!(entry.tx_status, TxStatus::Finalized { .. }),
        "{entry:?}"
    );
}
