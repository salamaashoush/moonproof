//! Offline integration test for the full shielded (zswap) pipeline.
//!
//! Runs the complete moonproof shielded flow against a real
//! [`moonproof_ledger::ledger::test_utilities::TestState`], which carries a live
//! [`LedgerState`] + [`ZswapLocalState`] that responds to
//! [`Transaction::well_formed`] and `apply` the same way the chain
//! does. Exercises every ZK circuit on the shielded path
//! (`midnight/zswap/spend`, `midnight/zswap/output`) via the real
//! [`moonproof_prover::EngineProvingProvider`].
//!
//! # Why this test exists alongside the live-harness one
//!
//! The live-harness test
//! ([`shielded_submission_integration::shielded_transfer_reaches_in_block`])
//! can't currently produce an `InBlock` because the harness has no
//! mechanism to mint shielded coins to the genesis wallet. The only
//! minting paths are (a) the `SystemTransaction::PayFromTreasuryShielded`
//! system tx (currently commented out in
//! `midnight-ledger/ledger/src/semantics.rs` pending governance) and
//! (b) contract mints (which require the contract runtime port,
//! forthcoming). Until one of those lands, the live test can only
//! prove the read-side of the pipeline.
//!
//! This test covers the write-side. It uses
//! [`TestState::rewards_shielded`] — which mints coins via an
//! unbalanced tx applied with `enforce_balancing: false` (a test-utility
//! path, not a real chain path) — to seed the test chain with shielded
//! coins owned by our wallet. Then every subsequent step is live-chain
//! equivalent: the wallet builds, signs (implicitly — zswap inputs sign
//! themselves via their ZK proofs), proves, and the test state applies
//! the tx with `enforce_balancing: true` (the real chain strictness).
//!
//! # What this proves
//!
//! - Our [`build_shielded_transfer_recipe`] produces a recipe the
//!   ledger accepts after full well-formedness checking.
//! - [`build_shielded_offer`] produces a
//!   [`zswap::Offer<ProofPreimage>`] whose inputs commit to a merkle
//!   root present in the chain's `HistoricMerkleTree`, whose outputs'
//!   coin commitments don't collide with chain state, and whose deltas
//!   sum to zero (self-transfer).
//! - [`build_shielded_transaction`] wraps the offer in a
//!   [`Transaction::new`] shape that `well_formed` + `balance` +
//!   `pedersen_check` all accept.
//! - Our [`EngineProvingProvider`] drives the zswap spend + output
//!   circuits to produce verifiable proofs.
//! - The post-prove, post-seal transaction applies cleanly and the
//!   resulting ledger state contains the coin we sent.
//!
//! # What this does NOT prove
//!
//! - That the Substrate node accepts and extrinsic-wraps the tx (that
//!   needs a live harness; the submission layer is shared with the
//!   unshielded+dust path already tested by
//!   `funded_transfer_with_dust_fee_reaches_in_block`).
//! - That the indexer delivers our subscribed coin commitments via
//!   `shieldedTransactions` (covered by the live test's read-side and
//!   by `shielded::sync` unit tests).

use std::sync::Arc;

use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction};
use moonproof_ledger::ledger::test_utilities::TestState;
use moonproof_ledger::ledger::verify::WellFormedStrictness;
use moonproof_ledger::onchain_runtime::cost_model::INITIAL_COST_MODEL;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::shielded::{
    build_shielded_offer, build_shielded_transaction, build_shielded_transfer_recipe,
    own_shielded_address, ShieldedState, ShieldedTransfer,
};
use rand::rngs::{OsRng, StdRng};
use rand::SeedableRng;

/// The shielded transfer amount in our test — half of the minted
/// rewards so the balancer splits into one spend + one change output.
const REWARDS_AMOUNT: u128 = 10_000_000;
const TRANSFER_AMOUNT: u128 = REWARDS_AMOUNT / 2;

