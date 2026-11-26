//! Offline deploy pipeline integration test — no harness needed.
//!
//! Composes the foundation slices that have landed so far:
//!
//! 1. [`IrExecutable::initialize`] runs the counter's constructor IR
//!    and produces the initial [`ContractState`].
//! 2. [`build_contract_deploy`] wraps it in a [`ContractDeploy`] and
//!    derives the deterministic on-chain address.
//! 3. The deploy is embedded in an [`Intent`] and wrapped in a
//!    [`Transaction::from_intents`].
//! 4. [`Transaction::well_formed`] against a freshly-seeded
//!    [`LedgerState`] must accept the transaction — that's the
//!    contract the node enforces before a tx enters a block.
//!
//! If this test passes, it proves that every building block the
//! runtime needs for contract *deploys* (no proving, no balancing)
//! composes correctly with the real `midnight-ledger` crate APIs. The
//! remaining submit-pipeline work (proving, balancing, harness
//! submission) is then wiring — not crypto correctness.

use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{LedgerState, Transaction};
use moonproof_ledger::ledger::test_utilities::test_intents;
use moonproof_ledger::ledger::verify::WellFormedStrictness;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime_ir::RuntimeValue as Value;
use rand::rngs::StdRng;
use rand::SeedableRng;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey};
use moonproof_runtime::{IrExecutable, NoWitnesses};

fn counter_fixture_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); // crates/
    p.pop(); // workspace root
    p.push("crates/test-fixtures/contracts/counter");
    p
}

fn counter_ir_path() -> PathBuf {
    let mut p = counter_fixture_root();
    p.push("runtime-ir.cbor");
    p
}

/// Build an [`IrExecutable`] for the counter with the verifier key
/// loaded from the vendored fixture. Needed for `well_formed` to
/// accept the deploy — the ledger rejects deploys whose declared
/// operations have no verifier key.
async fn counter_executable_with_fixture_vk() -> IrExecutable<NoWitnesses> {
    let zk_cfg = FileSystemZkConfigProvider::new(counter_fixture_root());
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter fixture's increment.verifier must load");
    IrExecutable::from_path(counter_ir_path(), Arc::new(NoWitnesses))
        .expect("counter runtime-ir.cbor loads")
        .with_verifier_key("increment", vk)
}

fn dummy_signing_key() -> moonproof_ledger::signatures::SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32])
        .expect("32 bytes parse into a SigningKey")
}

fn dummy_ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state:
            moonproof_contracts::utils::zswap_utils::CompactZswapLocalState::empty(CoinPublicKey(
                [0u8; 32],
            )),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: dummy_signing_key(),
        time: None,
    }
}

#[tokio::test]
async fn counter_deploy_composes_into_well_formed_transaction() {
    let mut rng = StdRng::seed_from_u64(0x00C0_FFEE);

    let executable = counter_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("counter constructor should run clean");

    let (deploy, address_before, _echoed_state) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("build_contract_deploy must succeed for a fresh state");
    assert_eq!(
        deploy.address(),
        address_before,
        "deploy's derived address and the returned address must match",
    );

    let block_time = Timestamp::from_secs(0);
    let tx: Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = Transaction::from_intents(
        "local-test",
        test_intents(&mut rng, Vec::new(), Vec::new(), vec![deploy], block_time),
    );

    let ledger_state: LedgerState<InMemoryDB> = LedgerState::new("local-test");
    let mut strictness = WellFormedStrictness::default();
    strictness.enforce_balancing = false;

    tx.well_formed(&ledger_state, strictness, block_time)
        .expect(
            "deploy transaction should pass well-formedness — if this fails, \
             either the IR-driven constructor produced an invalid state or the \
             build_contract_deploy translator is missing a field",
        );
}

/// Re-running the same deploy path produces a *different* on-chain
/// address every time, because [`ContractDeploy::new`] samples a fresh
/// nonce from the provided RNG.
#[tokio::test]
async fn two_independent_counter_deploys_produce_distinct_addresses() {
    let executable = counter_executable_with_fixture_vk().await;
    let init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .expect("counter constructor should run");

    let mut rng1 = StdRng::seed_from_u64(1);
    let mut rng2 = StdRng::seed_from_u64(2);

    let (_, addr1, _) =
        build_contract_deploy(&mut rng1, init.initial_contract_state.clone()).unwrap();
    let (_, addr2, _) =
        build_contract_deploy(&mut rng2, init.initial_contract_state.clone()).unwrap();

    assert_ne!(
        addr1, addr2,
        "nonce randomness must make independent deploys of the same contract distinct",
    );
}

/// Deploying the exact same contract with the exact same RNG seed
/// produces the same address — sanity check that the address is a
/// pure function of (state, nonce) with no hidden input.
#[tokio::test]
async fn deterministic_rng_produces_deterministic_deploy_address() {
    let executable = counter_executable_with_fixture_vk().await;

    let first_init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();
    let second_init = executable
        .initialize(dummy_ctor_ctx(), Value::Null)
        .await
        .unwrap();

    let mut a = Vec::new();
    let mut b = Vec::new();
    moonproof_ledger::serialize::tagged_serialize(&first_init.initial_contract_state, &mut a)
        .unwrap();
    moonproof_ledger::serialize::tagged_serialize(&second_init.initial_contract_state, &mut b)
        .unwrap();
    assert_eq!(a, b, "constructor must be deterministic");

    let mut rng_a = StdRng::seed_from_u64(0xDEAD_BEEF);
    let mut rng_b = StdRng::seed_from_u64(0xDEAD_BEEF);
    let (_, addr_a, _) =
        build_contract_deploy(&mut rng_a, first_init.initial_contract_state.clone()).unwrap();
    let (_, addr_b, _) =
        build_contract_deploy(&mut rng_b, second_init.initial_contract_state.clone()).unwrap();
    assert_eq!(
        addr_a, addr_b,
        "same state + same rng seed must produce same deploy address",
    );
}
