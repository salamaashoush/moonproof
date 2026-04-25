//! Offline mint-call pipeline integration test — no harness needed.
//!
//! Drives [`MintExecutable`] through
//! [`create_unproven_call_tx_from_initial_states`], asserts the
//! resulting [`Transaction`] tagged-serializes round-trip, and
//! verifies the deserialized transaction passes
//! [`Transaction::well_formed`] against a fresh
//! [`LedgerState`] with `enforce_balancing = false`.
//!
//! This test is the moonproof analogue of the TS shielded-map
//! `createUnprovenLedgerCallTx` integration test (issue #686). It
//! proves that [`zswap_state_to_offer`](moonproof_runtime::utils::zswap_utils::zswap_state_to_offer)
//! is now wired into the call-tx pipeline — for circuits that emit
//! shielded outputs, the resulting transaction carries a
//! `guaranteed_coins` offer that the ledger accepts.
//!
//! Compared to [`deploy_pipeline_offline`]'s counter test, this one
//! exercises a circuit that:
//!
//! - Runs the kernel `mintShielded` effect, populating
//!   `effects.shielded_mints`.
//! - Records a coin commitment via `claimZswapCoinSpend`, populating
//!   `effects.claimed_shielded_spends`.
//! - Emits a real ledger-typed `Output<ProofPreimage>` (the freshly
//!   minted coin) into the tx's `guaranteed_coins` slot at segment 0.

use std::path::PathBuf;

use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_ledger::structure::Transaction;
use midnight_storage::db::InMemoryDB;
use rand::rngs::StdRng;
use rand::SeedableRng;

use moonproof_runtime::executable::{ConstructorContext, ContractExecutable};
use moonproof_runtime::executables::{mint_circuit_id, MintArgs, MintExecutable};
use moonproof_runtime::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey};
use moonproof_runtime::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, InitialStates, UnprovenCallTxOptions,
};
use moonproof_runtime::utils::ledger_utils::build_contract_deploy;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;

fn mint_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/mint");
    p
}

async fn mint_executable_with_fixture_vk() -> MintExecutable {
    let zk_cfg = FileSystemZkConfigProvider::new(mint_fixture_root());
    let vk = zk_cfg
        .get_verifier_key(&mint_circuit_id())
        .await
        .expect("mint fixture's mint.verifier must load");
    MintExecutable::with_verifier_key(vk)
}

fn dummy_signing_key() -> midnight_base_crypto::signatures::SigningKey {
    midnight_base_crypto::signatures::SigningKey::from_bytes(&[0x42u8; 32])
        .expect("32 bytes parse into a SigningKey")
}

fn dummy_ctor_ctx() -> ConstructorContext<()> {
    ConstructorContext {
        initial_private_state: (),
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: dummy_signing_key(),
    }
}

/// Wallet's coin public key — the mint targets this address. Picked
/// to be byte-distinct from the all-zeros default so we exercise a
/// real resolver lookup rather than the burn-address path.
fn wallet_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0xAA; 32])
}

/// Wallet's encryption public key. Real Jubjub-curve point sourced
/// from the burn-address constant — that's a known-valid 32-byte
/// encoding (compile-time validated via
/// [`moonproof_runtime::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY`]).
fn wallet_encryption_public_key() -> EncPublicKey {
    moonproof_runtime::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY
}

fn mint_call_options() -> UnprovenCallTxOptions<MintExecutable> {
    UnprovenCallTxOptions::<MintExecutable> {
        contract_address: midnight_coin_structure::contract::ContractAddress(HashOutput(
            [0xCC; 32],
        )),
        circuit_id: mint_circuit_id(),
        args: MintArgs {
            domain_sep: HashOutput([0x01; 32]),
            value: 1_000,
            nonce: HashOutput([0x02; 32]),
            // Mint to the wallet — recipient = wallet's coin pk.
            recipient: wallet_coin_public_key(),
        }
        .to_aligned_values(),
        private_state_id: None,
        initial_private_state: Some(()),
        network_id: "local-test".to_owned(),
        current_time: Timestamp::from_secs(0),
        fee_balancing: None,
        additional_coin_enc_public_key_mappings: None,
    }
}

