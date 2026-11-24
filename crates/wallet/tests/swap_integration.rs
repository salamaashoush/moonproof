//! Two wallets' swap halves, built with [`init_swap`], merge into one
//! transaction the chain applies.
//!
//! The genesis wallet offers a token and wants nothing back; a fresh
//! wallet with no funds at all wants that token and offers nothing.
//! Neither half balances alone. Merged, the genesis wallet's Dust pays
//! the fee, and once the transaction lands the fresh wallet holds what
//! the genesis wallet put in. One case swaps NIGHT through unshielded
//! intents, the other a shielded token through zswap offers.

use std::time::Duration as StdDuration;

use moonproof_indexer_client::HttpIndexerClient;
use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
use moonproof_node_client::SubmissionStage;
use moonproof_test_fixtures::{require_local_dev, LocalDevEndpoints};
use moonproof_wallet::session::{
    build_engine_provider, sync_wallet_fresh, ttl_from, WalletSession, WalletSessionBuilder,
};
use moonproof_wallet::shielded::{own_shielded_address, wallet_balance, ShieldedState};
use moonproof_wallet::{
    balance_dust_fee, ended_transaction_result, finalize_recipe, init_swap, serialize_finalized,
    sign_recipe, CombinedTokenTransfer, DustState, FacadeState, FeeContext,
    PendingTransactionStatus, ShieldedTokenTransfer, SubmissionWatch, SwapInputs, SwapOptions,
    TokenType, TransferSigningKeys, UnprovenTransactionRecipe, UnshieldedState,
    UnshieldedTokenTransfer,
};
use rand::rngs::OsRng;
use rand::RngCore;

const INBLOCK_TIMEOUT: StdDuration = StdDuration::from_secs(180);

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn two_unshielded_swap_halves_settle_on_chain() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let parties = Parties::open().await;
    let amount = 1_000_000;
    let mut offered = SwapInputs::default();
    offered.unshielded.insert(TokenType::new("native"), amount);
    let wanted = vec![CombinedTokenTransfer::Unshielded(vec![
        UnshieldedTokenTransfer {
            token_type: TokenType::new("native"),
            recipient: parties.taker.wallet.owner_bytes(),
            amount,
        },
    ])];

    parties.settle(&endpoints, &offered, &wanted).await;

    let taker = Box::pin(sync_wallet_fresh(&parties.taker))
        .await
        .expect("sync the taker");
    assert_eq!(
        taker
            .unshielded
            .available_balance(&TokenType::new("native")),
        amount,
        "the taker holds the NIGHT the offerer put in"
    );
}

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn two_shielded_swap_halves_settle_on_chain() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };
    let parties = Parties::open().await;
    let (token, held) = wallet_balance(&parties.offerer_state.shielded, &parties.offerer_keys())
        .into_iter()
        .map(|(token, summary)| (token, summary.available))
        .max_by_key(|(_, available)| *available)
        .expect("the genesis wallet holds shielded tokens");
    let amount = held.min(1_000);
    let mut offered = SwapInputs::default();
    offered.shielded.insert(token, amount);
    let taker_address = own_shielded_address(&ShieldedState::init_empty(
        &parties.taker.wallet.zswap_secret_keys(),
        parties.offerer_state.network_id().clone(),
    ))
    .expect("the taker's shielded address");
    let wanted = vec![CombinedTokenTransfer::Shielded(vec![
        ShieldedTokenTransfer {
            token_type: token,
            recipient: taker_address,
            amount,
        },
    ])];

    parties.settle(&endpoints, &offered, &wanted).await;

    // The indexer scans a viewing key it has not seen before from
    // genesis, so the taker's coin can show only some syncs later.
    let deadline = tokio::time::Instant::now() + INBLOCK_TIMEOUT;
    let received = loop {
        let taker = Box::pin(sync_wallet_fresh(&parties.taker))
            .await
            .expect("sync the taker");
        let received: Vec<(ShieldedTokenType, u128)> =
            wallet_balance(&taker.shielded, &parties.taker.wallet.zswap_secret_keys())
                .into_iter()
                .map(|(token, summary)| (token, summary.available))
                .collect();
        if !received.is_empty() || tokio::time::Instant::now() >= deadline {
            break received;
        }
        tokio::time::sleep(StdDuration::from_secs(3)).await;
    };
    assert_eq!(
        received,
        vec![(token, amount)],
        "the taker holds the shielded coin the offerer put in"
    );
}

/// The genesis wallet, synced, and a fresh wallet that holds nothing.
struct Parties {
    offerer: WalletSession,
    offerer_state: FacadeState,
    taker: WalletSession,
}

