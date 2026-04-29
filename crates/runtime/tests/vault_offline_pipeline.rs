//! Offline vault-call pipeline integration tests — no harness needed.
//!
//! Drive the IR-driven `IrExecutable<VaultWitnesses>` through the
//! call-tx pipeline for `deposit` and `withdraw`. Asserts:
//!
//! 1. `deposit` — the call-tx pipeline runs end-to-end, the resulting
//!    tx bytes round-trip through `tagged_deserialize`, and the
//!    public transcript is non-empty (evidence the IR walked the
//!    kernel `receiveShielded` ops).
//! 2. `withdraw` — `execute_circuit` succeeds, fires the
//!    `createZswapInput` and `createZswapOutput` witnesses, and emits
//!    a non-empty public transcript covering the `sendShielded`
//!    kernel-spend path.
//!
//! # Scope (post-Phase-4)
//!
//! Same caveat as the mint test: the IR-driven executor doesn't
//! bridge `createZswapInput`/`createZswapOutput` witness invocations
//! into `CompactZswapLocalState`, so `next_zswap_local_state` is
//! empty post-call. Tracked under "Re-introduce host-language
//! bindings" in `docs/IR_COVERAGE.md`.

use std::path::PathBuf;
use std::sync::Arc;

use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_ledger::structure::Transaction;
use midnight_storage::db::InMemoryDB;
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde_json::Value;

use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, InitialStates, UnprovenCallTxOptions,
};
use moonproof_runtime::utils::ledger_utils::build_contract_deploy;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};

#[derive(Debug, Default)]
struct VaultWitnesses;

impl Witnesses for VaultWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        match witness_name {
            "createZswapInput" | "createZswapOutput" => {
                Ok(moonproof_runtime::witnesses::WitnessResult {
                    observed: Value::Array(Vec::new()),
                    next_private_state: private_state.clone(),
                })
            }
            other => Err(IrDriverError::Witness(format!(
                "unexpected witness '{other}' for vault contract"
            ))),
        }
    }
}

fn vault_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/vault");
    p
}

fn vault_ir_path() -> PathBuf {
    let mut p = vault_fixture_root();
    p.push("runtime-ir.json");
    p
}

async fn vault_executable_with_fixture_vks() -> IrExecutable<VaultWitnesses> {
    let zk_cfg = FileSystemZkConfigProvider::new(vault_fixture_root());
    let dep_vk = zk_cfg
        .get_verifier_key(&CircuitId::new("deposit"))
        .await
        .expect("vault fixture deposit.verifier must load");
    let wit_vk = zk_cfg
        .get_verifier_key(&CircuitId::new("withdraw"))
        .await
        .expect("vault fixture withdraw.verifier must load");
    let mut keys = std::collections::HashMap::new();
    keys.insert("deposit".to_string(), dep_vk);
    keys.insert("withdraw".to_string(), wit_vk);
    IrExecutable::from_path(vault_ir_path(), Arc::new(VaultWitnesses))
        .expect("vault runtime-ir.json loads")
        .with_verifier_keys(keys)
}

fn dummy_signing_key() -> midnight_base_crypto::signatures::SigningKey {
    midnight_base_crypto::signatures::SigningKey::from_bytes(&[0xAB; 32])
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

fn sample_coin_json() -> Value {
    serde_json::json!({
        "nonce": "33".repeat(32),
        "color": "00".repeat(32),
        "value": 1_500u64,
    })
}

#[tokio::test]
async fn deposit_call_runs_end_to_end_and_tx_round_trips() {
    let mut rng = StdRng::seed_from_u64(0x44_45_50); // ASCII "DEP"

    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    let initial = InitialStates::<Value> {
        contract_state: initial_contract_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let options = UnprovenCallTxOptions {
        contract_address,
        circuit_id: CircuitId::new("deposit"),
        args: sample_coin_json(),
        private_state_id: None,
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        current_time: Timestamp::from_secs(0),
        fee_balancing: None,
        additional_coin_enc_public_key_mappings: None,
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
    .expect("vault deposit call tx pipeline should compose cleanly");

    assert!(
        !data.result.public.public_transcript.is_empty(),
        "deposit must produce a non-empty public transcript (kernel receiveShielded)"
    );

    let _tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("vault deposit tx must round-trip through tagged_deserialize");
}

#[tokio::test]
async fn withdraw_executes_and_fires_zswap_witnesses() {
    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");

    let qcoin_value: u64 = 1_500;
    let args = serde_json::json!({
        "qcoin": {
            "nonce": "33".repeat(32),
            "color": "00".repeat(32),
            "value": qcoin_value,
            "mt_index": 0u64,
        },
        "recipient": { "bytes": hex::encode(wallet_coin_public_key().0) },
        "value": qcoin_value, // full withdrawal — no change
    });

    let ctx = CircuitCallContext {
        contract_address: midnight_coin_structure::contract::ContractAddress(HashOutput(
            [0xEE; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: wallet_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = executable
        .execute_circuit("withdraw", ctx, args)
        .await
        .expect("withdraw must execute");

    // Full-value withdraw fires createZswapInput + createZswapOutput
    // (no change-back). 2 private-transcript entries minimum.
    assert!(
        result.private_transcript_outputs.len() >= 2,
        "withdraw must fire at least the input + output zswap witnesses"
    );
    assert!(
        !result.public_transcript.is_empty(),
        "kernel sendShielded ops must produce a non-empty transcript"
    );
}

#[tokio::test]
async fn withdraw_partial_fires_extra_change_witness() {
    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");

    let args = serde_json::json!({
        "qcoin": {
            "nonce": "55".repeat(32),
            "color": "cc".repeat(32),
            "value": 2_000u64,
            "mt_index": 9u64,
        },
        "recipient": { "bytes": "11".repeat(32) },
        "value": 750u64, // partial — change is 1_250
    });

    let ctx = CircuitCallContext {
        contract_address: midnight_coin_structure::contract::ContractAddress(HashOutput(
            [0xEE; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: wallet_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = executable
        .execute_circuit("withdraw", ctx, args)
        .await
        .expect("partial withdraw must execute");

    // Partial withdraw fires the input witness once and the output
    // witness twice (recipient + change). At least 3 private-
    // transcript entries.
    assert!(
        result.private_transcript_outputs.len() >= 3,
        "partial withdraw must fire input + recipient-output + change-output witnesses, got {}",
        result.private_transcript_outputs.len()
    );
}
