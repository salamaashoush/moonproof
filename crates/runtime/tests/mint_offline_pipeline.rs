//! Offline mint-call pipeline integration test — no harness needed.
//!
//! Drives [`IrExecutable<MintWitnesses>`] through
//! [`create_unproven_call_tx_from_initial_states`], asserts the
//! resulting transaction tagged-serializes round-trip, and verifies
//! the IR-driven kernel ops produce a non-empty public transcript.
//!
//! # Scope (post-Phase-4)
//!
//! The hand-written `MintExecutable` populated `next_zswap_local_state`
//! directly so the call-tx pipeline could attach a `guaranteed_coins`
//! offer to the resulting transaction. The IR-driven executor walks
//! the kernel ops correctly but does not bridge `createZswapOutput`
//! witness invocations into `CompactZswapLocalState`. Tracked in
//! `docs/IR_COVERAGE.md` under "Re-introduce host-language
//! bindings". Until that lands, the offline mint pipeline test scope
//! is the wire-format round-trip + the IR-driver-walked-kernel-ops
//! signal (non-empty public transcript).

use std::path::PathBuf;
use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_ledger::structure::Transaction;
use midnight_storage::db::InMemoryDB;
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde_json::Value;

use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, InitialStates, UnprovenCallTxOptions,
};
use moonproof_runtime::utils::ledger_utils::build_contract_deploy;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};

#[derive(Debug, Default)]
struct MintWitnesses;

impl Witnesses for MintWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapOutput" => Ok(moonproof_runtime::witnesses::WitnessResult {
                observed: Value::Array(Vec::new()),
                next_private_state: private_state.clone(),
            }),
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' for mint contract"
            ))),
        }
    }
}

fn mint_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/mint");
    p
}

fn mint_ir_path() -> PathBuf {
    let mut p = mint_fixture_root();
    p.push("runtime-ir.json");
    p
}

async fn mint_executable_with_fixture_vk() -> IrExecutable<MintWitnesses> {
    let zk_cfg = FileSystemZkConfigProvider::new(mint_fixture_root());
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("mint"))
        .await
        .expect("mint fixture's mint.verifier must load");
    IrExecutable::from_path(mint_ir_path(), Arc::new(MintWitnesses))
        .expect("mint runtime-ir.json loads")
        .with_verifier_key("mint", vk)
}

fn dummy_signing_key() -> midnight_base_crypto::signatures::SigningKey {
    midnight_base_crypto::signatures::SigningKey::from_bytes(&[0x42u8; 32])
        .expect("32 bytes parse into a SigningKey")
}

fn dummy_ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: dummy_signing_key(),
    }
}

fn wallet_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0xAA; 32])
}

fn wallet_encryption_public_key() -> EncPublicKey {
    moonproof_runtime::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY
}

fn mint_args(recipient: CoinPublicKey) -> Value {
    serde_json::json!({
        "domainSep": "01".repeat(32),
        "value": 1_000u64,
        "nonce": "02".repeat(32),
        "recipient": { "bytes": hex::encode(recipient.0) },
    })
}

fn mint_call_options(
    contract_address: midnight_coin_structure::contract::ContractAddress,
) -> UnprovenCallTxOptions {
    UnprovenCallTxOptions {
        contract_address,
        circuit_id: CircuitId::new("mint"),
        args: mint_args(wallet_coin_public_key()),
        private_state_id: None,
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        current_time: Timestamp::from_secs(0),
        fee_balancing: None,
        additional_coin_enc_public_key_mappings: None,
    }
}

#[tokio::test]
async fn mint_call_composes_into_round_trippable_tx() {
    let mut rng = StdRng::seed_from_u64(0x4D_69_6E_74); // ASCII "Mint"

    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("mint constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    let options = mint_call_options(contract_address);

    let initial = InitialStates::<Value> {
        contract_state: initial_contract_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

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

    // Public transcript must be non-empty — that's the IR-driven
    // signal that the kernel mint+claim ops were walked end-to-end.
    assert!(
        !data.result.public.public_transcript.is_empty(),
        "mint must emit a non-empty public transcript",
    );

    // Tx must round-trip through tagged_deserialize.
    let _tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("mint tx must round-trip through tagged_deserialize");
}

/// Two independent mint calls (different RNG seeds) produce
/// transactions whose tagged-serialized bytes differ.
#[tokio::test]
async fn two_independent_mint_calls_produce_distinct_tx_bytes() {
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();
    let (_, contract_address, initial_state) = build_contract_deploy(
        &mut StdRng::seed_from_u64(7),
        init.initial_contract_state.clone(),
    )
    .unwrap();

    let make_initial = || InitialStates::<Value> {
        contract_state: initial_state.clone(),
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let mut rng1 = StdRng::seed_from_u64(11);
    let mut rng2 = StdRng::seed_from_u64(12);

    let data1 = create_unproven_call_tx_from_initial_states(
        &mut rng1,
        &executable,
        make_initial(),
        mint_call_options(contract_address),
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .unwrap();
    let data2 = create_unproven_call_tx_from_initial_states(
        &mut rng2,
        &executable,
        make_initial(),
        mint_call_options(contract_address),
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .unwrap();

    assert_ne!(
        data1.tx.unproven_tx_bytes, data2.tx.unproven_tx_bytes,
        "independent rng seeds must produce distinct mint tx bytes",
    );
}

/// The mint executable's `execute_circuit` fires the
/// `createZswapOutput` witness exactly once per call, indicating the
/// IR walked the kernel-output emission path.
#[tokio::test]
async fn mint_executable_fires_create_zswap_output_witness() {
    use moonproof_runtime::executable::CircuitCallContext;

    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();

    let ctx = CircuitCallContext {
        contract_address: midnight_coin_structure::contract::ContractAddress(
            midnight_base_crypto::hash::HashOutput([0x77; 32]),
        ),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: wallet_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = executable
        .execute_circuit("mint", ctx, mint_args(wallet_coin_public_key()))
        .await
        .expect("mint circuit must execute");

    assert_eq!(
        result.private_transcript_outputs.len(),
        1,
        "createZswapOutput must fire exactly once per mint call",
    );
    assert!(
        !result.public_transcript.is_empty(),
        "kernel mint+claim ops must produce a non-empty transcript",
    );
}
