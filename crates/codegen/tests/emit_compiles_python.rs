//! Per-fixture Python emit gate. Runs `python3 -m py_compile <file>`
//! against every emitted contract source — purely a syntax check
//! (no runtime imports are resolved). Catches regressions in the
//! Python emitter that snapshot-style substring asserts miss.
//!
//! Gated `#[ignore]` so the default `cargo test` doesn't shell out to
//! python; CI runs `cargo test -p moonproof-codegen -- --ignored`.

use std::path::PathBuf;
use std::process::Command;

use moonproof_codegen::{emit, Lang};
use moonproof_codegen_core::load_typed_contract_ir;

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p
}

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = workspace_root();
    p.push("crates/test-fixtures/contracts");
    p.push(name);
    p
}

fn check_one(name: &str) {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("python3 not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Python).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let src = scratch.path().join(&out.source_filename);
    std::fs::write(&src, &out.source).unwrap();

    let status = Command::new("python3")
        .args(["-m", "py_compile"])
        .arg(&src)
        .status()
        .expect("python3 -m py_compile");
    assert!(
        status.success(),
        "emitted Python source for `{name}` failed py_compile (file: {})",
        src.display()
    );
}

#[test]
#[ignore = "shells out to python3; opt in with --ignored"]
fn counter_python_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to python3; opt in with --ignored"]
fn registry_python_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to python3; opt in with --ignored"]
fn mint_python_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to python3; opt in with --ignored"]
fn vault_python_compiles() {
    check_one("vault");
}

#[test]
#[ignore = "shells out to python3; opt in with --ignored"]
fn curve_points_python_compiles() {
    check_one("curve_points");
}
