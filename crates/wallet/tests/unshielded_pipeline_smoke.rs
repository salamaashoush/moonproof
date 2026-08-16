//! End-to-end build + sign + serialize pipeline for an unshielded transfer.
//!
//! Runs offline. Exercises the full
//! recipe → `build_intent` → `sign_intent` → `build_transaction` →
//! `serialize_transaction` chain with deterministic mock state, asserting the
//! type-level wiring is correct and the output is a non-empty byte blob.
//!
//! Cannot validate against an actual `LedgerState` (no chain here), but
//! catches everything between "we have a recipe" and "we have submittable
//! bytes" — the layer where a regression would silently produce malformed txs.

use moonproof_wallet::unshielded::ledger_adapter::{
    build_intent, build_transaction, serialize_transaction, sign_intent, signing_key_from_bytes,
    IntentParams,
};
use moonproof_wallet::{
    build_transfer_recipe, TokenType, TransactionCostModel, UnshieldedState, UnshieldedTransfer,
    UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta, UtxoWithMeta,
};

use moonproof_ledger::base_crypto::time::{Duration, Timestamp};

use rand::rngs::StdRng;
use rand::SeedableRng;

/// Fixed 32-byte test seed for the spender's signing key. Producing a
/// deterministic key keeps every test run reproducible.
const SPENDER_SECRET: [u8; 32] = [0x42; 32];

/// Deterministic 32-byte recipient address.
const RECIPIENT: [u8; 32] = [0xCC; 32];

fn native() -> TokenType {
    TokenType::new("native")
}

fn cost_model() -> TransactionCostModel {
    // Same overheads the TS reference uses in its unit tests.
    TransactionCostModel::new(19_314, 19_708)
}

/// Build a wallet state holding a single big native UTXO owned by the spender.
fn seed_wallet(spender_owner: [u8; 32], value: u128) -> UnshieldedState {
    let utxo = UtxoWithMeta::new(
        UnshieldedUtxo::new(UtxoId::new([0xAA; 32], 0), value, native(), spender_owner),
        UtxoMeta::new(0, false),
    );
    UnshieldedState::empty()
        .apply_update(&UnshieldedUpdate::success(vec![utxo], vec![]))
        .expect("apply seed update")
}

#[test]
fn full_pipeline_produces_non_empty_serialized_transaction() {
    let mut rng = StdRng::seed_from_u64(0xFEED_BEEF);

    // Spender keys: deterministic SigningKey + matching VerifyingKey.
    let signing_key = signing_key_from_bytes(&SPENDER_SECRET)
        .expect("32-byte secret produces a valid SigningKey");
    let verifying_key = signing_key.verifying_key();

    // Seed the wallet with a single 1_000_000-STAR native UTXO owned by the
    // spender (owner bytes = the test's well-known address — the actual
    // VerifyingKey isn't needed at the wallet-state layer).
    let state = seed_wallet([0xAB; 32], 1_000_000);

    // Build a transfer recipe: send 500 native to RECIPIENT, change back.
    let recipe = build_transfer_recipe(
        &state,
        [0xAB; 32],
        &[UnshieldedTransfer::new(500, native(), RECIPIENT)],
        native(),
        cost_model(),
    )
    .expect("balancer succeeds");
    assert_eq!(recipe.inputs.len(), 1);
    assert_eq!(recipe.recipient_outputs.len(), 1);
    assert!(
        !recipe.change_outputs.is_empty(),
        "expect change back to sender"
    );

    // Build the unshielded Intent.
    let ttl = Timestamp::from_secs(0) + Duration::from_secs(3600);
    let params = IntentParams {
        spender_verifying_key: verifying_key.clone(),
        ttl,
    };
    let intent = build_intent(&recipe, &params, &mut rng)
        .expect("build_intent succeeds")
        .expect("non-empty recipe yields Some(intent)");

    // Sign it. One input ⇒ one signing key.
    let segment_id: u16 = 1;
    let signed =
        sign_intent(intent, segment_id, &[signing_key], &mut rng).expect("sign_intent succeeds");

    // Wrap into a Transaction and serialize.
    let tx = build_transaction(signed, segment_id, "moonproof-test");
    let bytes = serialize_transaction(&tx).expect("serialize_transaction succeeds");

    assert!(
        !bytes.is_empty(),
        "serialize_transaction produced an empty buffer"
    );
    // Tagged-serialize prefixes a "midnight:" tag; we don't depend on the
    // exact tag string but a multi-byte output is a useful sanity check.
    assert!(
        bytes.len() > 16,
        "serialized tx should be more than 16 bytes; got {}",
        bytes.len()
    );
}

#[test]
fn empty_recipe_yields_no_intent() {
    // `build_intent` should short-circuit to `Ok(None)` when the recipe
    // has no inputs and no outputs — there's no transaction to construct.
    let mut rng = StdRng::seed_from_u64(1);
    let signing_key = signing_key_from_bytes(&SPENDER_SECRET).unwrap();
    let recipe = moonproof_wallet::TransferRecipe {
        inputs: vec![],
        recipient_outputs: vec![],
        change_outputs: vec![],
    };
    let params = IntentParams {
        spender_verifying_key: signing_key.verifying_key(),
        ttl: Timestamp::from_secs(0),
    };
    let intent = build_intent(&recipe, &params, &mut rng).expect("call ok");
    assert!(intent.is_none(), "empty recipe must produce None");
}

#[test]
fn sign_intent_rejects_mismatched_key_count() {
    // build_intent succeeds; sign_intent must error if signing_keys.len()
    // != inputs.len(). Catches a class of bug where the caller forgets to
    // derive a key per input (e.g., uses a single key for multi-input txs).
    let mut rng = StdRng::seed_from_u64(7);
    let signing_key = signing_key_from_bytes(&SPENDER_SECRET).unwrap();
    let verifying_key = signing_key.verifying_key();

    // Two-input wallet ⇒ two-input recipe ⇒ but we'll pass zero keys.
    let utxos = vec![
        UtxoWithMeta::new(
            UnshieldedUtxo::new(UtxoId::new([0x01; 32], 0), 200_000, native(), [0xAB; 32]),
            UtxoMeta::new(0, false),
        ),
        UtxoWithMeta::new(
            UnshieldedUtxo::new(UtxoId::new([0x02; 32], 0), 200_000, native(), [0xAB; 32]),
            UtxoMeta::new(0, false),
        ),
    ];
    let state = UnshieldedState::empty()
        .apply_update(&UnshieldedUpdate::success(utxos, vec![]))
        .unwrap();

    let recipe = build_transfer_recipe(
        &state,
        [0xAB; 32],
        // Force both inputs to be selected by asking for more than either alone.
        &[UnshieldedTransfer::new(250_000, native(), RECIPIENT)],
        native(),
        cost_model(),
    )
    .expect("recipe builds");
    assert_eq!(recipe.inputs.len(), 2, "expected balancer to pull 2 inputs");

    let ttl = Timestamp::from_secs(0) + Duration::from_secs(3600);
    let params = IntentParams {
        spender_verifying_key: verifying_key,
        ttl,
    };
    let intent = build_intent(&recipe, &params, &mut rng)
        .unwrap()
        .expect("non-empty recipe → Some(intent)");

    // Pass zero keys for two inputs — sign_intent must surface a typed error
    // rather than producing a Transaction with mismatched signatures.
    let result = sign_intent(intent, 1, &[], &mut rng);
    assert!(
        result.is_err(),
        "sign_intent should error on mismatched key count, got Ok"
    );
}
