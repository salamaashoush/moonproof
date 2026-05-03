//! End-to-end constructor smoke tests for fixtures extracted from
//! the compactc example corpus (`crates/runtime-ir/tests/fixtures/extracted_*.json`).
//!
//! Each test loads the IR via [`IrExecutable`], runs `initialize`
//! against a dummy `ConstructorContext`, and asserts the constructor
//! walks to completion without surfacing an `Unimplemented` from the
//! IR-driver. Fixtures with non-trivial witnesses use a panic-stub
//! witness impl — the constructor for these contracts should not
//! invoke a witness, so the stub is never reached in a green run.
//!
//! These tests exist to surface IR shapes the committed
//! moonproof-authored fixtures don't reach, by running the IR-driver
//! against a wider slice of the upstream `compact/examples/`
//! corpus.

use std::sync::Arc;

use midnight_base_crypto::signatures::SigningKey;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, NoWitnesses, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;

fn fixture_path(name: &str) -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures");
    p.push(format!("{name}.cbor"));
    p
}

fn dummy_ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: SigningKey::from_bytes(&[0x42u8; 32]).expect("32-byte signing key"),
    }
}

/// Witnesses stub that fails loudly if the constructor invokes a
/// witness it shouldn't. Used for fixtures whose constructor body
/// is expected to be witness-free.
#[derive(Debug, Default)]
struct PanicOnWitnessInvocation;

impl Witnesses for PanicOnWitnessInvocation {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        _private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        Err(IrDriverError::Witness(format!(
            "constructor unexpectedly invoked witness '{witness_name}'"
        )))
    }
}

/// Witnesses stub for fixtures whose constructor genuinely needs a
/// secret-key style witness. Returns a constant `Bytes<32>` for
/// `private$secret_key` and surfaces an error for anything else.
#[derive(Debug, Default)]
struct ConstantSecretKeyWitness;

impl Witnesses for ConstantSecretKeyWitness {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "private$secret_key" => Ok(moonproof_runtime::witnesses::WitnessResult {
                observed: Value::String("11".repeat(32)),
                next_private_state: private_state.clone(),
            }),
            other => Err(IrDriverError::Witness(format!(
                "extracted_corpus_smoke: unexpected witness '{other}'"
            ))),
        }
    }
}

#[tokio::test]
async fn extracted_tiny_initialize_walks_without_unimplemented() {
    let exec = IrExecutable::from_path(
        fixture_path("extracted_tiny"),
        Arc::new(ConstantSecretKeyWitness),
    )
    .expect("extracted_tiny IR loads");
    // tiny's constructor takes `v: Field`. Pass a hex Field literal.
    let ctor_args = Value::String("00".repeat(32));
    exec.initialize(dummy_ctor_ctx(), ctor_args)
        .await
        .expect("extracted_tiny constructor walks without Unimplemented");
}

#[tokio::test]
async fn extracted_election_initialize_walks_without_unimplemented() {
    let exec = IrExecutable::from_path(
        fixture_path("extracted_election"),
        Arc::new(PanicOnWitnessInvocation),
    )
    .expect("extracted_election IR loads");
    exec.initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("extracted_election constructor walks without Unimplemented");
}

#[tokio::test]
async fn extracted_zerocash_initialize_walks_without_unimplemented() {
    let exec = IrExecutable::from_path(
        fixture_path("extracted_zerocash"),
        Arc::new(PanicOnWitnessInvocation),
    )
    .expect("extracted_zerocash IR loads");
    exec.initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("extracted_zerocash constructor walks without Unimplemented");
}

#[tokio::test]
async fn extracted_advanced_casts_initialize_walks_without_unimplemented() {
    let exec = IrExecutable::from_path(
        fixture_path("extracted_advanced_casts"),
        Arc::new(NoWitnesses),
    )
    .expect("extracted_advanced_casts IR loads");
    exec.initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("extracted_advanced_casts constructor walks without Unimplemented");
}

#[tokio::test]
async fn extracted_basic_bytes_initialize_walks_without_unimplemented() {
    let exec =
        IrExecutable::from_path(fixture_path("extracted_basic_bytes"), Arc::new(NoWitnesses))
            .expect("extracted_basic_bytes IR loads");
    exec.initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("extracted_basic_bytes constructor walks without Unimplemented");
}

/// Calculator's constructor pre-populates a `Map<Field, Field>` with
/// 100 entries via a runtime `for (const i of 0..100) square.insert(i,
/// i*i)` loop. Exercises Map.insert at construction time — a code
/// path the smaller fixtures didn't reach.
#[tokio::test]
async fn extracted_calculator_initialize_walks_without_unimplemented() {
    let exec = IrExecutable::from_path(fixture_path("extracted_calculator"), Arc::new(NoWitnesses))
        .expect("extracted_calculator IR loads");
    exec.initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("extracted_calculator constructor walks without Unimplemented");
}

/// `tiny.compact`'s `clear` circuit assigns
/// `authority = default<Bytes<32>>` and `value = default<Field>`,
/// which lower to `vm: ref` records carrying an
/// `Expression::Default { of_type }` payload. Exercises the
/// resolve_expr Default arm end-to-end via execute_circuit.
#[tokio::test]
async fn extracted_tiny_clear_circuit_uses_default_ref() {
    use midnight_coin_structure::contract::ContractAddress;
    use midnight_ledger::structure::INITIAL_PARAMETERS;
    use moonproof_runtime::executable::CircuitCallContext;

    let exec = IrExecutable::from_path(
        fixture_path("extracted_tiny"),
        Arc::new(ConstantSecretKeyWitness),
    )
    .expect("extracted_tiny IR loads");

    // Initialize (set state to STATE.set with authority + value).
    let init = exec
        .initialize(dummy_ctor_ctx(), Value::String("00".repeat(32)))
        .await
        .expect("tiny initialize");

    // Run `clear` against the post-init state. Tiny's clear asserts
    // the caller's pubkey == authority. Our witness returns the same
    // secret key the constructor used, so public_key(sk) == authority
    // is satisfied and clear walks through the default-ref reset
    // statements.
    let ctx = CircuitCallContext {
        contract_address: ContractAddress(midnight_base_crypto::hash::HashOutput([0x77; 32])),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: CoinPublicKey([0u8; 32]),
        tblock: midnight_base_crypto::time::Timestamp::from_secs(0),
    };
    exec.execute_circuit("clear", ctx, Value::Null)
        .await
        .expect("clear walks the Default ref reset path without Unimplemented");
}

/// Each extracted fixture's exported provable circuits have valid
/// IR shapes — the `provable_circuit_ids` accessor enumerates them
/// without panicking, and each id is non-empty. This is a cheap
/// regression guard for the IR's circuit-list parsing.
#[tokio::test]
async fn extracted_fixtures_expose_provable_circuit_ids() {
    for name in [
        "extracted_tiny",
        "extracted_election",
        "extracted_zerocash",
        "extracted_advanced_casts",
        "extracted_basic_bytes",
        "extracted_calculator",
    ] {
        let exec = IrExecutable::from_path(fixture_path(name), Arc::new(PanicOnWitnessInvocation))
            .unwrap_or_else(|e| panic!("{name} loads: {e}"));
        let ids = exec.provable_circuit_ids();
        assert!(
            !ids.is_empty(),
            "{name}: at least one provable circuit must be exposed"
        );
        for id in &ids {
            assert!(!id.as_str().is_empty(), "{name}: empty circuit id");
        }
    }
}
