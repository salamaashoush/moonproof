//! Snapshot tests pinning the typed-signature rendering for every
//! exported provable circuit across the four shipping fixtures.
//!
//! Run `cargo insta review -p moonproof-cli` after intentional IR /
//! emitter changes to accept new snapshots.

use std::path::PathBuf;

use insta::assert_snapshot;
use moonproof_cli::contract_args::render_signature;
use moonproof_runtime_ir::ir::RuntimeIr;

fn fixture_ir(name: &str) -> RuntimeIr {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("../test-fixtures/contracts");
    p.push(name);
    p.push("runtime-ir.json");
    let raw = std::fs::read_to_string(&p).unwrap_or_else(|e| {
        panic!("reading {}: {e}", p.display());
    });
    serde_json::from_str(&raw).expect("runtime-ir parses")
}

fn render_circuits(name: &str) -> String {
    let ir = fixture_ir(name);
    let mut lines = Vec::new();
    for c in &ir.circuits {
        if !(c.exported && c.proof) {
            continue;
        }
        lines.push(render_signature(&c.name, &c.arguments));
    }
    lines.sort();
    lines.join("\n")
}

#[test]
fn fixture_counter_signatures() {
    assert_snapshot!("counter", render_circuits("counter"));
}

#[test]
fn fixture_registry_signatures() {
    assert_snapshot!("registry", render_circuits("registry"));
}

#[test]
fn fixture_mint_signatures() {
    assert_snapshot!("mint", render_circuits("mint"));
}

#[test]
fn fixture_vault_signatures() {
    assert_snapshot!("vault", render_circuits("vault"));
}
