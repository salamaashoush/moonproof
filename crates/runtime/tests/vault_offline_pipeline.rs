//! Offline vault-call pipeline integration tests — no harness needed.
//!
//! These tests are the moonproof analogue of the TS shielded-map
//! `_sendShielded_0` integration tests in midnight-ledger's
//! `token_vault_shielded.rs` reference. They prove:
//!
//! 1. `deposit` — the call-tx pipeline carries the contract-owned
//!    output through to the resulting tx's `guaranteed_coins` offer.
//! 2. `withdraw` with a non-empty `inputs` list — the pipeline
//!    correctly **errors** when `zswap_chain_state_bytes` is empty,
//!    surfacing the missing `ContractInputContext` diagnostic. This
//!    is the load-bearing claim that
//!    `unproven_call_tx::create_unproven_call_tx_from_initial_states`
//!    DOES try to anchor inputs against a chain state — exposing the
//!    wired-but-data-missing case as a clear error.
//!
//! Live deposit-then-withdraw against the harness is out of scope
//! here; that requires multi-step indexer interaction (deposit,
//! query the contract's coin commitment + mt_index, then withdraw)
//! and lives in a future end-to-end test.

use std::path::PathBuf;

use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::coin::{
    Info as CoinInfo, Nonce, QualifiedInfo as QualifiedCoinInfo, ShieldedTokenType,
};
use midnight_ledger::structure::Transaction;
use midnight_storage::db::InMemoryDB;
use rand::rngs::StdRng;
use rand::SeedableRng;

use moonproof_runtime::executable::{ConstructorContext, ContractExecutable};
use moonproof_runtime::executables::{
    deposit_circuit_id, withdraw_circuit_id, DepositArgs, VaultExecutable, WithdrawArgs,
};
use moonproof_runtime::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::{CoinPublicKey, EncPublicKey};
use moonproof_runtime::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, InitialStates, UnprovenCallTxOptions,
};
use moonproof_runtime::utils::ledger_utils::build_contract_deploy;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;

fn vault_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("crates/test-fixtures/contracts/vault");
    p
}

async fn vault_executable_with_fixture_vks() -> VaultExecutable {
    let zk_cfg = FileSystemZkConfigProvider::new(vault_fixture_root());
    let dep_vk = zk_cfg
        .get_verifier_key(&deposit_circuit_id())
        .await
        .expect("vault fixture deposit.verifier must load");
    let wit_vk = zk_cfg
        .get_verifier_key(&withdraw_circuit_id())
        .await
        .expect("vault fixture withdraw.verifier must load");
    VaultExecutable::with_verifier_keys(dep_vk, wit_vk)
}

