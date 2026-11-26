//! Offline mint-call pipeline integration test — no harness needed.
//!
//! Drives [`IrExecutable<MintWitnesses>`] through
//! [`create_unproven_call_tx_from_initial_states`], asserts the
//! resulting transaction tagged-serializes round-trip, and verifies
//! the IR-driven kernel `createZswapOutput` invocation populates a
//! `guaranteed_coins` offer (one output, retargeted to segment 0)
//! in the wrapped `Transaction` and that `new_coins` lists the
//! freshly minted coin addressed to the caller wallet.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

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
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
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
    p.push("runtime-ir.cbor");
    p
}

async fn mint_executable_with_fixture_vk() -> IrExecutable<MintWitnesses> {
    let zk_cfg = FileSystemZkConfigProvider::new(mint_fixture_root());
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("mint"))
        .await
        .expect("mint fixture's mint.verifier must load");
    IrExecutable::from_path(mint_ir_path(), Arc::new(MintWitnesses))
        .expect("mint runtime-ir.cbor loads")
        .with_verifier_key("mint", vk)
}

fn dummy_signing_key() -> moonproof_ledger::signatures::SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32])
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

fn mint_args(recipient: CoinPublicKey) -> Value {
    build_mint_args([0x01u8; 32], 1_000, [0x02u8; 32], recipient.0)
}

fn build_mint_args(
    domain_sep: [u8; 32],
    value: u64,
    nonce: [u8; 32],
    recipient: [u8; 32],
) -> Value {
    let mut recipient_obj = BTreeMap::new();
    recipient_obj.insert("bytes".to_string(), Value::Bytes(recipient.to_vec()));
    let mut obj = BTreeMap::new();
    obj.insert("domainSep".to_string(), Value::Bytes(domain_sep.to_vec()));
    obj.insert("value".to_string(), Value::Int(i128::from(value)));
    obj.insert("nonce".to_string(), Value::Bytes(nonce.to_vec()));
    obj.insert("recipient".to_string(), Value::Object(recipient_obj));
    Value::Object(obj)
}

fn mint_call_options(
    contract_address: moonproof_ledger::coin_structure::contract::ContractAddress,
) -> BuildCallOptions {
    BuildCallOptions {
        contract_address,
        circuit_id: CircuitId::new("mint"),
        args: mint_args(wallet_coin_public_key()),
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        ..BuildCallOptions::default()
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

    let initial = InitialStates {
        contract_state: initial_contract_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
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
    .expect("mint call tx pipeline should produce a serialized tx");

    // Public transcript must be non-empty — that's the IR-driven
    // signal that the kernel mint+claim ops were walked end-to-end.
    assert!(
        !data.result.public.public_transcript.is_empty(),
        "mint must emit a non-empty public transcript",
    );

    // The mint emits one new coin to the wallet — `new_coins` must
    // list it. Without the zswap-witness bridge wired into the IR
    // executor, this list would be empty even though the circuit
    // emitted an output.
    assert_eq!(
        data.tx.new_coins.len(),
        1,
        "mint emits one coin to the wallet — new_coins must list it",
    );

    // Tx must round-trip through tagged_deserialize, and the
    // deserialized form must carry a `guaranteed_coins` offer at
    // segment 0 with one output (the freshly minted coin).
    let tx: Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = moonproof_ledger::serialize::tagged_deserialize(
        &mut data.tx.unproven_tx.to_tagged_bytes().unwrap().as_slice(),
    )
    .expect("mint tx must round-trip through tagged_deserialize");

    let standard = match &tx {
        Transaction::Standard(stx) => stx,
        Transaction::ClaimRewards(_) => panic!("mint tx should be Standard, not ClaimRewards"),
    };
    let offer = standard.guaranteed_coins.as_ref().expect(
        "mint tx must carry a guaranteed_coins offer at segment 0 — \
         the load-bearing zswap-witness-bridge wiring",
    );
    assert_eq!(
        offer.outputs.len(),
        1,
        "the offer must carry exactly one output — the freshly minted coin"
    );
    for output in offer.outputs.iter() {
        assert_eq!(
            output.segment().unwrap_or(0),
            0,
            "guaranteed_coins outputs must live at segment 0 — that's the \
             load-bearing retargeting that `Transaction::new` performs",
        );
    }
}

/// The offline mint call's emitted output must carry a ciphertext
/// that decrypts with the same wallet's `ZswapSecretKeys` we
/// produced the encryption public key from. Recovers the
/// pre-Phase-4 assertion: with the zswap-witness bridge in place,
/// the offer's user-recipient output now exists; this test nails
/// down whether the encrypt path uses the right key.
#[tokio::test]
async fn mint_call_output_ciphertext_decrypts_with_wallet_keys() {
    use moonproof_ledger::serialize::Serializable;
    use moonproof_ledger::zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};

    // Build the same ZswapSecretKeys the live test uses (genesis
    // seed). The corresponding enc_public_key is what we want to
    // pass into the call-tx pipeline as `wallet_enc_key`.
    let mut seed_bytes = [0u8; 32];
    seed_bytes[31] = 0x01;
    let zswap_keys = ZswapSecretKeys::from(ZswapSeed::from(seed_bytes));

    let real_wallet_coin_key = CoinPublicKey(zswap_keys.coin_public_key().0 .0);

    let mut epk_bytes = Vec::new();
    zswap_keys
        .enc_public_key()
        .serialize(&mut epk_bytes)
        .expect("serialize wallet enc_public_key");
    let epk_arr: [u8; 32] = epk_bytes.try_into().expect("epk is 32 bytes");
    let real_wallet_enc_key = EncPublicKey(epk_arr);

    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();
    let mut rng = StdRng::seed_from_u64(0xCAFE_F00D);
    let (_, contract_address, initial_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone()).unwrap();

    let mut options = mint_call_options(contract_address);
    options.args = build_mint_args(
        [0xa1u8; 32],
        1_000_000,
        [0x77u8; 32],
        real_wallet_coin_key.0,
    );

    let initial = InitialStates {
        contract_state: initial_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
    };

    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        real_wallet_coin_key,
        real_wallet_enc_key,
        None,
    )
    .await
    .expect("offline mint call");

    let tx: Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = moonproof_ledger::serialize::tagged_deserialize(
        &mut data.tx.unproven_tx.to_tagged_bytes().unwrap().as_slice(),
    )
    .expect("tagged_deserialize");

    let stx = match &tx {
        Transaction::Standard(s) => s,
        Transaction::ClaimRewards(_) => panic!("expected Standard tx"),
    };
    let offer_sp = stx.guaranteed_coins.as_ref().expect("guaranteed_coins");
    let offer = &**offer_sp;
    let output_sp = offer.outputs.iter().next().expect("at least one output");
    let output = &*output_sp;
    let ciph_sp = output
        .ciphertext
        .as_ref()
        .expect("user-recipient output must have a ciphertext");
    let ciph: moonproof_ledger::transient_crypto::encryption::Ciphertext =
        (**ciph_sp).clone().into();
    let decrypted: Option<moonproof_ledger::coin_structure::coin::Info> =
        zswap_keys.encryption_secret_key.decrypt(&ciph);
    let decrypted = decrypted.expect(
        "the offline mint pipeline must produce a ciphertext decryptable by the same \
         wallet's encryption_secret_key — if this fails, the resolver isn't actually \
         using the wallet's EPK or the encrypt path is broken",
    );
    assert_eq!(decrypted.value, 1_000_000);
}

