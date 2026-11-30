//! End-to-end tests for structured IR execution tracing and runtime
//! witness-exposure auditing against compiled fixture contracts.

use std::path::PathBuf;
use std::sync::Arc;

use moonproof_runtime::ir::error::Result as IrResult;
use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_testkit::{
    Account, Artifact, Chain, Holder, PrivacyAudit, PrivacyAuditMode, RuntimeValue, TraceEvent,
    TraceLevel,
};

fn fixture(name: &str) -> Artifact {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts")
        .join(name);
    Artifact::from_dir(name, &dir).expect("fixture loads")
}

#[derive(Debug)]
struct NoWitnesses;

impl Witnesses for NoWitnesses {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        _private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        panic!("unexpected witness {name}")
    }
}

#[derive(Debug)]
struct LocalCount;

impl Witnesses for LocalCount {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        assert_eq!(name, "localCount");
        let RuntimeValue::Int(count) = private else {
            panic!("expected Int private state, got {private:?}")
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*count),
            next_private_state: RuntimeValue::Int(count + 1),
        })
    }
}

fn alice() -> Account {
    Account::named(None, "alice").unwrap()
}

#[tokio::test]
async fn tracing_off_leaves_call_outcome_trace_empty() {
    let chain = Chain::simulator().with_trace_level(TraceLevel::Off);
    let counter = fixture("counter");
    let id = chain
        .deploy(
            &counter,
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let outcome = chain
        .call(id, "increment", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    assert!(outcome.trace.is_none());
}

#[tokio::test]
async fn full_trace_captures_circuit_witness_and_ledger_ops() {
    let chain = Chain::simulator().with_trace_level(TraceLevel::Full);
    let registry = fixture("registry");
    let id = chain
        .deploy(
            &registry,
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(42),
            &alice(),
        )
        .await
        .unwrap();
    let outcome = chain
        .call(id, "incrementBy", RuntimeValue::Int(7), &alice())
        .await
        .unwrap();
    let trace = outcome.trace.as_ref().expect("trace recorded");

    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitEnter { contract, circuit, depth: 0, .. }
            if contract == "registry" && circuit == "incrementBy"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::WitnessCall { contract, circuit, witness, observed: RuntimeValue::Int(42), .. }
            if contract == "registry" && circuit == "incrementBy" && witness == "localCount"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::LedgerOp { contract, .. } if contract == "registry"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitExit { contract, circuit, result: RuntimeValue::Int(42), depth: 0 }
            if contract == "registry" && circuit == "incrementBy"
    )));

    let rendered = trace.render();
    assert!(rendered.contains("registry.incrementBy(7)"));
    assert!(rendered.contains("witness localCount() => 42"));
    assert!(rendered.contains("return 42"));
}

#[tokio::test]
async fn calls_level_trace_records_frames_without_witness_or_ledger_noise() {
    let chain = Chain::simulator().with_trace_level(TraceLevel::Calls);
    let registry = fixture("registry");
    let id = chain
        .deploy(
            &registry,
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(10),
            &alice(),
        )
        .await
        .unwrap();
    let outcome = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice())
        .await
        .unwrap();
    let trace = outcome.trace.as_ref().expect("trace recorded");
    assert!(trace
        .events
        .iter()
        .any(|e| matches!(e, TraceEvent::CircuitEnter { .. })));
    assert!(trace
        .events
        .iter()
        .any(|e| matches!(e, TraceEvent::CircuitExit { .. })));
    assert!(!trace
        .events
        .iter()
        .any(|e| matches!(e, TraceEvent::WitnessCall { .. } | TraceEvent::LedgerOp { .. })));
}

#[derive(Debug)]
struct NextNonce;

impl Witnesses for NextNonce {
    fn invoke(
        &self,
        name: &str,
        _args: &RuntimeValue,
        private: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        assert_eq!(name, "nextNonce");
        let RuntimeValue::Int(n) = private else {
            panic!("expected Int private state, got {private:?}")
        };
        Ok(WitnessResult {
            observed: RuntimeValue::Int(*n),
            next_private_state: RuntimeValue::Int(n + 1),
        })
    }
}

