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

use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, NoWitnesses, Witnesses};
use moonproof_runtime_ir::RuntimeValue as Value;

fn fixture_path(name: &str) -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures");
    p.push(format!("{name}.mpir"));
    p
}

fn dummy_ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
            .expect("32-byte signing key"),
        time: None,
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
                observed: Value::Bytes(vec![0x11u8; 32]),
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
    let ctor_args = Value::Bytes(vec![0u8; 32]);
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
/// `resolve_expr` Default arm end-to-end via `execute_circuit`.
#[tokio::test]
async fn extracted_tiny_clear_circuit_uses_default_ref() {
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
    use moonproof_runtime::executable::CircuitCallContext;

    let exec = IrExecutable::from_path(
        fixture_path("extracted_tiny"),
        Arc::new(ConstantSecretKeyWitness),
    )
    .expect("extracted_tiny IR loads");

    // Initialize (set state to STATE.set with authority + value).
    let init = exec
        .initialize(dummy_ctor_ctx(), Value::Bytes(vec![0u8; 32]))
        .await
        .expect("tiny initialize");

    // Run `clear` against the post-init state. Tiny's clear asserts
    // the caller's pubkey == authority. Our witness returns the same
    // secret key the constructor used, so public_key(sk) == authority
    // is satisfied and clear walks through the default-ref reset
    // statements.
    let ctx = CircuitCallContext {
        contract_address: ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput(
            [0x77; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: CoinPublicKey([0u8; 32]),
        tblock: moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    };
    exec.execute_circuit("clear", ctx, Value::Null)
        .await
        .expect("clear walks the Default ref reset path without Unimplemented");
}

// =============================================================================
// Map / Set / MerkleTree / HistoricMerkleTree ledger-shape coverage.
//
// Each fixture exposes a single `test` circuit whose body asserts
// the upstream-defined semantics inline (insert, lookup, member,
// remove, isFull, resetToDefault, etc). Running the circuit through
// the IR executor is the validation: if the assertions inside fail,
// `execute_circuit` returns Err. Successfully completing the
// circuit means every Map/Set/MerkleTree primitive walked correctly.

async fn run_test_circuit_for(fixture: &str) {
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
    use moonproof_runtime::executable::CircuitCallContext;

    let exec = IrExecutable::from_path(fixture_path(fixture), Arc::new(NoWitnesses))
        .unwrap_or_else(|e| panic!("{fixture} IR loads: {e}"));
    let init = exec
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap_or_else(|e| panic!("{fixture} initialize: {e:?}"));
    let ctx = CircuitCallContext {
        contract_address: ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput(
            [0xa0; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: CoinPublicKey([0u8; 32]),
        tblock: moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    };
    exec.execute_circuit("test", ctx, Value::Null)
        .await
        .unwrap_or_else(|e| panic!("{fixture} `test` circuit asserts pass: {e:?}"));
}

/// `Set<Field>` ledger — full insert / member / remove /
/// resetToDefault cycle.
#[tokio::test]
async fn extracted_set_field_runs_full_test_circuit() {
    run_test_circuit_for("extracted_set_field").await;
}

/// `Map<Field, Field>` ledger — insert / lookup / member / remove /
/// resetToDefault cycle.
#[tokio::test]
async fn extracted_map_field_field_runs_full_test_circuit() {
    run_test_circuit_for("extracted_map_field_field").await;
}

/// `MerkleTree<N, Field>` ledger — insertHash / insertHashIndex /
/// insertIndex / insertIndexDefault / isFull / resetToDefault, plus
/// checkRoot against a path-derived digest.
#[tokio::test]
async fn extracted_merkletree_field_runs_full_test_circuit() {
    run_test_circuit_for("extracted_merkletree_field").await;
}

/// `HistoricMerkleTree<N, Field>` ledger — same op surface as
/// `MerkleTree` plus `resetHistory`.
#[tokio::test]
async fn extracted_historicmerkletree_field_runs_full_test_circuit() {
    run_test_circuit_for("extracted_historicmerkletree_field").await;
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
        "extracted_map_field_field",
        "extracted_set_field",
        "extracted_merkletree_field",
        "extracted_historicmerkletree_field",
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
