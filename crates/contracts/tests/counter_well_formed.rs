//! Load-bearing integration test: an IR-driven counter / registry
//! deploy passes `Transaction::well_formed` against a fresh ledger
//! state.
//!
//! Drives the constructor via [`IrExecutable`] + the committed
//! `counter.json` / `registry.json` runtime-ir fixture. If
//! `well_formed` accepts the resulting transaction, the IR driver's
//! constructor + initial-state-skeleton + register-operations
//! machinery produces a wire-format-correct deploy.
//!
//! The test injects the vendored verifier key via the driver's
//! [`IrExecutable::with_verifier_keys`] builder. Without VKs declared,
//! `well_formed` rejects deploys whose operations table has no
//! verifier — that's a real ledger constraint, not a moonproof one.

use std::collections::HashMap;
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
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::executable::ConstructorContext;
use moonproof_runtime::types::{CircuitId, CoinPublicKey};
use moonproof_runtime::{IrDriverError, IrExecutable, NoWitnesses, Witnesses};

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

fn dummy_signing_key() -> moonproof_ledger::signatures::SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32])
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

async fn deploy_passes<W: Witnesses + 'static>(
    executable: IrExecutable<W>,
    ctor_args: Value,
    seed: u64,
) {
    let mut rng = StdRng::seed_from_u64(seed);
    let init = executable
        .initialize(dummy_ctor_ctx(), ctor_args)
        .await
        .expect("constructor should run clean");
    let (deploy, _addr, _) = build_contract_deploy(&mut rng, init.initial_contract_state.clone())
        .expect("build_contract_deploy must succeed");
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
    let mut strictness = WellFormedStrictness::default();
    strictness.enforce_balancing = false;
    tx.well_formed(
        &LedgerState::<InMemoryDB>::new("local-test"),
        strictness,
        block_time,
    )
    .expect("well-formed");
}

#[tokio::test]
async fn ir_driven_counter_deploy_composes_into_well_formed_transaction() {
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
    deploy_passes(exec, Value::Null, 0x00C0_FFEE).await;
}

/// Registry needs a `localCount` witness for the `incrementBy` circuit
/// — but the constructor body doesn't invoke it, so a `NoopWitnesses`
/// suffices for the deploy-side gate.
#[derive(Debug, Default)]
struct RegistryNoopWitnesses;

impl Witnesses for RegistryNoopWitnesses {
    fn invoke(
        &self,
        _name: &str,
        _args: &Value,
        ps: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: Value::Null,
            next_private_state: ps.clone(),
        })
    }
}

#[tokio::test]
async fn ir_driven_registry_deploy_composes_into_well_formed_transaction() {
    let zk_cfg = FileSystemZkConfigProvider::new(fixture_keys_root("registry"));
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("incrementBy"))
        .await
        .expect("registry incrementBy.verifier loads");
    let mut keys = HashMap::new();
    keys.insert("incrementBy".to_string(), vk);
    let exec =
        IrExecutable::from_path(fixture_ir_path("registry"), Arc::new(RegistryNoopWitnesses))
            .expect("registry IR loads")
            .with_verifier_keys(keys);
    deploy_passes(exec, Value::Null, 0x0BAD_C0DE).await;
}