impl Parties {
    async fn open() -> Self {
        let (offerer, offerer_state) = Box::pin(
            WalletSessionBuilder::new()
                .network_preset("localdev")
                .expect("localdev preset")
                .genesis_test_wallet()
                .build_and_sync(),
        )
        .await
        .expect("sync the genesis wallet");
        let mut taker_seed = [0u8; 32];
        OsRng.fill_bytes(&mut taker_seed);
        let taker = WalletSessionBuilder::new()
            .network_preset("localdev")
            .expect("localdev preset")
            .seed(taker_seed.to_vec())
            .build()
            .await
            .expect("derive the taker wallet");
        Self {
            offerer,
            offerer_state,
            taker,
        }
    }

    fn offerer_keys(&self) -> moonproof_ledger::zswap::keys::SecretKeys {
        self.offerer.wallet.zswap_secret_keys()
    }

    /// Build the offerer's half from `offered` and the taker's from
    /// `wanted`, merge them, pay the fee from the offerer's Dust, and
    /// submit. Returns once the indexer reports the swap succeeded.
    async fn settle(
        &self,
        endpoints: &LocalDevEndpoints,
        offered: &SwapInputs,
        wanted: &[CombinedTokenTransfer],
    ) {
        let now = self.offerer_state.chain_tip_ts();
        let options = SwapOptions {
            ttl: ttl_from(now),
            current_time: now,
            pay_fees: false,
        };
        let network_id = self.offerer_state.network_id().clone();
        let mut rng = OsRng;

        let offerer_keys = self.offerer_keys();
        let offerer_dust = self.offerer.wallet.dust_secret_key();
        let (offer_half, offerer_booked) = init_swap(
            &mut rng,
            self.offerer_state.clone(),
            offered,
            &[],
            &TransferSigningKeys {
                shielded_secret_keys: &offerer_keys,
                dust_secret_key: &offerer_dust,
                night_signing_key: &self.offerer.wallet.signing_key,
                night_verifying_key: &self.offerer.wallet.verifying_key,
                sender_owner: self.offerer.wallet.owner_bytes(),
            },
            &options,
            1,
        )
        .expect("the genesis wallet builds its half");

        let taker_keys = self.taker.wallet.zswap_secret_keys();
        let taker_dust = self.taker.wallet.dust_secret_key();
        let taker_state = FacadeState::new(
            ShieldedState::init_empty(&taker_keys, network_id.clone()),
            UnshieldedState::empty(),
            DustState::init_empty(
                self.offerer_state.ledger_parameters().dust,
                &taker_dust,
                network_id.clone(),
            ),
            network_id.clone(),
        );
        let (take_half, _) = init_swap(
            &mut rng,
            taker_state,
            &SwapInputs::default(),
            wanted,
            &TransferSigningKeys {
                shielded_secret_keys: &taker_keys,
                dust_secret_key: &taker_dust,
                night_signing_key: &self.taker.wallet.signing_key,
                night_verifying_key: &self.taker.wallet.verifying_key,
                sender_owner: self.taker.wallet.owner_bytes(),
            },
            &options,
            2,
        )
        .expect("a wallet without funds can still ask for an output");

        let merged = offer_half
            .transaction
            .merge(&take_half.transaction)
            .expect("the halves merge");
        let label = network_id.as_str().to_owned();
        let (_, paid) = balance_dust_fee(
            &mut rng,
            offerer_booked.dust.clone(),
            &offerer_dust,
            &merged,
            &FeeContext {
                current_time: now,
                ttl: options.ttl,
                network_id: &label,
                ledger_parameters: self.offerer_state.ledger_parameters(),
            },
        )
        .expect("the genesis wallet's Dust covers the fee");
        let signed = sign_recipe(
            UnprovenTransactionRecipe { transaction: paid },
            &self.offerer.wallet.signing_key,
            &mut rng,
        )
        .expect("sign the offered inputs");
        let finalized = finalize_recipe(&signed, build_engine_provider().expect("prover"))
            .await
            .expect("prove and seal");
        let bytes = serialize_finalized(&finalized).expect("serialize");

        let mut watch = SubmissionWatch::submit(self.offerer.node.as_ref(), bytes).await;
        tokio::time::timeout(INBLOCK_TIMEOUT, watch.wait_for(SubmissionStage::InBlock))
            .await
            .expect("inclusion within the timeout")
            .expect("the node includes the merged swap");
        let end = watch.end().await;
        let indexer = HttpIndexerClient::new(&endpoints.indexer_url).expect("indexer url");
        let result =
            ended_transaction_result(&indexer, &finalized.transaction, end, INBLOCK_TIMEOUT)
                .await
                .expect("the indexer reports the swap");
        assert_eq!(
            result.status,
            PendingTransactionStatus::Success,
            "{result:?}"
        );
    }
}