/// Minting to a recipient the resolver doesn't recognise must error
/// loudly. With the zswap-witness bridge in place, the call-tx
/// pipeline now reaches `zswap_state_to_offer` for every mint, and
/// the resolver's "Unable to resolve encryption public key for
/// recipient" diagnostic is the security-critical guard preventing
/// a `DApp` from redirecting coins to an address whose encryption
/// key the wallet doesn't trust.
#[tokio::test]
async fn mint_to_unknown_recipient_errors_with_resolver_diagnostic() {
    let executable = mint_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();
    let mut rng = StdRng::seed_from_u64(0xBAD);
    let (_, contract_address, initial_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone()).unwrap();

    let unknown_recipient = CoinPublicKey([0xBB; 32]);
    let mut opts = mint_call_options(contract_address);
    opts.args = build_mint_args([0x01u8; 32], 1, [0x02u8; 32], unknown_recipient.0);

    let initial = InitialStates {
        contract_state: initial_state,
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
    };

    let err = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        opts,
        wallet_coin_public_key(),
        wallet_encryption_public_key(),
        None,
    )
    .await
    .expect_err("mint to unknown recipient must error");
    let msg = format!("{err}");
    assert!(
        msg.contains("Unable to resolve encryption public key"),
        "expected resolver diagnostic in error, got: {msg}"
    );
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

    let make_initial = || InitialStates {
        contract_state: initial_state.clone(),
        initial_private_state: Value::Null,
        zswap_chain_state_bytes: Vec::new(),
        ledger_parameters_bytes: initial_ledger_parameters_bytes(),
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
        None,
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
        None,
    )
    .await
    .unwrap();

    assert_ne!(
        data1.tx.unproven_tx.to_tagged_bytes().unwrap(),
        data2.tx.unproven_tx.to_tagged_bytes().unwrap(),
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
        contract_address: moonproof_ledger::coin_structure::contract::ContractAddress(
            moonproof_ledger::base_crypto::hash::HashOutput([0x77; 32]),
        ),
        contract_state: init.initial_contract_state,
        private_state: Value::Null,
        ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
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

fn initial_ledger_parameters_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(
        &moonproof_ledger::ledger::structure::INITIAL_PARAMETERS,
        &mut bytes,
    )
    .expect("initial ledger parameters serialize");
    bytes
}