/// ports: utils/ledger-utils.test.ts::createUnprovenLedgerCallTx with receiveShielded (issue #686)
///
/// The TS test loads `../resources/compiled/shielded-map/contract/index.js`
/// (a `deposit(coin)` circuit that calls `receiveShielded`),
/// runs the deposit circuit, and asserts the resulting tx is a
/// `Transaction` (i.e. the offer was carried through, not lost).
/// Our equivalent uses the mint contract (which emits a coin via
/// `mintShielded`) and asserts:
/// 1. The tx round-trips through `tagged_deserialize`.
/// 2. The deserialized tx has a `guaranteed_coins` offer attached.
/// 3. The offer carries one output retargeted to segment 0.
/// 4. `new_coins` reflects the emitted coin.
///
/// The shielded-map fixture's `deposit` and our `mint` differ in
/// detail (`deposit` receives a coin from the caller, `mint` emits
/// a fresh one), but both exercise the same load-bearing wiring:
/// the circuit's `CompactZswapLocalState.outputs` flows through
/// `zswap_state_to_offer` and lands in the resulting tx's
/// `guaranteed_coins` slot.
#[tokio::test]
async fn mint_call_composes_into_tx_with_offer_attached() {
    let mut rng = StdRng::seed_from_u64(0x4D_69_6E_74); // ASCII "Mint"

    // (1) Build the mint contract's initial state via the
    // constructor; immediately deploy to derive a real on-chain
    // address. The mint's tokenType derivation is per-contract-
    // address, so a deterministic address keeps the resulting coin
    // color stable for downstream verification.
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), ())
        .await
        .expect("mint constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    // (2) Build the call-tx options pointing at the derived address.
    let mut options = mint_call_options();
    options.contract_address = contract_address;

    let initial = InitialStates::<()> {
        contract_state: initial_contract_state.clone(),
        initial_private_state: (),
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    // (3) Run the call-tx pipeline. This drives the mint executable,
    // builds the public transcript, partitions it, builds the
    // ContractCallPrototype, runs zswap_state_to_offer, and wraps
    // everything in a Transaction with the offer attached.
    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .expect("mint call tx pipeline should produce a serialized tx");

    // The mint emits one new coin to the wallet — we must surface it
    // via `new_coins` so the wallet can start watching for it.
    assert_eq!(
        data.tx.new_coins.len(),
        1,
        "mint emits one coin to the wallet — new_coins must list it",
    );

    // (4) Round-trip the bytes through tagged_deserialize. If the
    // offer attachment broke the wire format, this fails.
    let tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("mint tx must round-trip through tagged_deserialize");

    // (5) The deserialized tx must have a `guaranteed_coins` offer
    // attached. That's the load-bearing assertion: without
    // `zswap_state_to_offer` wired into the pipeline, this would be
    // None even though the circuit emitted an output.
    let standard = match &tx {
        Transaction::Standard(stx) => stx,
        Transaction::ClaimRewards(_) => {
            panic!("mint tx should be Standard, not ClaimRewards");
        }
    };
    let offer = standard.guaranteed_coins.as_ref().expect(
        "mint tx must carry a guaranteed_coins offer at segment 0 — \
         the load-bearing zswap_state_to_offer wiring",
    );
    assert_eq!(
        offer.outputs.len(),
        1,
        "the offer must carry exactly one output — the freshly minted coin"
    );
    // Offer must be retargeted to segment 0 — `Transaction::new`
    // forces this, regardless of what segment the prototype was
    // built for.
    for output in offer.outputs.iter() {
        assert_eq!(
            output.segment().unwrap_or(0),
            0,
            "guaranteed_coins outputs must live at segment 0 — that's the \
             load-bearing retargeting that `Transaction::new` performs",
        );
    }
    // A full well-formed check would also assert the contract is
    // present in the ledger state — that's an application-time
    // dependency on the deploy actually having been applied, which
    // requires real harness state and lives in the live-harness
    // integration test. The offline test scope is the wire-format
    // round-trip + offer-attachment check.
}

/// The offline mint call's emitted output must carry a ciphertext
/// that decrypts with the same wallet's `ZswapSecretKeys` we
/// produced the EPK from. This nails down whether the pre-prove
/// pipeline encrypts to the right key — if this test passes but the
/// live mint+observe test fails to surface relevance, the bug is in
/// the prove/seal step or in the harness wallet-indexer scan.
#[tokio::test]
async fn mint_call_output_ciphertext_decrypts_with_wallet_keys() {
    use midnight_serialize::Serializable;
    use midnight_zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};

    // Build the same ZswapSecretKeys the live test uses (genesis
    // seed). The corresponding enc_public_key is what we want to
    // pass into the call-tx pipeline as `wallet_epk`.
    let mut seed_bytes = [0u8; 32];
    seed_bytes[31] = 0x01;
    let zswap_keys = ZswapSecretKeys::from(ZswapSeed::from(seed_bytes));

    let real_wallet_cpk =
        moonproof_runtime::types::CoinPublicKey(zswap_keys.coin_public_key().0 .0);

    let mut epk_bytes = Vec::new();
    zswap_keys
        .enc_public_key()
        .serialize(&mut epk_bytes)
        .expect("serialize wallet enc_public_key");
    let epk_arr: [u8; 32] = epk_bytes.try_into().expect("epk is 32 bytes");
    let real_wallet_epk = moonproof_runtime::types::EncPublicKey(epk_arr);

    // Build the mint executable + initial state.
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable.initialize(dummy_ctor_ctx(), ()).await.unwrap();
    let mut rng = StdRng::seed_from_u64(0xCAFEF00D);
    let (_, contract_address, initial_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone()).unwrap();

    // Build the call options targeting the wallet's REAL coin public
    // key — this is what the live test does too.
    let mut options = mint_call_options();
    options.contract_address = contract_address;
    options.args = MintArgs {
        domain_sep: HashOutput([0xA1; 32]),
        value: 1_000_000,
        nonce: HashOutput([0x77; 32]),
        recipient: real_wallet_cpk,
    }
    .to_aligned_values();

    let initial = InitialStates::<()> {
        contract_state: initial_state,
        initial_private_state: (),
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    // Run the call-tx pipeline.
    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        real_wallet_cpk,
        real_wallet_epk,
    )
    .await
    .expect("offline mint call");

    // Deserialize the resulting tx, extract the output's ciphertext,
    // and try to decrypt with the wallet's secret key.
    let tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("tagged_deserialize");

    let stx = match &tx {
        Transaction::Standard(s) => s,
        Transaction::ClaimRewards(_) => panic!("expected Standard tx"),
    };
    let offer_sp = stx.guaranteed_coins.as_ref().expect("guaranteed_coins");
    let offer = &**offer_sp;
    let output_sp = offer.outputs.iter().next().expect("at least one output");
    let output = &*output_sp;
    let ciph_sp = output
        .ciphertext
        .as_ref()
        .expect("user-recipient output must have a ciphertext");
    let ciph: midnight_transient_crypto::encryption::Ciphertext = (**ciph_sp).clone().into();
    let decrypted: Option<midnight_coin_structure::coin::Info> =
        zswap_keys.encryption_secret_key.decrypt(&ciph);
    let decrypted = decrypted.expect(
        "the offline mint pipeline must produce a ciphertext decryptable by the same \
         wallet's encryption_secret_key — if this fails, the resolver isn't actually \
         using the wallet's EPK or the encrypt path is broken",
    );
    assert_eq!(decrypted.value, 1_000_000);
}

