//! Snapshot tests via `insta`.  Committed expected output per
//! fixture so any change to emitted source surfaces as a reviewable
//! diff in the PR.

use std::path::PathBuf;

use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_codegen::{emit, Lang};

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("test-fixtures/contracts");
    p.push(name);
    p
}

fn snapshot(name: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Rust).unwrap();
    insta::with_settings!({
        snapshot_path => "snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(format!("{name}_rs"), out.source);
    });
}

#[test]
fn counter_snapshot() {
    snapshot("counter");
}

#[test]
fn registry_snapshot() {
    snapshot("registry");
}

#[test]
fn mint_snapshot() {
    snapshot("mint");
}

#[test]
fn vault_snapshot() {
    snapshot("vault");
}
