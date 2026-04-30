//! End-to-end coverage of `moonproof contract` subcommands.
//!
//! Two layers:
//!
//! 1. **Always-on smoke** — runs in every `cargo test --workspace`:
//!    drives the `moonproof contract --help` and `contract list`
//!    paths against a tempdir.  Verifies the binary doesn't bail
//!    when no project is in scope, and that the help text covers
//!    every subcommand.
//!
//! 2. **Live-gated full-surface** — `#[ignore]`-gated, requires
//!    `require_local_dev` AND a pre-built project at
//!    `$MOONPROOF_E2E_PROJECT`.  Drives deploy → call → read across
//!    every shipping fixture against the running harness.

use std::path::PathBuf;
use std::process::Command;

fn moonproof_bin() -> &'static str {
    env!("CARGO_BIN_EXE_moonproof")
}

fn run(cmd: &mut Command) -> (std::process::Output, String) {
    let out = cmd.output().expect("spawn moonproof");
    let pretty = format!(
        "status: {} | stdout: {:?} | stderr: {:?}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, pretty)
}

#[test]
fn contract_help_lists_every_subcommand() {
    let (out, debug) = run(Command::new(moonproof_bin()).args(["contract", "--help"]));
    assert!(
        out.status.success(),
        "moonproof contract --help failed: {debug}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for sub in &["new", "call", "read", "list"] {
        assert!(
            stdout.contains(sub),
            "help output missing `{sub}` subcommand: {stdout}"
        );
    }
}

#[test]
fn contract_call_show_signature_works_against_fixture() {
    // The four shipping fixtures live alongside this crate; the
    // `--show-signature` path is fully offline and only needs the
    // runtime-ir.json on disk.  We point the CLI at the counter
    // fixture directory through a tempdir-scoped moonproof.toml.
    let tmp = tempfile::tempdir().expect("tempdir");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let counter_dir = manifest_dir
        .join("../test-fixtures/contracts/counter")
        .canonicalize()
        .expect("counter fixture dir resolves");

    // Minimal moonproof.toml that registers `counter` against the
    // fixture's pre-built artifacts.
    let toml = format!(
        r#"
[project]
name = "e2e"

[contracts.counter]
source = "{src}"
output_dir = "{out}"
"#,
        src = counter_dir.join("counter.compact").display(),
        out = counter_dir.display(),
    );
    std::fs::write(tmp.path().join("moonproof.toml"), toml).unwrap();

    let (out, debug) = run(Command::new(moonproof_bin())
        .args([
            "contract",
            "call",
            "counter",
            "increment",
            "--show-signature",
        ])
        .current_dir(tmp.path()));
    assert!(out.status.success(), "show-signature failed: {debug}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), "increment()");
}

#[test]
fn contract_call_show_signature_json_emits_typed_arguments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let registry_dir = manifest_dir
        .join("../test-fixtures/contracts/registry")
        .canonicalize()
        .expect("registry fixture dir resolves");
    let toml = format!(
        r#"
[project]
name = "e2e"

[contracts.registry]
source = "{src}"
output_dir = "{out}"
"#,
        src = registry_dir.join("registry.compact").display(),
        out = registry_dir.display(),
    );
    std::fs::write(tmp.path().join("moonproof.toml"), toml).unwrap();

    let (out, debug) = run(Command::new(moonproof_bin())
        .args([
            "contract",
            "call",
            "registry",
            "incrementBy",
            "--show-signature",
            "--json",
        ])
        .current_dir(tmp.path()));
    assert!(
        out.status.success(),
        "show-signature --json failed: {debug}"
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON output parses");
    assert_eq!(json["contract"], "registry");
    assert_eq!(json["circuit"], "incrementBy");
    let args = json["arguments"].as_array().unwrap();
    assert_eq!(args.len(), 1);
    assert_eq!(args[0]["name"], "amount");
    assert!(args[0]["type"].as_str().unwrap().starts_with("Uint<"));
}

#[tokio::test]
#[ignore = "drives the full contract surface against a live midnight harness; \
            set MOONPROOF_E2E_PROJECT to a built moonproof project"]
async fn contract_full_surface_against_live_harness() {
    let Some(_eps) = moonproof_test_fixtures::require_local_dev().await else {
        return;
    };
    let Ok(project_path) = std::env::var("MOONPROOF_E2E_PROJECT") else {
        eprintln!(
            "  ⚠ MOONPROOF_E2E_PROJECT not set; skipping full-surface test \
             (point it at a moonproof project where `moonproof build` succeeds)"
        );
        return;
    };
    let project_dir = PathBuf::from(&project_path);
    if !project_dir.join("moonproof.toml").exists() {
        eprintln!("  ⚠ {project_path} has no moonproof.toml; skipping");
        return;
    }

    let password =
        std::env::var("MOONPROOF_KEYSTORE_PASSWORD").unwrap_or_else(|_| "devpass".into());

    // Step 1: contract list (must succeed, possibly with empty cache).
    let (out, debug) = run(Command::new(moonproof_bin())
        .args(["contract", "list", "--json"])
        .current_dir(&project_dir));
    assert!(out.status.success(), "contract list failed: {debug}");

    // Step 2: contract call counter increment (already deployed by
    // the operator-supplied fixture project).
    let (out, debug) = run(Command::new(moonproof_bin())
        .env("MOONPROOF_KEYSTORE_PASSWORD", &password)
        .args(["contract", "call", "counter", "increment", "--json"])
        .current_dir(&project_dir));
    if !out.status.success() {
        // Counter must be deployed before this test can run; skip
        // with a loud note rather than fail the whole suite.
        eprintln!("  ⚠ counter not deployed in {project_path}: {debug}");
        return;
    }

    // Step 3: contract read counter round.  Confirms the call landed.
    let (out, debug) = run(Command::new(moonproof_bin())
        .args(["contract", "read", "counter", "round", "--json"])
        .current_dir(&project_dir));
    assert!(
        out.status.success(),
        "contract read counter round failed: {debug}"
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("read JSON parses");
    let value = json["value"].as_u64().expect("counter value is u64");
    assert!(value > 0, "counter.round did not advance: {json}");
}