fn dummy_signing_key() -> midnight_base_crypto::signatures::SigningKey {
    midnight_base_crypto::signatures::SigningKey::from_bytes(&[0xAB; 32])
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

fn wallet_coin_public_key() -> CoinPublicKey {
    CoinPublicKey([0xAA; 32])
}

fn wallet_encryption_public_key() -> EncPublicKey {
    moonproof_runtime::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY
}

fn sample_coin() -> CoinInfo {
    CoinInfo {
        nonce: Nonce(HashOutput([0x33; 32])),
        type_: ShieldedTokenType(HashOutput([0u8; 32])),
        value: 1_500,
    }
}

#[tokio::test]
async fn deposit_call_composes_into_tx_with_contract_owned_output() {
    let mut rng = StdRng::seed_from_u64(0x44_45_50); // ASCII "DEP"

    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), ())
        .await
        .expect("vault constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    let initial = InitialStates::<()> {
        contract_state: initial_contract_state.clone(),
        initial_private_state: (),
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let options = UnprovenCallTxOptions::<VaultExecutable> {
        contract_address,
        circuit_id: deposit_circuit_id(),
        args: DepositArgs {
            coin: sample_coin(),
        }
        .to_aligned_values(),
        private_state_id: None,
        initial_private_state: Some(()),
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

    // Round-trip through tagged_deserialize.
    let tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("vault deposit tx must round-trip through tagged_deserialize");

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
    // Contract-owned outputs DON'T appear in `new_coins` — that list
    // tracks user-recipient outputs only.
    assert!(
        data.tx.new_coins.is_empty(),
        "deposit's output goes to the contract, not the wallet — \
         new_coins must be empty"
    );
}

#[tokio::test]
async fn withdraw_with_empty_chain_state_errors_with_contract_input_context_diagnostic() {
    let mut rng = StdRng::seed_from_u64(0x57_44_57); // ASCII "WDW"

    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), ())
        .await
        .expect("vault constructor must run");
    let (_deploy, contract_address, initial_contract_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("deploy build must succeed");

    let initial = InitialStates::<()> {
        contract_state: initial_contract_state,
        initial_private_state: (),
        // Empty chain state — the call-tx pipeline can't construct a
        // ContractInputContext without it. The error surfaces via
        // zswap_state_to_offer's "no ContractInputContext" check.
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: Vec::new(),
    };

    let qcoin = QualifiedCoinInfo {
        nonce: Nonce(HashOutput([0x33; 32])),
        type_: ShieldedTokenType(HashOutput([0u8; 32])),
        value: 1_500,
        mt_index: 0,
    };
    let options = UnprovenCallTxOptions::<VaultExecutable> {
        contract_address,
        circuit_id: withdraw_circuit_id(),
        args: WithdrawArgs {
            qcoin,
            recipient: wallet_coin_public_key(),
            value: qcoin.value, // full withdrawal — no change
        }
        .to_aligned_values(),
        private_state_id: None,
        initial_private_state: Some(()),
        network_id: "local-test".to_owned(),
        current_time: Timestamp::from_secs(0),
        fee_balancing: None,
        additional_coin_enc_public_key_mappings: None,
    };

    let err = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
    )
    .await
    .unwrap_err();

    let msg = format!("{err}");
    assert!(
        msg.contains("ContractInputContext"),
        "expected the error to mention ContractInputContext (the missing-anchor diagnostic), \
         got: {msg}"
    );
}

#[tokio::test]
async fn withdraw_partial_emits_recipient_and_change_outputs_in_zswap_state() {
    // This test runs the executable directly (skipping the call-tx
    // pipeline) so we can verify the zswap-local-state shape for
    // partial withdraws independent of the chain-state anchoring
    // path. The full call-tx pipeline test for partial withdraws
    // would need a constructed ZswapChainState; that's the live
    // test's job.
    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), ())
        .await
        .expect("vault constructor must run");

    let qcoin = QualifiedCoinInfo {
        nonce: Nonce(HashOutput([0x55; 32])),
        type_: ShieldedTokenType(HashOutput([0xCC; 32])),
        value: 2_000,
        mt_index: 9,
    };

    let ctx = moonproof_runtime::executable::CircuitCallContext::<()> {
        contract_address: midnight_coin_structure::contract::ContractAddress(HashOutput(
            [0xEE; 32],
        )),
        contract_state: init.initial_contract_state,
        private_state: (),
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key: wallet_coin_public_key(),
        tblock: Timestamp::from_secs(0),
    };

    let result = executable
        .execute_circuit(
            &withdraw_circuit_id(),
            ctx,
            WithdrawArgs {
                qcoin,
                recipient: CoinPublicKey([0x11; 32]),
                value: 750, // partial — change is 1_250
            }
            .to_aligned_values(),
        )
        .await
        .expect("withdraw must execute");

    assert_eq!(result.next_zswap_local_state.inputs.len(), 1);
    assert_eq!(result.next_zswap_local_state.inputs[0].mt_index, 9);
    assert_eq!(result.next_zswap_local_state.outputs.len(), 2);
    // Recipient nonce + change nonce must differ — they evolve from
    // the same input nonce but with different domain separators.
    let recipient_nonce = result.next_zswap_local_state.outputs[0].coin_info.nonce;
    let change_nonce = result.next_zswap_local_state.outputs[1].coin_info.nonce;
    assert_ne!(
        recipient_nonce.0 .0, change_nonce.0 .0,
        "recipient + change must use distinct nonces (different domain separators)"
    );
}
