//! End-to-end test: drive the upstream `test-center/compact/schnorr.compact`
//! through the runtime-IR executor.
//!
//! Generates a real Schnorr signature with
//! [`moonproof_ledger::transient_crypto::schnorr::sign`], encodes the result into
//! the `RuntimeValue` shape the IR walker expects for the `JubJub` stdlib
//! types (`JubjubPoint` → `Object { x, y }`, signature struct →
//! `Object { announcement, response }`), and invokes the exported
//! `verifySchnorrN3` circuit. Asserts the executor returns `true` for a
//! valid signature and `false` for a tampered one.
//!
//! This exercises the seven `JubJub` native arms wired into
//! `eval_native_circuit` plus `jubjubScalarFromNative` — the new entry
//! added upstream in the Schnorr commits.

use std::collections::BTreeMap;
use std::sync::Arc;

use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::transient_crypto::curve::{EmbeddedFr, EmbeddedGroupAffine, Fr};
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};
use rand::rngs::StdRng;
use rand::SeedableRng;

#[derive(Debug, Default)]
struct NoWit;

impl Witnesses for NoWit {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &moonproof_runtime_ir::RuntimeValue,
        _private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        Err(IrDriverError::Witness(format!(
            "schnorr.compact should not invoke witness '{witness_name}'"
        )))
    }
}

fn schnorr_ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/schnorr.mpir");
    p
}

fn dummy_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0xABu8; 32]).expect("32 bytes parse")
}

fn dummy_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0u8; 32])
}

fn dummy_contract_address() -> ContractAddress {
    ContractAddress(HashOutput([0xCDu8; 32]))
}

/// Pad an `Fr` to a 32-byte LE `RuntimeValue::Bytes`.
fn fr_value(fr: Fr) -> Value {
    let mut buf = fr.as_le_bytes();
    buf.resize(32, 0);
    Value::Bytes(buf)
}

/// `EmbeddedFr` → base-field `Fr` via LE byte-string reinterpretation.
/// The Compact stdlib's `verifySchnorrN3` always reduces the response
/// again via `jubjubScalarFromNative`, so the widening here is
/// information-preserving.
fn embedded_fr_to_fr(efr: EmbeddedFr) -> Fr {
    Fr::from_le_bytes(&efr.as_le_bytes())
        .expect("EmbeddedFr fits in Fr (32-byte LE within BLS scalar range)")
}

/// `EmbeddedGroupAffine` → `Object { x: Bytes, y: Bytes }`.
fn point_value(p: EmbeddedGroupAffine) -> Value {
    let x = p.x().expect("non-identity point");
    let y = p.y().expect("non-identity point");
    let mut obj = BTreeMap::new();
    obj.insert("x".to_owned(), fr_value(x));
    obj.insert("y".to_owned(), fr_value(y));
    Value::Object(obj)
}

/// Build the `verifySchnorrN3` argument object.
fn verify_args(
    msg: &[Fr; 3],
    announcement: EmbeddedGroupAffine,
    response: Fr,
    pk: EmbeddedGroupAffine,
) -> Value {
    let mut sig = BTreeMap::new();
    sig.insert("announcement".to_owned(), point_value(announcement));
    sig.insert("response".to_owned(), fr_value(response));

    let mut top = BTreeMap::new();
    top.insert(
        "msg".to_owned(),
        Value::Array(msg.iter().copied().map(fr_value).collect()),
    );
    top.insert("sig".to_owned(), Value::Object(sig));
    top.insert("pk".to_owned(), point_value(pk));
    Value::Object(top)
}

async fn initialize_executor() -> (
    IrExecutable<NoWit>,
    moonproof_runtime::executable::InitializeResult,
) {
    let exec =
        IrExecutable::from_path(schnorr_ir_path(), Arc::new(NoWit)).expect("schnorr IR loads");
    let init = exec
        .initialize(
            ConstructorContext {
                initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
                coin_public_key: dummy_coin_public_key(),
                signing_key: dummy_signing_key(),
                time: None,
            },
            moonproof_runtime_ir::RuntimeValue::Null,
        )
        .await
        .expect("schnorr initialize succeeds (no ledger state to seed)");
    (exec, init)
}

#[tokio::test]
async fn ir_executable_schnorr_loads_and_initializes() {
    // `verifySchnorrN3` is `pure: true` so it never lands in
    // `provable_circuit_ids` (that list is for ledger-writing proofable
    // entries only). The smoke check here is the cheaper one: the IR
    // parses, names match expectations, and `initialize` succeeds.
    let exec =
        IrExecutable::from_path(schnorr_ir_path(), Arc::new(NoWit)).expect("schnorr IR loads");
    assert!(
        exec.provable_circuit_ids().is_empty(),
        "schnorr.compact is pure-only; nothing should appear in provable list"
    );
    let _ = exec
        .initialize(
            ConstructorContext {
                initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(dummy_coin_public_key()),
                coin_public_key: dummy_coin_public_key(),
                signing_key: dummy_signing_key(),
                time: None,
            },
            moonproof_runtime_ir::RuntimeValue::Null,
        )
        .await
        .expect("schnorr initialize succeeds");
}

#[tokio::test]
async fn ir_executable_schnorr_accepts_valid_signature() {
    let (exec, init) = initialize_executor().await;

    let mut rng = StdRng::seed_from_u64(0x00C0_FFEE);
    let sk: EmbeddedFr = rand::Rng::r#gen(&mut rng);
    let pk = moonproof_ledger::transient_crypto::schnorr::vk(sk);
    let msg = [Fr::from(1u64), Fr::from(2u64), Fr::from(3u64)];
    let sig = moonproof_ledger::transient_crypto::schnorr::sign(&mut rng, sk, &msg);

    // Sanity-check the Rust verify path agrees before reaching for the
    // executor — narrows blame if the executor disagrees.
    assert!(
        moonproof_ledger::transient_crypto::schnorr::verify(pk, &msg, &sig),
        "Rust-side schnorr::verify should accept the signature it just produced"
    );

    let args = verify_args(&msg, sig.announcement, embedded_fr_to_fr(sig.response), pk);

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit("verifySchnorrN3", call_ctx, args)
        .await
        .expect("verifySchnorrN3 executes (JubJub natives all wired)");
    assert_eq!(
        result.result,
        Value::Bool(true),
        "valid signature must verify to true"
    );
}

#[tokio::test]
async fn ir_executable_schnorr_rejects_tampered_signature() {
    let (exec, init) = initialize_executor().await;

    let mut rng = StdRng::seed_from_u64(0x0BAD_D00D);
    let sk: EmbeddedFr = rand::Rng::r#gen(&mut rng);
    let pk = moonproof_ledger::transient_crypto::schnorr::vk(sk);
    let msg = [Fr::from(7u64), Fr::from(11u64), Fr::from(13u64)];
    let sig = moonproof_ledger::transient_crypto::schnorr::sign(&mut rng, sk, &msg);

    // Tamper the response: add 1 in the embedded scalar field. The Compact
    // verifier reduces via `jubjubScalarFromNative` then checks the equation
    // — the tampered scalar shifts `lhs` by G, breaking equality with `rhs`.
    let tampered_response = sig.response + EmbeddedFr::from(1u64);

    let args = verify_args(
        &msg,
        sig.announcement,
        embedded_fr_to_fr(tampered_response),
        pk,
    );

    let call_ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state,
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit("verifySchnorrN3", call_ctx, args)
        .await
        .expect("verifySchnorrN3 executes even when the signature is invalid");
    assert_eq!(
        result.result,
        Value::Bool(false),
        "tampered signature must verify to false"
    );
}
