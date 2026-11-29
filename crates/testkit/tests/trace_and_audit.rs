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
