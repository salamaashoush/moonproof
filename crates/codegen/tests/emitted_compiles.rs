//! End-to-end check: emit Rust bindings for every fixture contract,
//! drop them in a scratch crate that depends on `moonproof-runtime` via
//! its workspace path, and run `cargo check`. Catches projection /
//! walker integration regressions that the snapshot-style unit tests
//! miss (those only assert string substrings).
//!
//! Gated `#[ignore]` so the default `cargo test` doesn't pay the
//! cargo-check round-trip per run; CI / pre-commit runs it via
//! `cargo test -p moonproof-codegen -- --ignored`.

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
    check_one_with_extra(name, "");
}

fn check_one_with_extra(name: &str, extra_lib_rs: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Rust).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let crate_dir = scratch.path();

    let workspace = workspace_root();
    let moonproof_path = workspace.join("crates/moonproof");

    std::fs::create_dir_all(crate_dir.join("src")).unwrap();

    // Consumer crates depend ONLY on the single top-level `moonproof`
    // umbrella crate — zero internal `moonproof-*`, `serde`, or `anyhow`
    // dependencies required for codegen output to compile.
    let cargo_toml = format!(
        r#"[package]
name = "emit_{name}"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
moonproof = {{ path = "{mp}" }}

[workspace]
"#,
        mp = moonproof_path.display(),
    );
    std::fs::write(crate_dir.join("Cargo.toml"), cargo_toml).unwrap();
    let ws_lock = workspace.join("Cargo.lock");
    if ws_lock.is_file() {
        let _ = std::fs::copy(&ws_lock, crate_dir.join("Cargo.lock"));
    }

    let runtime_ir_filename = out.runtime_ir_filename.clone();
    if !out.runtime_ir_cbor.is_empty() {
        std::fs::write(
            crate_dir.join("src").join(&runtime_ir_filename),
            &out.runtime_ir_cbor,
        )
        .unwrap();
    }
    let lib_rs = format!(
        "#![allow(unused, clippy::all, clippy::pedantic)]\n\npub mod contract;\n{extra_lib_rs}\n"
    );
    std::fs::write(crate_dir.join("src/lib.rs"), lib_rs).unwrap();
    std::fs::write(crate_dir.join("src/contract.rs"), &out.source).unwrap();

    let target_dir = workspace.join("target/codegen-emit-check");
    let status = Command::new(env!("CARGO"))
        .arg("check")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .status()
        .expect("cargo check");
    assert!(
        status.success(),
        "generated Rust source for `{name}` failed to type-check; see output above"
    );
}

#[test]
#[ignore = "spawns cargo check; opt in with --ignored"]
fn counter_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "spawns cargo check; opt in with --ignored"]
fn registry_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "spawns cargo check; opt in with --ignored"]
fn mint_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "spawns cargo check; opt in with --ignored"]
fn vault_compiles() {
    check_one_with_extra(
        "vault",
        r"
fn _assert_mock_witnesses_contract_and_calls() {
    fn assert_contract<C: ::moonproof::test::Contract>() {}
    fn assert_calls<T: contract::VaultCalls>() {}
    assert_contract::<contract::Vault<contract::DefaultVaultWitnesses>>();
    assert_contract::<contract::Vault<contract::MockVaultWitnesses>>();
    assert_calls::<::moonproof::test::Deployed<contract::Vault<contract::DefaultVaultWitnesses>>>();
    assert_calls::<::moonproof::test::Deployed<contract::Vault<contract::MockVaultWitnesses>>>();
}
",
    );
}

#[test]
#[ignore = "spawns cargo check; opt in with --ignored"]
fn curve_points_compiles() {
    check_one("curve_points");
}