fn contract_ref(address: [u8; 32]) -> RuntimeValue {
    let mut map = std::collections::BTreeMap::new();
    map.insert("bytes".to_owned(), RuntimeValue::Bytes(address.to_vec()));
    RuntimeValue::Object(map)
}

#[tokio::test]
async fn simulator_captures_partial_trace_on_assert_revert() {
    let timelock = fixture("timelock");
    let executable = Arc::new(
        moonproof_runtime::IrExecutable::new(
            Arc::clone(timelock.ir()),
            Arc::new(NextNonce),
        )
        .with_contract_name("timelock"),
    );
    let mut sim = moonproof_simulator::CircuitSimulator::deploy_as(
        executable,
        RuntimeValue::Int(100),
        alice().coin_public_key(),
        RuntimeValue::Int(0),
        moonproof_ledger::base_crypto::time::Timestamp::from_secs(0),
    )
    .await
    .unwrap()
    .with_trace_level(TraceLevel::Full);

    // Block time is 0 < unlock_time 100, so `open` must revert via assert.
    let err = sim.call("open", RuntimeValue::Null).await.unwrap_err();
    assert!(matches!(err, moonproof_simulator::SimulatorError::Reverted { .. }));
    let trace = sim.last_trace().expect("partial trace retained on revert");
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitEnter { contract, circuit, .. }
            if contract == "timelock" && circuit == "open"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::AssertFailed { contract, circuit, message, .. }
            if contract == "timelock" && circuit == "open" && message.contains("still locked")
    )));
    assert!(trace.render().contains("[REVERT] assert failed:"));
}

#[tokio::test]
async fn privacy_audit_records_witness_observations_in_report_mode() {
    let audit = Arc::new(PrivacyAudit::new());
    let chain = Chain::simulator()
        .with_trace_level(TraceLevel::Off)
        .with_privacy_audit_mode(PrivacyAuditMode::Report)
        .with_audit(Arc::clone(&audit));
    let registry = fixture("registry");
    let id = chain
        .deploy(
            &registry,
            RuntimeValue::Null,
            Arc::new(LocalCount),
            RuntimeValue::Int(0x1234_5678),
            &alice(),
        )
        .await
        .unwrap();
    let outcome = chain
        .call(id, "incrementBy", RuntimeValue::Int(1), &alice())
        .await
        .unwrap();
    // Tracing was Off, so CallOutcome.trace stays None even though auditing ran.
    assert!(outcome.trace.is_none());
    let report = audit.report();
    assert_eq!(report.calls_audited, 1);
    // `registry::incrementBy` returns `localCount()` without writing it to public
    // ledger state — no leak should be reported.
    assert_eq!(report.findings, Vec::new());
    assert_eq!(outcome.exposure_findings, Vec::new());
}

#[tokio::test]
async fn cross_contract_trace_indents_callee_frames() {
    let chain = Chain::simulator().with_trace_level(TraceLevel::Full);
    let probe = chain
        .deploy(
            &fixture("caller_probe"),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();
    let Holder::Contract(probe_address) = chain.holder(probe).await.unwrap() else {
        panic!("expected contract holder")
    };
    let proxy = chain
        .deploy(
            &fixture("caller_proxy"),
            contract_ref(probe_address),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice(),
        )
        .await
        .unwrap();

    let outcome = chain
        .call(proxy, "forward", RuntimeValue::Null, &alice())
        .await
        .unwrap();
    let trace = outcome.trace.as_ref().expect("trace recorded");
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitEnter { contract, circuit, depth: 0, .. }
            if contract == "caller_proxy" && circuit == "forward"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CrossContractCall { circuit, depth: 0, .. } if circuit == "capture"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitEnter { circuit, depth: 1, .. } if circuit == "capture"
    )));
    assert!(trace.events.iter().any(|e| matches!(
        e,
        TraceEvent::CircuitExit { circuit, depth: 1, .. } if circuit == "capture"
    )));
    let rendered = trace.render();
    assert!(rendered.contains("caller_proxy.forward()"));
    assert!(rendered.contains(".capture()"));
}

