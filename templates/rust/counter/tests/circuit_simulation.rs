//! Layer-2 simulator test — run the counter circuit in-process.
//!
//! No docker, no proving, no network. The simulator drives the
//! IR interpreter directly against an in-memory contract state.
//! Fast (~ms) — run on every `cargo test`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::types::CircuitId;
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_simulator::CircuitSimulator;
use serde_json::Value;

fn counter_keys_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("managed/counter")
}

fn counter_ir_path() -> PathBuf {
    counter_keys_root().join("compiler/runtime-ir.cbor")
}

#[tokio::test]
async fn counter_increment_advances_state() {
    // 1. Load the compiled counter IR + verifier key.
    let zk_cfg = FileSystemZkConfigProvider::new(counter_keys_root());
    let vk = zk_cfg
        .get_verifier_key(&CircuitId::new("increment"))
        .await
        .expect("counter increment.verifier loads — run `moonproof build` first");
    let mut keys = HashMap::new();
    keys.insert("increment".to_string(), vk);
    let exec: Arc<IrExecutable<NoWitnesses>> = Arc::new(
        IrExecutable::from_path(counter_ir_path(), Arc::new(NoWitnesses))
            .expect("counter IR loads")
            .with_verifier_keys(keys),
    );

    // 2. Deploy via CircuitSimulator — runs the constructor.
    let mut sim = CircuitSimulator::deploy(exec, Value::Null)
        .await
        .expect("constructor runs");
    let initial = format!("{:?}", sim.contract_state().data);

    // 3. Call increment — actually executes the circuit IR.
    sim.call("increment", Value::Null).await.expect("increment runs");

    // 4. State advances.
    let after = format!("{:?}", sim.contract_state().data);
    assert_ne!(initial, after, "increment should advance the contract state");
}
