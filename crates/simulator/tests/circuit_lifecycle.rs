//! Layer-2 simulator e2e: actually run a circuit and verify state.
//!
//! Mirror of TS `BBoardSimulator` test pattern. Loads the counter
//! contract IR, deploys via `CircuitSimulator`, calls `increment`,
//! reads back the contract state and asserts the round counter
//! advanced.

use std::path::PathBuf;
use std::sync::Arc;

use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_contracts::providers::{FileSystemZkConfigProvider, ZkConfigProvider};
use moonproof_contracts::types::CircuitId;
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_simulator::{CircuitSimulator, ExpectedRevert, FuzzConfig};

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

async fn fresh_counter_sim() -> CircuitSimulator<NoWitnesses> {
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
    CircuitSimulator::deploy(exec, Value::Null).await.unwrap()
}

#[tokio::test]
async fn snapshot_and_revert_to_round_trip_state() {
    let mut sim = fresh_counter_sim().await;
    let snap = sim.snapshot();
    let h0 = format!("{:?}", sim.contract_state().data);

    sim.call("increment", Value::Null).await.unwrap();
    let h_after = format!("{:?}", sim.contract_state().data);
    assert_ne!(h0, h_after, "increment advanced");

    sim.revert_to(snap);
    let h_reverted = format!("{:?}", sim.contract_state().data);
    assert_eq!(
        h0, h_reverted,
        "revert_to should restore the snapshotted state"
    );
}

#[tokio::test]
async fn warp_changes_captured_block_time() {
    use moonproof_ledger::base_crypto::time::Timestamp;

    let mut sim = fresh_counter_sim().await;
    let pre = sim.snapshot();
    sim.warp(Timestamp::from_secs(1_700_000_000));
    let post = sim.snapshot();
    assert_ne!(
        pre.block_time(),
        post.block_time(),
        "warp must change the captured block_time"
    );
    // Reverting the snapshot also restores the prior block time.
    let pre_block_time = pre.block_time();
    sim.revert_to(pre);
    let reverted = sim.snapshot();
    assert_eq!(
        pre_block_time,
        reverted.block_time(),
        "revert_to must roll the block_time back"
    );
}

#[tokio::test]
async fn expect_revert_catches_unknown_circuit_name() {
    let mut sim = fresh_counter_sim().await;
    let snap_pre = sim.snapshot();
    let err = sim
        .expect_revert(ExpectedRevert::Any, "nonexistent_circuit", Value::Null)
        .await
        .expect("nonexistent circuit must error");
    let msg = format!("{err}");
    assert!(
        msg.contains("nonexistent_circuit") || msg.contains("circuit"),
        "error message should mention the circuit, got: {msg}"
    );
    // State must be intact — expect_revert rewinds on its own.
    let snap_post = sim.snapshot();
    assert_eq!(
        format!("{:?}", snap_pre.contract_state().data),
        format!("{:?}", snap_post.contract_state().data),
        "expect_revert must leave state untouched"
    );
}

#[tokio::test]
async fn expect_revert_rejects_a_successful_call() {
    let mut sim = fresh_counter_sim().await;
    let result = sim
        .expect_revert(ExpectedRevert::Any, "increment", Value::Null)
        .await;
    assert!(
        result.is_err(),
        "expect_revert must surface an error when the inner circuit succeeds"
    );
    let msg = format!("{}", result.unwrap_err());
    assert!(
        msg.contains("succeeded") && msg.contains("revert"),
        "error must explain the contract: {msg}"
    );
}

#[tokio::test]
async fn expect_revert_with_substring_matches_message() {
    let mut sim = fresh_counter_sim().await;
    let err = sim
        .expect_revert(
            ExpectedRevert::contains("nonexistent_circuit"),
            "nonexistent_circuit",
            Value::Null,
        )
        .await
        .expect("substring match must accept this error");
    assert!(format!("{err}").contains("nonexistent_circuit"));
}

#[tokio::test]
async fn fuzz_runs_scenario_n_times_and_aggregates_outcomes() {
    let mut sim = fresh_counter_sim().await;
    let report = sim
        .fuzz(FuzzConfig::runs(8).with_seed(1234), |s, _rng| {
            Box::pin(async move {
                // Ignore the rng — counter has no args. Each
                // iteration re-runs `increment` against the baseline
                // (which `fuzz` reverts before each iteration).
                s.call("increment", Value::Null).await.map(|_| ())
            })
        })
        .await;
    assert_eq!(report.runs, 8);
    assert_eq!(report.passed(), 8);
    assert_eq!(report.failed(), 0);
    assert!(report.first_failure().is_none());
    for (i, outcome) in report.outcomes.iter().enumerate() {
        assert_eq!(outcome.seed, 1234 + i as u64);
        assert_eq!(outcome.iteration, i);
    }
}

