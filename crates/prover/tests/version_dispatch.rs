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

#[test]
fn parses_v3_zkir_via_engine_parse() {
    let json = fixture("counter_increment_v3.zkir");
    let ir = ProverEngine::parse_zkir(&json).expect("v3 .zkir parses");
    assert_eq!(ir.major(), 3, "expected v3 major");
    assert!(ir.k() > 0, "k must be positive");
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
    let ir = parse_zkir_json(&json).expect("v3 parses");
    assert_eq!(ir.major(), 3);
    assert_eq!(ir.k(), ProverEngine::circuit_k(&ir));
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
    for (name, expected_major) in [
        ("counter_increment_v2.zkir", 2u8),
        ("counter_increment_v3.zkir", 3u8),
    ] {
        let json = fixture(name);
        let (ir, k) = ProverEngine::parse_and_analyze(&json)
            .unwrap_or_else(|e| panic!("parse_and_analyze {name}: {e}"));
        assert_eq!(ir.major(), expected_major, "{name}");
        assert_eq!(k, ir.k(), "{name}: k mismatch");
    }
}
