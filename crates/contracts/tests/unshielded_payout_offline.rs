//! A circuit that pays unshielded tokens to a user, built into a call
//! transaction the way `create_unproven_call_tx` builds one: the
//! user-addressed spend its transcript claims must come back as an
//! output of the intent's unshielded offer, in the segment that claims
//! it, leaving the token balanced.
//!
//! The fixture is `crates/test-fixtures/contracts/unshielded_payout`;
//! its verifier keys are ZKIR v3, which only ledger 9 reads.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::unproven_call_tx::{
    create_unproven_call_tx_from_initial_states, BuildCallOptions, InitialStates,
};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::{TokenType, UserAddress};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{Transaction, UtxoOutput, INITIAL_PARAMETERS};
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, VerifierKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

const DOMAIN_SEP: [u8; 32] = [0x0D; 32];
const RECIPIENT: [u8; 32] = [0x7E; 32];

fn fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts/unshielded_payout");
    p
}

async fn executable() -> IrExecutable<NoWitnesses> {
    let zk = FileSystemZkConfigProvider::new(fixture_root());
    let base = IrExecutable::from_path(
        fixture_root().join("runtime-ir.cbor"),
        Arc::new(NoWitnesses),
    )
    .expect("unshielded_payout runtime-ir.cbor loads");
    let mut keys: std::collections::HashMap<String, VerifierKey> = std::collections::HashMap::new();
    for id in base.provable_circuit_ids() {
        let vk = zk
            .get_verifier_key(&id)
            .await
            .expect("fixture verifier key");
        keys.insert(id.as_str().to_owned(), vk);
    }
    base.with_verifier_keys(keys)
}

async fn deployed(
    executable: &IrExecutable<NoWitnesses>,
) -> (ContractAddress, ContractState<InMemoryDB>) {
    let init = executable
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0; 32])),
                coin_public_key: CoinPublicKey([0; 32]),
                signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x42; 32])
                    .expect("32 bytes parse"),
                    time: None,
            },
            Value::Null,
        )
        .await
        .expect("unshielded_payout initialize");
    let (_deploy, address, state) =
        build_contract_deploy(&mut StdRng::seed_from_u64(1), init.initial_contract_state)
            .expect("deploy builds");
    (address, state)
}

fn user_address(bytes: [u8; 32]) -> Value {
    Value::Object(BTreeMap::from([(
        "bytes".to_owned(),
        Value::Bytes(bytes.to_vec()),
    )]))
}

fn ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&INITIAL_PARAMETERS, &mut bytes)
        .expect("initial ledger parameters serialize");
    bytes
}

#[tokio::test]
async fn a_payout_to_a_user_carries_an_unshielded_output() {
    if !moonproof_ledger::HAS_ZKIR_V3 {
        return;
    }
    let executable = executable().await;
    let (address, state) = deployed(&executable).await;
    let amount: u64 = 1_234;
    let args = Value::Object(BTreeMap::from([
        ("domainSep".to_owned(), Value::Bytes(DOMAIN_SEP.to_vec())),
        ("amount".to_owned(), Value::Int(i128::from(amount))),
        ("recipient".to_owned(), user_address(RECIPIENT)),
    ]));
    let data = create_unproven_call_tx_from_initial_states(
        &mut StdRng::seed_from_u64(2),
        &executable,
        InitialStates {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: ledger_parameters_bytes(),
        },
        BuildCallOptions {
            contract_address: address,
            circuit_id: CircuitId::new("payout"),
            args,
            initial_private_state: Some(Value::Null),
            network_id: "local-test".to_owned(),
            current_time: Timestamp::from_secs(1_700_000_000),
            ..BuildCallOptions::default()
        },
        CoinPublicKey([0x11; 32]),
        moonproof_contracts::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY,
        None,
    )
    .await
    .expect("payout call builds");

    assert!(
        data.result.public.partitioned_transcript.0.is_some(),
        "the call result carries the root's partitioned transcript"
    );

    let tx = data.tx.unproven_tx.as_inner();
    let Transaction::Standard(stx) = tx else {
        panic!("expected a standard transaction");
    };
    assert_eq!(stx.intents.size(), 1);
    let entry = stx.intents.iter().next().expect("one intent");
    let intent = &entry.1;
    let offer = intent
        .guaranteed_unshielded_offer
        .as_ref()
        .expect("the payout's guaranteed unshielded offer");
    let token = address.custom_unshielded_token_type(HashOutput(DOMAIN_SEP));
    assert_eq!(
        Vec::from(&offer.outputs),
        vec![UtxoOutput {
            value: u128::from(amount),
            owner: UserAddress(HashOutput(RECIPIENT)),
            type_: token,
        }]
    );
    assert!(intent.fallible_unshielded_offer.is_none());

    let balance = tx.balance(None).expect("balance computes");
    let unbalanced: Vec<_> = balance
        .iter()
        .filter(|((tt, _), value)| *tt == TokenType::Unshielded(token) && **value != 0)
        .collect();
    assert!(
        unbalanced.is_empty(),
        "minted token unbalanced: {unbalanced:?}"
    );
}
