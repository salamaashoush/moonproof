//! Layer-2 simulator e2e: actually run a circuit and verify state.
//!
//! Mirror of TS `BBoardSimulator` test pattern. Loads the counter
//! contract IR, deploys via `CircuitSimulator`, calls `increment`,
//! reads back the contract state and asserts the round counter
//! advanced.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use moonproof_runtime::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_simulator::CircuitSimulator;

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

#[tokio::test]
async fn counter_increment_advances_contract_state() {
    // 1. Load counter IR + verifier key.
    let zk_cfg = FileSystemZkConfigProvider::new(fixture_keys_root("counter"));
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter increment.verifier loads");
    let mut keys = std::collections::HashMap::new();
    keys.insert("increment".to_string(), vk);
    let exec: Arc<IrExecutable<NoWitnesses>> = Arc::new(
        IrExecutable::from_path(fixture_ir_path("counter"), Arc::new(NoWitnesses))
            .expect("counter IR loads")
            .with_verifier_keys(keys),
    );

    // 2. Deploy via CircuitSimulator — runs constructor, captures
    //    initial contract + private + zswap state.
    let mut sim = CircuitSimulator::deploy(exec, Value::Null)
        .await
        .expect("constructor runs through CircuitSimulator");
    let initial_state_hash = format!("{:?}", sim.contract_state().data);

    // 3. Call `increment` — actually executes the circuit IR.
    let result = sim
        .call("increment", Value::Null)
        .await
        .expect("increment runs");

    // 4. Verify state advanced.
    let post_state_hash = format!("{:?}", sim.contract_state().data);
    assert_ne!(
        initial_state_hash, post_state_hash,
        "increment should advance contract state"
    );

    // 5. Verify the circuit produced a populated public transcript
    //    (proof of actual circuit execution, not a no-op).
    assert!(
        !result.public_transcript.is_empty(),
        "increment should emit a non-empty public transcript"
    );
}

#[tokio::test]
async fn counter_increment_twice_keeps_advancing() {
    let zk_cfg = FileSystemZkConfigProvider::new(fixture_keys_root("counter"));
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter increment.verifier loads");
    let mut keys = std::collections::HashMap::new();
    keys.insert("increment".to_string(), vk);
    let exec: Arc<IrExecutable<NoWitnesses>> = Arc::new(
        IrExecutable::from_path(fixture_ir_path("counter"), Arc::new(NoWitnesses))
            .expect("counter IR loads")
            .with_verifier_keys(keys),
    );

    let mut sim = CircuitSimulator::deploy(exec, Value::Null).await.unwrap();
    let h0 = format!("{:?}", sim.contract_state().data);
    sim.call("increment", Value::Null).await.unwrap();
    let h1 = format!("{:?}", sim.contract_state().data);
    sim.call("increment", Value::Null).await.unwrap();
    let h2 = format!("{:?}", sim.contract_state().data);

    assert_ne!(h0, h1, "first increment advances");
    assert_ne!(h1, h2, "second increment advances further");
    assert_ne!(h0, h2, "two increments produce a distinct state");
}