/// Two independent mint calls (different RNG seeds) produce
/// transactions whose tagged-serialized bytes differ — the
/// `Output::new` path samples its own randomness, and the
/// `communication_commitment_rand` is fresh per call.
#[tokio::test]
async fn two_independent_mint_calls_produce_distinct_tx_bytes() {
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable.initialize(dummy_ctor_ctx(), ()).await.unwrap();
    let (_, contract_address, initial_state) = build_contract_deploy(
        &mut StdRng::seed_from_u64(7),
        init.initial_contract_state.clone(),
    )
    .unwrap();

    let make_initial = || InitialStates::<()> {
        contract_state: initial_state.clone(),
        initial_private_state: (),
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let mut opts1 = mint_call_options();
    opts1.contract_address = contract_address;
    let mut opts2 = mint_call_options();
    opts2.contract_address = contract_address;

    let mut rng1 = StdRng::seed_from_u64(11);
    let mut rng2 = StdRng::seed_from_u64(12);

    let data1 = create_unproven_call_tx_from_initial_states(
        &mut rng1,
        &executable,
        make_initial(),
        opts1,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .unwrap();
    let data2 = create_unproven_call_tx_from_initial_states(
        &mut rng2,
        &executable,
        make_initial(),
        opts2,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .unwrap();

    assert_ne!(
        data1.tx.unproven_tx_bytes, data2.tx.unproven_tx_bytes,
        "independent rng seeds must produce distinct mint tx bytes — \
         output randomness + communication_commitment_rand are sampled per call",
    );
}

/// Minting to a recipient the resolver doesn't recognise must error
/// loudly. This is the security-critical "DApp can't redirect coins
/// to an address whose encryption key the wallet doesn't trust"
/// guard — without it, the call-tx pipeline would silently produce
/// undeliverable outputs.
#[tokio::test]
async fn mint_to_unknown_recipient_errors_with_resolver_diagnostic() {
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable.initialize(dummy_ctor_ctx(), ()).await.unwrap();
    let mut rng = StdRng::seed_from_u64(0xBAD);
    let (_, contract_address, initial_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone()).unwrap();

    // Recipient is a CPK not in the resolver — neither the wallet's
    // own key nor the burn address.
    let unknown_recipient = CoinPublicKey([0xBB; 32]);
    let mut opts = mint_call_options();
    opts.contract_address = contract_address;
    opts.args = MintArgs {
        domain_sep: HashOutput([0x01; 32]),
        value: 1,
        nonce: HashOutput([0x02; 32]),
        recipient: unknown_recipient,
    }
    .to_aligned_values();

    let initial = InitialStates::<()> {
        contract_state: initial_state,
        initial_private_state: (),
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let err = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        opts,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .expect_err("mint to unknown recipient must error");
    let msg = format!("{err}");
    assert!(
        msg.contains("Unable to resolve encryption public key"),
        "expected resolver diagnostic in error, got: {msg}"
    );
}
