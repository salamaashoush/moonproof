//! Per-fixture `Transaction::well_formed` gate. Every committed
//! `runtime-ir.cbor` fixture has its IR-driven deploy verified against
//! a real ledger state.
//!
//! Two outcome shapes:
//!
//! - **VK-having**: the fixture has vendored
//!   `crates/test-fixtures/contracts/<name>/keys/<circuit>.verifier`.
//!   We attach those keys via [`IrExecutable::with_verifier_keys`] and
//!   assert `well_formed` returns `Ok(_)`.
//!
//! - **VK-less**: the fixture has no committed verifier keys (typical
//!   for the `OwlID` admin registries, the composable suite, micro-dao,
//!   simple-merkle-tree, and the synthetic test fixtures). We do NOT
//!   attach any keys, build the deploy as usual, and assert the
//!   `well_formed` error message contains "verifier".

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{LedgerState, Transaction};
use moonproof_ledger::ledger::test_utilities::test_intents;
use moonproof_ledger::ledger::verify::WellFormedStrictness;
use moonproof_ledger::storage::db::InMemoryDB;
use rand::rngs::StdRng;
use rand::SeedableRng;
use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_runtime::executable::ConstructorContext;
use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, VerifierKey};
use moonproof_contracts::utils::ledger_utils::build_contract_deploy;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrDriverError, IrExecutable, Witnesses};

#[derive(Debug, Default)]
struct NoopWitnesses;

impl Witnesses for NoopWitnesses {
    fn invoke(
        &self,
        _witness_name: &str,
        _args: &Value,
        private_state: &Value,
    ) -> Result<moonproof_runtime::witnesses::WitnessResult, IrDriverError> {
        Ok(moonproof_runtime::witnesses::WitnessResult {
            observed: Value::Null,
            next_private_state: private_state.clone(),
        })
    }
}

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

fn dummy_signing_key() -> SigningKey {
    moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32]).expect("32 bytes parse")
}

fn ctor_ctx() -> ConstructorContext {
    ConstructorContext {
        initial_private_state: Value::Null,
        initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
        coin_public_key: CoinPublicKey([0u8; 32]),
        signing_key: dummy_signing_key(),
        time: None,
    }
}

async fn deploy_and_check_well_formed(
    executable: IrExecutable<NoopWitnesses>,
    ctor_args: Value,
) -> Result<(), String> {
    let mut rng = StdRng::seed_from_u64(0xCAFE_BABE);
    let init = executable
        .initialize(ctor_ctx(), ctor_args)
        .await
        .map_err(|e| format!("initialize: {e}"))?;
    let (deploy, _addr, _) = build_contract_deploy(&mut rng, init.initial_contract_state.clone())
        .map_err(|e| format!("build_contract_deploy: {e}"))?;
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
    .map(|_| ())
    .map_err(|e| format!("well_formed: {e}"))
}

async fn load_committed_keys(fixture_name: &str) -> HashMap<String, VerifierKey> {
    let mut keys_dir = fixture_keys_root(fixture_name);
    keys_dir.push("keys");
    if !keys_dir.exists() {
        return HashMap::new();
    }
    let zk_cfg = FileSystemZkConfigProvider::new(fixture_keys_root(fixture_name));
    let mut out = HashMap::new();
    for entry in std::fs::read_dir(&keys_dir).expect("keys dir reads") {
        let entry = entry.expect("dirent ok");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("verifier") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("verifier stem");
        let vk = zk_cfg
            .get_verifier_key(&CircuitId::new(stem.to_string()))
            .await
            .unwrap_or_else(|e| {
                panic!("VK '{stem}' must load from {}: {e}", keys_dir.display())
            });
        out.insert(stem.to_string(), vk);
    }
    out
}

async fn ir_executable_for_fixture(fixture_name: &str) -> IrExecutable<NoopWitnesses> {
    let keys = load_committed_keys(fixture_name).await;
    IrExecutable::from_path(fixture_ir_path(fixture_name), Arc::new(NoopWitnesses))
        .unwrap_or_else(|e| panic!("{fixture_name} IR loads: {e}"))
        .with_verifier_keys(keys)
}

fn caller_owner_either(pk_bytes: [u8; 32]) -> Value {
    let mut left = BTreeMap::new();
    left.insert("bytes".to_string(), Value::Bytes(pk_bytes.to_vec()));
    let mut right = BTreeMap::new();
    right.insert("bytes".to_string(), Value::Bytes(vec![0u8; 32]));
    let mut obj = BTreeMap::new();
    obj.insert("is_left".to_string(), Value::Bool(true));
    obj.insert("left".to_string(), Value::Object(left));
    obj.insert("right".to_string(), Value::Object(right));
    Value::Object(obj)
}

// ===== VK-having fixtures: well_formed must PASS ====================

#[tokio::test]
async fn ir_driven_mint_deploy_composes_into_well_formed_transaction() {
    let exec = ir_executable_for_fixture("mint").await;
    deploy_and_check_well_formed(exec, Value::Null)
        .await
        .expect("mint deploy with vendored mint.verifier must pass well_formed");
}

#[tokio::test]
async fn ir_driven_vault_deploy_composes_into_well_formed_transaction() {
    let exec = ir_executable_for_fixture("vault").await;
    deploy_and_check_well_formed(exec, Value::Null)
        .await
        .expect("vault deploy with vendored deposit+withdraw verifiers must pass well_formed");
}

// ===== VK-less fixtures: well_formed must REJECT with "verifier" ====

async fn assert_well_formed_rejects_for_missing_vk(fixture_name: &str, ctor_args: Value) {
    let mut keys_dir = fixture_keys_root(fixture_name);
    keys_dir.push("keys");
    assert!(
        !keys_dir.exists(),
        "{fixture_name} should not have a committed keys/ dir"
    );
    let exec = IrExecutable::from_path(fixture_ir_path(fixture_name), Arc::new(NoopWitnesses))
        .unwrap_or_else(|e| panic!("{fixture_name} IR loads: {e}"));
    let err = deploy_and_check_well_formed(exec, ctor_args)
        .await
        .expect_err(&format!(
            "{fixture_name} deploy without VKs must fail well_formed"
        ));
    assert!(
        err.contains("verifier") || err.contains("verifier_key"),
        "{fixture_name}: well_formed error must mention 'verifier' (got: {err})"
    );
}

#[tokio::test]
async fn ir_driven_identity_registry_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk(
        "identity_registry",
        caller_owner_either([0x01u8; 32]),
    )
    .await;
}

#[tokio::test]
async fn ir_driven_issuer_registry_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk(
        "issuer_registry",
        caller_owner_either([0x01u8; 32]),
    )
    .await;
}

#[tokio::test]
async fn ir_driven_revocation_registry_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk(
        "revocation_registry",
        caller_owner_either([0x01u8; 32]),
    )
    .await;
}

#[tokio::test]
async fn ir_driven_micro_dao_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("micro_dao", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_simple_merkle_tree_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("simple_merkle_tree", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_composable_outer_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("composable_outer", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_composable_burn_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("composable_burn", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_composable_inner_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("composable_inner", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_composable_relay_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("composable_relay", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_synthetic_iter_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("synthetic_iter", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_synthetic_casts_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("synthetic_casts", Value::Null).await;
}

#[tokio::test]
async fn ir_driven_synthetic_slice_deploy_rejects_without_vks() {
    assert_well_formed_rejects_for_missing_vk("synthetic_slice", Value::Null).await;
}
