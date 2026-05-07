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

fn ts_snapshot(name: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Ts).unwrap();
    // The base64-encoded CBOR varies depending on serializer ordering;
    // strip the line so the snapshot remains stable across runs but
    // still asserts the surrounding shape.
    let scrubbed: String = out
        .source
        .lines()
        .map(|line| {
            if line.starts_with("export const RUNTIME_IR_CBOR_BASE64 = ") {
                "export const RUNTIME_IR_CBOR_BASE64 = \"<scrubbed>\";".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    insta::with_settings!({
        snapshot_path => "snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, {
        insta::assert_snapshot!(format!("{name}_ts"), scrubbed);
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

#[test]
fn counter_ts_snapshot() {
    ts_snapshot("counter");
}

#[test]
fn registry_ts_snapshot() {
    ts_snapshot("registry");
}

#[test]
fn mint_ts_snapshot() {
    ts_snapshot("mint");
}

#[test]
fn vault_ts_snapshot() {
    ts_snapshot("vault");
}