#[tokio::test]
async fn deep_ir_coverage_tracks_assert_pass_and_revert_and_exports_lcov() {
    let cov = Arc::new(moonproof_testkit::Coverage::default());
    let chain = Chain::simulator().with_coverage(Arc::clone(&cov));
    let timelock = fixture("timelock");
    let now = chain.now().await;
    let unlock_time = now + 100;
    let id = chain
        .deploy(
            &timelock,
            RuntimeValue::Int(i128::from(unlock_time)),
            Arc::new(NextNonce),
            RuntimeValue::Int(0),
            &alice(),
        )
        .await
        .unwrap();

    // First call reverts because block time < unlock_time.
    let err = chain
        .call(id, "open", RuntimeValue::Null, &alice())
        .await
        .unwrap_err();
    assert!(matches!(err, moonproof_testkit::Error::Reverted { .. }));

    // Advance clock past unlock_time so `open` succeeds.
    chain.advance(200).await;
    chain
        .call(id, "open", RuntimeValue::Null, &alice())
        .await
        .unwrap();

    let totals = cov.totals();
    assert_eq!(totals.exported_circuits_hit, 1);
    assert!(totals.asserts_total >= 1);
    assert!(totals.asserts_passed >= 1);
    assert!(totals.asserts_reverted >= 1);
    assert!(totals.ledger_ops_hit >= 1);

    let summary = cov.summary();
    assert!(summary.contains("IR coverage"));
    assert!(summary.contains("timelock"));

    let lcov = cov.to_lcov();
    assert!(lcov.contains("TN:timelock"));
    assert!(lcov.contains("SF:timelock.compact"));
    assert!(lcov.contains("FNDA:2,open"));
    assert!(lcov.contains("end_of_record"));

    // Multi-process write_to -> read_from round-trip preserves deep IR counts.
    let dir = std::env::temp_dir().join(format!("moonproof-cov-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    cov.write_to(&dir).unwrap();
    let merged = moonproof_testkit::Coverage::read_from(&dir).unwrap();
    assert_eq!(merged.totals(), totals);

    // Backward-compatible read of a legacy plain circuit-report JSON file.
    let legacy_path = dir.join("legacy.json");
    std::fs::write(
        &legacy_path,
        r#"{"counter":{"increment":{"succeeded":3,"reverted":0,"failed":0}}}"#,
    )
    .unwrap();
    let with_legacy = moonproof_testkit::Coverage::read_from(&dir).unwrap();
    assert_eq!(with_legacy.report()["counter"]["increment"].succeeded, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn privacy_audit_write_read_merge_and_static_prefix_allowlist() {
    let dir = std::env::temp_dir().join(format!("moonproof-audit-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let a = PrivacyAudit::new();
    let mut trace = moonproof_runtime::ExecutionTrace::new();
    trace.push(TraceEvent::WitnessCall {
        contract: "vault".into(),
        circuit: "withdraw".into(),
        witness: "secret_key".into(),
        args: RuntimeValue::Null,
        observed: RuntimeValue::Bytes(vec![0x11, 0x22, 0x33, 0x44, 0x55]),
        depth: 0,
    });
    let pub_bytes = vec![0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0xff];

    assert_eq!(a.record_trace(&trace, &pub_bytes).len(), 1);
    a.write_to(&dir).unwrap();

    let merged = PrivacyAudit::read_from(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(merged.report().calls_audited, 1);
    assert_eq!(merged.report().findings.len(), 1);
    assert!(merged.summary().contains("vault.withdraw"));

    // Static-style allowlist pattern (`MP001::vault.withdraw::witness:secret_key`)
    // suppresses dynamic findings too.
    let b = PrivacyAudit::new();
    b.allow("MP001::vault.withdraw::witness:secret_key");
    assert_eq!(b.record_trace(&trace, &pub_bytes), Vec::new());
}
