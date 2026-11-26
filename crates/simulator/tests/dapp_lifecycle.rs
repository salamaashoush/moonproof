//! End-to-end Rust dApp lifecycle smoke test.
//!
//! Composes simulator + runtime + codegen-output fixture into one
//! flow: load contract IR, build a deploy transaction, apply through
//! the simulator, read back the deployed contract's state from the
//! ledger.
//!
//! What this validates (that nothing else does in one place):
//!
//! - `Simulator` accepts proof-erased transactions via the same
//!   strictness-disabled path genesis mints use.
//! - `IrExecutable` constructor → `build_contract_deploy` produces a
//!   transaction whose `well_formed` succeeds against the simulator's
//!   live ledger.
//! - After apply, the simulator's `LedgerState.contract` map carries
//!   the deployed contract at the expected address.
//!
//! The call-tx + state-readback half belongs in a follow-up — it needs
//! the full runtime provider stack (`zk_config`, `public_data`, wallet,
//! `private_state`) and is best authored against a live harness rather
//! than the simulator.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::signatures::{Signature, SigningKey};
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction};
use moonproof_ledger::ledger::test_utilities::test_intents;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use rand::rngs::StdRng;
use rand::SeedableRng;
use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_runtime::executable::ConstructorContext;
use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::types::{CircuitId, CoinPublicKey};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrExecutable, NoWitnesses};

use moonproof_simulator::Simulator;

fn fixture_ir_path(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("runtime-ir");
    p.push(format!("tests/fixtures/{name}.cbor"));
    p
}

fn fixture_keys_root(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push(format!("test-fixtures/contracts/{name}"));
    p
}

fn deployer_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x42u8; 32]).expect("32 bytes parse into a SigningKey")
}

fn deploy_constructor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: deployer_signing_key(),
        time: None,
    }
}

#[tokio::test]
async fn counter_deploy_lands_in_simulator_ledger() {
    // 1. Load the counter contract's IR + verifier key.
    let zk_cfg = FileSystemZkConfigProvider::new(fixture_keys_root("counter"));
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter increment.verifier loads");
    let mut keys = HashMap::new();
    keys.insert("increment".to_string(), vk);
    let exec = IrExecutable::from_path(fixture_ir_path("counter"), Arc::new(NoWitnesses))
        .expect("counter IR loads")
        .with_verifier_keys(keys);

    // 2. Run the constructor → contract state.
    let mut rng = StdRng::seed_from_u64(0xDEAD_BEEF);
    let init = exec
        .initialize(deploy_constructor_ctx(), Value::Null)
        .await
        .expect("constructor runs");

    // 3. Build the deploy transaction.
    let (deploy, address, _) =
        build_contract_deploy(&mut rng, init.initial_contract_state.clone())
            .expect("build_contract_deploy");
    let block_time = Timestamp::from_secs(0);
    let tx: Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> =
        Transaction::from_intents(
            "undeployed",
            test_intents(&mut rng, Vec::new(), Vec::new(), vec![deploy], block_time),
        );

    // 4. Apply the deploy via the simulator's strictness-disabled
    //    path (same primitive genesis mints use).
    let mut sim = Simulator::new("undeployed");
    sim.apply_unverified_tx(&tx, block_time)
        .expect("deploy applies through simulator");

    // 5. Assert the deployed contract is now in the simulator's
    //    ledger at the expected address.
    let contract = sim.state().ledger.contract.get(&address);
    assert!(
        contract.is_some(),
        "expected counter contract at {address:?} after deploy"
    );
}
