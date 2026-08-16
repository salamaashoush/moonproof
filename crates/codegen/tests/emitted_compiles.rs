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

/// The workspace's `[patch.crates-io]` block, verbatim.
///
/// The scratch crate declares its own `[workspace]`, so it is not a
/// member of ours and inherits none of our patches. It still depends on
/// `moonproof-runtime`, whose ledger-9 side needs entries that do not
/// exist on crates.io at the required versions (`midnight-zkir ^2.2.0`
/// resolves to nothing there — 2.1.0 is the newest published). Without
/// the patches the scratch build fails at resolution, before it ever
/// type-checks the emitted code the test is actually about.
///
/// Copied from the root manifest rather than restated so the two cannot
/// drift as ledger pins move.
fn workspace_patch_section(workspace: &std::path::Path) -> String {
    let manifest = std::fs::read_to_string(workspace.join("Cargo.toml"))
        .expect("read workspace Cargo.toml");
    let Some(start) = manifest.find("[patch.crates-io]") else {
        return String::new();
    };
    // Runs to the next top-level table, or to EOF.
    let rest = &manifest[start + "[patch.crates-io]".len()..];
    let end = rest
        .find("\n[")
        .map_or(manifest.len(), |i| start + "[patch.crates-io]".len() + i);
    manifest[start..end].to_owned()
}

fn check_one(name: &str) {
    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Rust).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let crate_dir = scratch.path();

    let workspace = workspace_root();
    let runtime_path = workspace.join("crates/runtime");
    let runtime_ir_path = workspace.join("crates/runtime-ir");
    let test_path = workspace.join("crates/test");

    std::fs::create_dir_all(crate_dir.join("src")).unwrap();

    // Mirrors `templates/rust/counter/Cargo.toml.tmpl`'s
    // `[dependencies]`, minus the lifecycle crates the emit does not
    // name. `moonproof-runtime` + `moonproof-runtime-ir` back the
    // compute surface (Contract + circuits + initial_state + ledger);
    // `moonproof-test` + `anyhow` back the `Contract` impl and
    // `impl_calls!` expansion that `rust/test_handles.rs` emits.
    // Deploy/call/submit stay out — they live in moonproof-contracts
    // and are reached through `contract.executable()`.
    let cargo_toml = format!(
        r#"[package]
name = "emit_{name}"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
moonproof-runtime = {{ path = "{rt}" }}
moonproof-runtime-ir = {{ path = "{rt_ir}" }}
moonproof-test = {{ path = "{test}" }}
anyhow = "1"
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"

[workspace]
{patches}
"#,
        rt = runtime_path.display(),
        rt_ir = runtime_ir_path.display(),
        test = test_path.display(),
        patches = workspace_patch_section(&workspace),
    );
    std::fs::write(crate_dir.join("Cargo.toml"), cargo_toml).unwrap();

    let runtime_ir_filename = out.runtime_ir_filename.clone();
    if !out.runtime_ir_cbor.is_empty() {
        std::fs::write(crate_dir.join("src").join(&runtime_ir_filename), &out.runtime_ir_cbor)
            .unwrap();
    }
    let lib_rs = "#![allow(unused, clippy::all, clippy::pedantic)]\n\npub mod contract;\n";
    std::fs::write(crate_dir.join("src/lib.rs"), lib_rs).unwrap();
    std::fs::write(crate_dir.join("src/contract.rs"), &out.source).unwrap();

    let target_dir = workspace.join("target/codegen-emit-check");
    let status = Command::new(env!("CARGO"))
        .arg("check")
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
    check_one("vault");
}
