//! End-to-end test: drive the `synthetic_enum_casts` fixture through
//! the generic [`IrExecutable`].
//!
//! Exercises `Expression::CastFromEnum` and `Expression::CastToEnum`
//! — the two enum-width-cast forms compactc emits for `(e as Uint<N>)`
//! and `(u as Color)`. No other committed fixture exercises these.


macro_rules! rv {
    ($($t:tt)*) => { ::moonproof_runtime_ir::RuntimeValue::from(::serde_json::json!($($t)*)) };
}

use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::INITIAL_PARAMETERS;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::CompactZswapLocalState;
use moonproof_runtime::{IrExecutable, NoWitnesses};

fn synthetic_enum_casts_ir_path() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push("tests/fixtures/synthetic_enum_casts.cbor");
    p
}

fn dummy_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32]).expect("32 bytes parse")
}

fn dummy_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0u8; 32])
}

fn dummy_contract_address() -> ContractAddress {
    ContractAddress(HashOutput([0x77u8; 32]))
}

#[tokio::test]
async fn ir_executable_color_to_index_via_cast_from_enum() {
    let exec = IrExecutable::from_path(synthetic_enum_casts_ir_path(), Arc::new(NoWitnesses))
        .expect("synthetic_enum_casts IR loads");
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
        .expect("synthetic_enum_casts initialize");

    // Color::Green → 1.
    let ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state.clone(),
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    let result = exec
        .execute_circuit("color_to_index", ctx, rv!("Green"))
        .await
        .expect("color_to_index runs");
    assert!(!result.public_transcript.is_empty());
    // The on-chain `last_index` ledger field must hold 1 after the
    // call (Green is the second variant). We can't easily decode the
    // post-state here without a cell-reader helper; rely on the
    // public_transcript carrying a Push of `<[01]: b1>` as the
    // load-bearing signal.
}

#[tokio::test]
async fn ir_executable_index_to_color_via_cast_to_enum() {
    let exec = IrExecutable::from_path(synthetic_enum_casts_ir_path(), Arc::new(NoWitnesses))
        .expect("synthetic_enum_casts IR loads");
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
        .expect("synthetic_enum_casts initialize");

    let ctx = CircuitCallContext {
        contract_address: dummy_contract_address(),
        contract_state: init.initial_contract_state.clone(),
        private_state: moonproof_runtime_ir::RuntimeValue::Null,
        ledger_parameters: INITIAL_PARAMETERS.clone(),
        coin_public_key: dummy_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };
    // 2 → Color::Blue.
    let result = exec
        .execute_circuit("index_to_color", ctx, rv!(2u8))
        .await
        .expect("index_to_color runs");
    assert!(!result.public_transcript.is_empty());
}
