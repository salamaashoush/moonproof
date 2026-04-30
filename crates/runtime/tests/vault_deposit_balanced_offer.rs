//! Regression test for the wallet-side input splice that balances a
//! Compact `receiveShielded(coin)` deposit. The contract-side
//! translator only emits `Output(Contract(self))`; the calling wallet
//! must supply the matching `Input` via
//! [`midnight_zswap::local::State::spend`] and pass it to
//! [`UnprovenCallTxOptions::extra_zswap_user_inputs`]. This test
//! drives that pipeline end-to-end against the vault fixture and
//! asserts the resulting transaction's `guaranteed_coins` offer
//! carries both halves: the spliced wallet input AND the contract-
//! side output.

use std::path::PathBuf;
use std::sync::Arc;

use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::coin::{Info as CoinInfo, Nonce, ShieldedTokenType};
use midnight_ledger::structure::Transaction;
use midnight_storage::db::InMemoryDB;
use midnight_zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};
use midnight_zswap::local::State as ZswapLocalState;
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
    IrExecutable::from_path(
        vault_fixture_root().join("runtime-ir.json"),
        Arc::new(VaultWitnesses),
    )
    .expect("vault runtime-ir.json loads")
    .with_verifier_keys(keys)
}

fn dummy_signing_key() -> midnight_base_crypto::signatures::SigningKey {
    midnight_base_crypto::signatures::SigningKey::from_bytes(&[0xAB; 32])
        .expect("32 bytes parse into a SigningKey")
}

/// Build a fake wallet-side state with one tracked coin, then `spend`
/// it to produce the user-owned `Input` the splice requires.
fn fake_wallet_input(
    seed: [u8; 32],
    value: u128,
    nonce_byte: u8,
) -> (
    moonproof_runtime::RuntimeShieldedInput,
    CoinPublicKey,
    EncPublicKey,
) {
    use midnight_serialize::Serializable;

    let zswap_keys = ZswapSecretKeys::from(ZswapSeed::from(seed));
    let coin = CoinInfo {
        nonce: Nonce(midnight_base_crypto::hash::HashOutput([nonce_byte; 32])),
        type_: ShieldedTokenType(midnight_base_crypto::hash::HashOutput([0u8; 32])),
        value,
    };
    let local: ZswapLocalState<InMemoryDB> = ZswapLocalState::new();
    let local = local
        .insert_coin(&zswap_keys, coin)
        .expect("insert_coin must extend the merkle tree");
    let qcoin = local
        .coins
        .iter()
        .next()
        .map(|(_, q)| *q)
        .expect("inserted coin must surface in coins");
    let mut rng = StdRng::seed_from_u64(0x57_41_4C); // ASCII "WAL"
    let (_next, input) = local
        .spend(&mut rng, &zswap_keys, &qcoin, Some(0))
        .expect("State::spend must produce an Input::new_from_secret_key");

    let coin_pk = CoinPublicKey(zswap_keys.coin_public_key().0 .0);
    let mut buf = Vec::with_capacity(32);
    zswap_keys
        .enc_public_key()
        .serialize(&mut buf)
        .expect("serialize wallet enc_public_key into 32 bytes");
    let arr: [u8; 32] = buf
        .try_into()
        .expect("enc_public_key must serialize to 32 bytes");
    (input, coin_pk, EncPublicKey(arr))
}

#[tokio::test]
async fn vault_deposit_with_wallet_input_balances_offer() {
    let mut rng = StdRng::seed_from_u64(0x42_41_4C); // ASCII "BAL"

    // Build a real user-owned Input from a fake wallet's local state
    // — same code path the CLI uses for `--coin <idx>`. The
    // wallet-derived coin / enc public keys flow through the resolver
    // so the contract-emitted output round-trips against the wallet's
    // actual encryption key.
    let (input, wallet_coin_pk, wallet_enc_pk) = fake_wallet_input([0x42u8; 32], 1_500, 0xAB);

    let executable = vault_executable_with_fixture_vks().await;
    let init = executable
        .initialize(
            ConstructorContext {
                initial_private_state: Value::Null,
                initial_zswap_local_state: CompactZswapLocalState::empty(wallet_coin_pk),
                coin_public_key: wallet_coin_pk,
                signing_key: dummy_signing_key(),
            },
            Value::Null,
        )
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

    // The `coin` arg is the contract-side ShieldedCoinInfo describing
    // the freshly-deposited coin. The contract translator emits an
    // `Output(Contract(self))` for this; the wallet input we splice
    // in balances it.
    let deposit_coin_args = serde_json::json!({
        "nonce": "33".repeat(32),
        "color": "00".repeat(32),
        "value": 1_500u64,
    });

    let options = UnprovenCallTxOptions {
        contract_address,
        circuit_id: CircuitId::new("deposit"),
        args: deposit_coin_args,
        initial_private_state: Some(Value::Null),
        network_id: "local-test".to_owned(),
        current_time: Timestamp::from_secs(0),
        extra_zswap_user_inputs: vec![input],
        ..UnprovenCallTxOptions::default()
    };

    let data = create_unproven_call_tx_from_initial_states(
        &mut rng,
        &executable,
        initial,
        options,
        wallet_coin_pk,
        wallet_enc_pk,
    )
    .await
    .expect("vault deposit + wallet input splice must compose");

    let tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
        .expect("deposit tx must round-trip through tagged_deserialize");

    let standard = match &tx {
        Transaction::Standard(stx) => stx,
        Transaction::ClaimRewards(_) => {
            panic!("vault deposit must produce a Standard transaction")
        }
    };
    let offer = standard
        .guaranteed_coins
        .as_ref()
        .expect("deposit + wallet input must yield a guaranteed_coins offer");
    assert_eq!(
        offer.inputs.len(),
        1,
        "the spliced wallet-side Input must land in guaranteed_coins.inputs"
    );
    assert_eq!(
        offer.outputs.len(),
        1,
        "the contract-side Output(Contract(self)) must remain in guaranteed_coins.outputs"
    );
    assert_eq!(
        offer.transient.len(),
        0,
        "wallet input + contract output don't co-locate, so no transient promotion"
    );
    assert!(
        data.tx.new_coins.is_empty(),
        "deposit's only output is contract-recipient, so new_coins (user-recipient subset) is empty"
    );
}
