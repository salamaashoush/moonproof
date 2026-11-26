//! Offline vault-call pipeline integration tests — no harness needed.
//!
//! Drive the IR-driven `IrExecutable<VaultWitnesses>` through the
//! call-tx pipeline for `deposit` and `withdraw`. Asserts:
//!
//! 1. `deposit` — the call-tx pipeline runs end-to-end, the resulting
//!    tx carries a `guaranteed_coins` offer holding the contract-
//!    owned output, and `new_coins` is empty (the deposit's output
//!    is contract-recipient, not user-recipient).
//! 2. `withdraw` with a non-empty `inputs` list — the pipeline
//!    correctly **errors** when `zswap_chain_state_bytes` is empty,
//!    surfacing the missing `ContractInputContext` diagnostic. This
//!    is the load-bearing claim that the call-tx pipeline DOES try
//!    to anchor inputs against a chain state.
//! 3. `withdraw` (direct `execute_circuit`) — fires the
//!    `createZswapInput` + `createZswapOutput` witnesses, and the
//!    resulting `next_zswap_local_state` carries one input + one
//!    (or two, for the partial case) typed outputs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::Transaction;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::executable::{CircuitCallContext, ConstructorContext};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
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
    p.push("runtime-ir.cbor");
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
        .expect("vault runtime-ir.cbor loads")
        .with_verifier_keys(keys)
}

fn dummy_signing_key() -> moonproof_ledger::signatures::SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0xAB; 32])
        .expect("32 bytes parse into a SigningKey")
}

fn dummy_ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: dummy_signing_key(),
        time: None,
    }
}

fn wallet_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0xAA; 32])
}

fn wallet_encryption_public_key() -> EncPublicKey {
    moonproof_contracts::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY
}

fn sample_coin_json() -> Value {
    let mut obj = BTreeMap::new();
    obj.insert("nonce".to_string(), Value::Bytes(vec![0x33u8; 32]));
    obj.insert("color".to_string(), Value::Bytes(vec![0u8; 32]));
    obj.insert("value".to_string(), Value::Int(1_500));
    Value::Object(obj)
}

fn build_withdraw_args(
    qcoin_nonce: [u8; 32],
    qcoin_color: [u8; 32],
    qcoin_value: u64,
    qcoin_mt_index: u64,
    recipient_pk: [u8; 32],
    value: u128,
) -> Value {
    let mut qcoin = BTreeMap::new();
    qcoin.insert("nonce".to_string(), Value::Bytes(qcoin_nonce.to_vec()));
    qcoin.insert("color".to_string(), Value::Bytes(qcoin_color.to_vec()));
    qcoin.insert("value".to_string(), Value::Int(i128::from(qcoin_value)));
    qcoin.insert(
        "mt_index".to_string(),
        Value::Int(i128::from(qcoin_mt_index)),
    );
    let mut recipient = BTreeMap::new();
    recipient.insert("bytes".to_string(), Value::Bytes(recipient_pk.to_vec()));
    let mut obj = BTreeMap::new();
    obj.insert("qcoin".to_string(), Value::Object(qcoin));
    obj.insert("recipient".to_string(), Value::Object(recipient));
    let value = i128::try_from(value).expect("withdraw value fits in i128");
    obj.insert("value".to_string(), Value::Int(value));
    Value::Object(obj)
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

    let initial = InitialStates {
        contract_state: initial_contract_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
    };

    let options = BuildCallOptions {
        contract_address,
        circuit_id: CircuitId::new("deposit"),
        args: sample_coin_json(),
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        ..BuildCallOptions::default()
    };

    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
        None,
    )
    .await
    .expect("vault deposit call tx pipeline should compose cleanly");

    assert!(
        !data.result.public.public_transcript.is_empty(),
        "deposit must produce a non-empty public transcript (kernel receiveShielded)"
    );

    let tx: Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = moonproof_ledger::serialize::tagged_deserialize(
        &mut data.tx.unproven_tx.to_tagged_bytes().unwrap().as_slice(),
    )
    .expect("vault deposit tx must round-trip through tagged_deserialize");

    // The deposit's output is contract-recipient, so it lands in
    // the offer's `outputs` list and `new_coins` (which only
    // surfaces user-recipient outputs) stays empty.
    let standard = match &tx {
        Transaction::Standard(stx) => stx,
        Transaction::ClaimRewards(_) => panic!("vault deposit must be Standard"),
    };
    let offer = standard
        .guaranteed_coins
        .as_ref()
        .expect("vault deposit must carry a guaranteed_coins offer — the contract-owned output");
    assert_eq!(
        offer.outputs.len(),
        1,
        "deposit offer carries exactly one output — the deposited coin"
    );
    assert!(
        data.tx.new_coins.is_empty(),
        "deposit's output goes to the contract, not the wallet — \
         new_coins must be empty"
    );
}

