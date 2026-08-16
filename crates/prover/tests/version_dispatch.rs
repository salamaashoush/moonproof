//! Regression tests for the v2 / v3 ZKIR dispatch layer.
//!
//! Compactc emits two flavours of `.zkir` JSON depending on whether
//! `--feature-zkir-v3` is passed. The prover must transparently load
//! either via `ProverEngine::parse_zkir`, mirroring the upstream
//! proof-server's `versioned_ir` shape.

use moonproof_prover::{parse_zkir_json, ProverEngine};
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/fixtures");
    p.push(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

#[test]
fn parses_v2_zkir_via_engine_parse() {
    let json = fixture("counter_increment_v2.zkir");
    let ir = ProverEngine::parse_zkir(&json).expect("v2 .zkir parses");
    assert_eq!(ir.major(), 2, "expected v2 major");
    assert!(ir.k() > 0, "k must be positive");
}

/// ZKIR v3 belongs to the ledger-9 proof stack, so what "correct"
/// means here depends on the generation this binary was built against.
/// On ledger 9 the IR must parse; on ledger 8 it must be refused with
/// the diagnostic that names the missing stack, never a bare
/// "unrecognized".
#[test]
fn parses_v3_zkir_via_engine_parse() {
    let json = fixture("counter_increment_v3.zkir");
    let parsed = ProverEngine::parse_zkir(&json);
    if moonproof_ledger::HAS_ZKIR_V3 {
        let ir = parsed.expect("v3 .zkir parses on the ledger-9 stack");
        assert_eq!(ir.major(), 3, "expected v3 major");
        assert!(ir.k() > 0, "k must be positive");
    } else {
        let msg = format!("{}", parsed.err().expect("v3 must not parse on ledger 8"));
        assert!(
            msg.contains("ledger-9"),
            "ledger-8 build must explain that v3 needs the ledger-9 stack, got: {msg}"
        );
    }
}

#[test]
fn parses_v2_via_free_function() {
    let json = fixture("counter_increment_v2.zkir");
    let ir = parse_zkir_json(&json).expect("v2 parses");
    assert_eq!(ir.major(), 2);
    assert_eq!(ir.k(), ProverEngine::circuit_k(&ir));
}

#[test]
fn parses_v3_via_free_function() {
    let json = fixture("counter_increment_v3.zkir");
    let parsed = parse_zkir_json(&json);
    if moonproof_ledger::HAS_ZKIR_V3 {
        let ir = parsed.expect("v3 parses on the ledger-9 stack");
        assert_eq!(ir.major(), 3);
        assert_eq!(ir.k(), ProverEngine::circuit_k(&ir));
    } else {
        assert!(parsed.is_err(), "v3 must not parse on ledger 8");
    }
}

#[test]
fn rejects_invalid_json() {
    let err = parse_zkir_json("{ \"not\": \"a zkir\" }")
        .expect_err("bogus JSON must not parse as v2 or v3");
    let msg = format!("{err}");
    assert!(
        msg.contains("not v2 or v3") || msg.contains("ZKIR"),
        "expected version-mismatch diagnostic, got: {msg}"
    );
}

#[test]
fn parse_and_analyze_works_for_both_versions() {
    let mut cases: Vec<(&str, u8)> = vec![("counter_increment_v2.zkir", 2u8)];
    if moonproof_ledger::HAS_ZKIR_V3 {
        cases.push(("counter_increment_v3.zkir", 3u8));
    }
    for (name, expected_major) in cases {
        let json = fixture(name);
        let (ir, k) = ProverEngine::parse_and_analyze(&json)
            .unwrap_or_else(|e| panic!("parse_and_analyze {name}: {e}"));
        assert_eq!(ir.major(), expected_major, "{name}");
        assert_eq!(k, ir.k(), "{name}: k mismatch");
    }
}