#[tokio::test]
async fn fuzz_records_failures_with_seed_for_repro() {
    let mut sim = fresh_counter_sim().await;
    let report = sim
        .fuzz(FuzzConfig::runs(3), |s, _rng| {
            Box::pin(async move {
                // Always-failing scenario.
                s.call("definitely_not_a_real_circuit", Value::Null)
                    .await
                    .map(|_| ())
            })
        })
        .await;
    assert_eq!(report.runs, 3);
    assert_eq!(report.failed(), 3);
    let f = report.first_failure().expect("at least one failure");
    assert_eq!(f.seed, 0);
    assert!(
        f.error
            .as_deref()
            .map(|e| e.contains("definitely_not_a_real_circuit"))
            .unwrap_or(false),
        "failure should carry the underlying error: {:?}",
        f.error
    );
}

#[tokio::test]
async fn coverage_records_every_call_with_success_flag() {
    let mut sim = fresh_counter_sim().await;
    sim.call("increment", Value::Null).await.unwrap();
    sim.call("increment", Value::Null).await.unwrap();
    let cov = sim.coverage();
    assert_eq!(cov.total_hits(), 2);
    assert_eq!(cov.unique_circuits(), 1);
    let per = cov.per_circuit();
    let stats = per.get("increment").expect("increment recorded");
    assert_eq!(stats.calls, 2);
    assert_eq!(stats.successes, 2);
    assert_eq!(stats.failures, 0);
}

#[tokio::test]
async fn coverage_distinguishes_success_from_failure() {
    let mut sim = fresh_counter_sim().await;
    sim.call("increment", Value::Null).await.unwrap();
    let _ = sim.call("nonexistent", Value::Null).await;
    let per = sim.coverage().per_circuit();
    assert_eq!(per["increment"].successes, 1);
    assert_eq!(per["increment"].failures, 0);
    assert_eq!(per["nonexistent"].calls, 1);
    assert_eq!(per["nonexistent"].failures, 1);
}

#[tokio::test]
async fn coverage_against_roster_reports_uncovered_circuits() {
    let mut sim = fresh_counter_sim().await;
    sim.call("increment", Value::Null).await.unwrap();
    let roster = vec!["increment".to_owned(), "decrement".to_owned()];
    let report = sim.coverage().against_roster(&roster);
    assert_eq!(report.total_declared, 2);
    assert_eq!(report.covered, vec!["increment".to_owned()]);
    assert_eq!(report.uncovered, vec!["decrement".to_owned()]);
    assert!(!report.fully_covered());
    assert!((report.ratio() - 0.5).abs() < f64::EPSILON);
}

#[tokio::test]
async fn coverage_lcov_carries_function_lines_per_circuit() {
    let mut sim = fresh_counter_sim().await;
    sim.call("increment", Value::Null).await.unwrap();
    sim.call("increment", Value::Null).await.unwrap();
    let lcov = sim.coverage().lcov("counter.compact");
    assert!(lcov.contains("SF:counter.compact"));
    assert!(lcov.contains("FN:0,increment"));
    assert!(lcov.contains("FNDA:2,increment"));
    assert!(lcov.contains("end_of_record"));
}

#[tokio::test]
async fn coverage_clear_resets_hit_buffer() {
    let mut sim = fresh_counter_sim().await;
    sim.call("increment", Value::Null).await.unwrap();
    assert_eq!(sim.coverage().total_hits(), 1);
    sim.coverage_mut().clear();
    assert_eq!(sim.coverage().total_hits(), 0);
}

#[tokio::test]
async fn fuzz_reverts_simulator_to_baseline_after_run() {
    let mut sim = fresh_counter_sim().await;
    let baseline_state = format!("{:?}", sim.contract_state().data);
    let _report = sim
        .fuzz(FuzzConfig::runs(4), |s, _rng| {
            Box::pin(async move { s.call("increment", Value::Null).await.map(|_| ()) })
        })
        .await;
    let after_state = format!("{:?}", sim.contract_state().data);
    assert_eq!(
        baseline_state, after_state,
        "fuzz must restore the baseline state on exit"
    );
}