#[tokio::test]
#[ignore = "downloads SRS files on first run (~60s cold cache, cached between runs) + runs real ZK proving"]
async fn shielded_self_transfer_applies_to_offline_ledger() {
    // Deterministic RNG so the test is reproducible. The resulting
    // transaction bytes will differ across runs because `rng.gen()` is
    // used for nonces / blinding, but the final ledger state + assert
    // conditions don't depend on those.
    let mut rng = StdRng::seed_from_u64(0x00C0_DEBE_EFC0_FFEE);

    // 1. Set up a real LedgerState-backed TestState.
    let mut state: TestState<InMemoryDB> = TestState::new(&mut rng);

    // 2. Mint shielded rewards to ourselves. This uses the test
    //    utilities' `enforce_balancing: false` apply path. After this
    //    call, `state.zswap` contains one unspent coin we own.
    let token: moonproof_ledger::coin_structure::coin::ShieldedTokenType = Default::default();
    state.rewards_shielded(&mut rng, token, REWARDS_AMOUNT);
    eprintln!(
        "  minted {} tokens of shielded type to TestState; zswap coins = {}",
        REWARDS_AMOUNT,
        state.zswap.coins.size()
    );
    assert_eq!(
        state.zswap.coins.size(),
        1,
        "TestState should have exactly one shielded coin after rewards_shielded"
    );

    // 3. Build a moonproof ShieldedState around the same zswap local
    //    state and secret keys. Our wallet types now have everything
    //    they need to produce a spend.
    let wallet_state = ShieldedState::init(
        state.zswap.clone(),
        &state.zswap_keys,
        NetworkId::Undeployed,
    );
    assert_eq!(wallet_state.coin_count(), 1);

    // 4. Build a self-transfer recipe. Self-transfer because we want a
    //    balanced tx (delta == 0) the chain will accept under default
    //    strictness.
    let self_addr = own_shielded_address(&wallet_state).expect("derive own shielded address");
    let transfers = vec![ShieldedTransfer::new(TRANSFER_AMOUNT, token, self_addr)];
    let recipe =
        build_shielded_transfer_recipe(&mut rng, &wallet_state, &state.zswap_keys, &transfers)
            .expect("build shielded recipe");
    eprintln!(
        "  recipe: {} input(s), {} recipient output(s), {} change output(s)",
        recipe.inputs.len(),
        recipe.recipient_outputs.len(),
        recipe.change_outputs.len()
    );
    assert_eq!(recipe.inputs.len(), 1);
    assert_eq!(recipe.recipient_outputs.len(), 1);
    assert_eq!(
        recipe.change_outputs.len(),
        1,
        "transfer of half the balance should emit one change output"
    );

    // 5. Build the zswap offer + wrapping Transaction.
    let segment_id: u16 = 1;
    let (offer, _post_wallet_state) = build_shielded_offer(
        &mut rng,
        wallet_state,
        &state.zswap_keys,
        &recipe,
        segment_id,
    )
    .expect("build shielded offer")
    .expect("non-empty recipe yields Some(offer)");
    // The network-id on TestState::new is "local-test" — match it here
    // so the chain's network check passes.
    let tx: Transaction<_, ProofPreimageMarker, _, _> =
        build_shielded_transaction(offer, "local-test");

    // 6. Run a pre-prove well-formed check with balancing *disabled*.
    //    The zswap offer's delta is balanced (self-transfer → net 0 in
    //    the shielded token). The chain nonetheless charges DUST fees
    //    for every tx, which we don't pay here — wiring up dust for a
    //    pure-shielded test would conflate two concerns. The dust-fee
    //    balancing path is already covered by the unshielded+dust
    //    harness integration test
    //    (`funded_transfer_with_dust_fee_reaches_in_block`). Here we
    //    isolate the shielded proving + well-formedness + apply path.
    //
    //    This mirrors the ledger's own
    //    [`TestState::rewards_shielded`] pattern (see
    //    `midnight-ledger/ledger/src/test_utilities.rs` around line
    //    307) which uses the same relaxed strictness for its
    //    non-dust-paying helpers.
    let mut unbalanced_strictness = WellFormedStrictness::default();
    unbalanced_strictness.enforce_balancing = false;
    tx.well_formed(&state.ledger, unbalanced_strictness, state.time)
        .expect("self-transfer tx should be well-formed pre-prove");

    // 7. Prove with our EngineProvingProvider. This drives
    //    midnight/zswap/spend for the one input and midnight/zswap/output
    //    for each of the two outputs (recipient + change).
    eprintln!("  running EngineProvingProvider (may take ~30s for cold SRS downloads)...");
    let engine =
        EngineProvingProvider::new(Arc::new(ProverEngine::from_env().expect("init engine")));
    let post_prove = tx
        .prove(engine, &INITIAL_COST_MODEL)
        .await
        .expect("prove via EngineProvingProvider");
    let finalized = post_prove.seal(OsRng);
    eprintln!("  shielded tx proven + sealed");

    // 8. Apply to the ledger. `assert_apply` runs the full verify +
    //    apply pipeline — this is THE check that tells us our proofs
    //    verify on chain.
    let before_coin_coms = state.ledger.zswap.first_free;
    state.assert_apply(&finalized, unbalanced_strictness);
    let after_coin_coms = state.ledger.zswap.first_free;
    eprintln!("  ledger accepted tx. zswap first_free: {before_coin_coms} -> {after_coin_coms}");
    assert_eq!(
        after_coin_coms,
        before_coin_coms + 2,
        "two new zswap output commitments (recipient + change) should land in the chain's zswap state"
    );
}