/// Withdraw produces a `CompactZswapLocalState::inputs` entry — the
/// IR's `createZswapInput` witness invocation pushes the spent
/// `QualifiedShieldedCoinInfo` into the local state. With an empty
/// `zswap_chain_state_bytes` the call-tx pipeline cannot anchor that
/// input, and `zswap_state_to_offer` must error with a clear
/// "`ContractInputContext`" diagnostic — the load-bearing signal that
/// the pipeline DOES try to anchor inputs (and so a real chain
/// state, supplied via `get_public_states`, would unblock it).
#[tokio::test]
async fn withdraw_with_empty_chain_state_errors_with_contract_input_context_diagnostic() {
    let mut rng = StdRng::seed_from_u64(0x57_44_57); // ASCII "WDW"

    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    let initial = InitialStates {
        contract_state: initial_contract_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
    };

    let qcoin_value: u128 = 1_500;
    let args = build_withdraw_args(
        [0x33u8; 32],
        [0u8; 32],
        u64::try_from(qcoin_value).expect("qcoin value fits in u64"),
        0,
        wallet_coin_public_key().0,
        qcoin_value, // full withdrawal — no change
    );

    let options = BuildCallOptions {
        contract_address,
        circuit_id: CircuitId::new("withdraw"),
        args,
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        ..BuildCallOptions::default()
    };

    let err = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
        None,
    )
    .await
    .expect_err("withdraw with empty chain state must error");

    let msg = format!("{err}");
    assert!(
        msg.contains("ContractInputContext"),
        "expected the error to mention ContractInputContext (the missing-anchor diagnostic), \
         got: {msg}"
    );
}

#[tokio::test]
async fn withdraw_executes_and_fires_zswap_witnesses() {
    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");

    let qcoin_value: u64 = 1_500;
    let args = build_withdraw_args(
        [0x33u8; 32],
        [0u8; 32],
        qcoin_value,
        0,
        wallet_coin_public_key().0,
        u128::from(qcoin_value), // full withdrawal — no change
    );

    let ctx = CircuitCallContext {
        contract_address: moonproof_ledger::coin_structure::contract::ContractAddress(HashOutput(
            [0xEE; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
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
    // The witness bridge populates next_zswap_local_state with one
    // input (the spent QualifiedInfo) and exactly one output (the
    // recipient coin — full-value spend leaves no change).
    assert_eq!(
        result.next_zswap_local_state.inputs.len(),
        1,
        "full withdraw must record exactly one zswap input"
    );
    assert_eq!(
        result.next_zswap_local_state.inputs[0].mt_index, 0,
        "input mt_index must round-trip through the witness bridge"
    );
    assert_eq!(
        result.next_zswap_local_state.outputs.len(),
        1,
        "full withdraw must produce exactly one zswap output (no change)"
    );
}

#[tokio::test]
async fn withdraw_partial_fires_extra_change_witness() {
    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("vault constructor must run");

    let args = build_withdraw_args(
        [0x55u8; 32],
        [0xccu8; 32],
        2_000,
        9,
        [0x11u8; 32],
        750, // partial — change is 1_250
    );

    let ctx = CircuitCallContext {
        contract_address: moonproof_ledger::coin_structure::contract::ContractAddress(HashOutput(
            [0xEE; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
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
    // The witness bridge populates next_zswap_local_state with one
    // input plus two outputs (recipient + change).
    assert_eq!(result.next_zswap_local_state.inputs.len(), 1);
    assert_eq!(result.next_zswap_local_state.inputs[0].mt_index, 9);
    assert_eq!(result.next_zswap_local_state.outputs.len(), 2);
    let nonce_a = result.next_zswap_local_state.outputs[0].coin_info.nonce;
    let nonce_b = result.next_zswap_local_state.outputs[1].coin_info.nonce;
    assert_ne!(
        nonce_a.0 .0, nonce_b.0 .0,
        "recipient + change must use distinct nonces (different domain separators)"
    );
}

fn initial_ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(
        &moonproof_ledger::ledger::structure::INITIAL_PARAMETERS,
        &mut bytes,
    )
    .expect("initial ledger parameters serialize");
    bytes
}
