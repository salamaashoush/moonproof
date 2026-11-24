//! Per-fixture Ruby emit gate. Runs `ruby -c <file>` against every
//! emitted contract source — Ruby's syntax check, no runtime imports
//! are resolved.
//!
//! Gated `#[ignore]`. Skips gracefully when `ruby` is not on PATH so
//! local dev environments without the toolchain don't fail the suite.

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
    if Command::new("ruby").arg("--version").output().is_err() {
        eprintln!("ruby not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Ruby).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let src = scratch.path().join(&out.source_filename);
    std::fs::write(&src, &out.source).unwrap();

    let status = Command::new("ruby")
        .arg("-c")
        .arg(&src)
        .status()
        .expect("ruby -c");
    assert!(
        status.success(),
        "emitted Ruby source for `{name}` failed `ruby -c` (file: {})",
        src.display()
    );
}

#[test]
#[ignore = "shells out to ruby; opt in with --ignored"]
fn counter_ruby_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to ruby; opt in with --ignored"]
fn registry_ruby_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to ruby; opt in with --ignored"]
fn mint_ruby_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to ruby; opt in with --ignored"]
fn vault_ruby_compiles() {
    check_one("vault");
}

#[test]
#[ignore = "shells out to ruby; opt in with --ignored"]
fn curve_points_ruby_compiles() {
    check_one("curve_points");
}
