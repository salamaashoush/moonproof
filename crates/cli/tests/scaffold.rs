//! End-to-end scaffold tests for `moonproof init`.
//!
//! Each test points the scaffolder at the in-repo `templates/` tree
//! via `--local-templates` so the suite never hits the network and
//! doesn't depend on the binary's bundled extraction cache.

use std::path::PathBuf;

use moonproof_cli::cli::{InitArgs, Language};
use moonproof_cli::commands::init;

fn repo_templates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("templates")
        .canonicalize()
        .expect("repo templates dir exists")
}

fn args_for(name: &str, language: Language) -> InitArgs {
    InitArgs {
        name: name.to_string(),
        language,
        template: "counter".into(),
        git_ref: None,
        source: None,
        offline: false,
        local_templates: Some(repo_templates_dir()),
    }
}

#[test]
fn rust_counter_scaffold_emits_expected_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init::run_at(tmp.path(), args_for("hello_rs", Language::Rust)).expect("scaffold");

    let project = tmp.path().join("hello_rs");
    for rel in [
        "Cargo.toml",
        "build.rs",
        "moonproof.toml",
        "README.md",
        ".gitignore",
        "src/main.rs",
        "src/contracts/mod.rs",
        "contracts/counter.compact",
        "tests/circuit_simulation.rs",
        "tests/sandbox_integration.rs",
    ] {
        assert!(
            project.join(rel).is_file(),
            "expected scaffold file {rel} to exist"
        );
    }

    let cargo = std::fs::read_to_string(project.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("name = \"hello_rs\""), "Cargo.toml has substituted name");
    assert!(
        cargo.contains("github.com/salamaashoush/moonproof"),
        "github links preserved in Cargo.toml"
    );
    assert!(
        cargo.contains("moonproof-simulator"),
        "Cargo.toml pulls in moonproof-simulator for the layer-2 test"
    );
    assert!(
        cargo.contains("moonproof-harness"),
        "Cargo.toml pulls in moonproof-harness for the sandbox test"
    );

    let toml = std::fs::read_to_string(project.join("moonproof.toml")).unwrap();
    assert!(toml.contains("name = \"hello_rs\""));
    assert!(toml.contains("language = \"rust\""));

    let sandbox = std::fs::read_to_string(project.join("tests/sandbox_integration.rs")).unwrap();
    assert!(
        sandbox.contains("#[ignore"),
        "sandbox test is gated #[ignore] by default"
    );
}

#[test]
fn typescript_counter_scaffold_emits_expected_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init::run_at(tmp.path(), args_for("hello_ts", Language::Typescript)).expect("scaffold");

    let project = tmp.path().join("hello_ts");
    for rel in [
        "package.json",
        "tsconfig.json",
        "moonproof.toml",
        "README.md",
        ".gitignore",
        "src/index.ts",
        "contracts/counter.compact",
    ] {
        assert!(
            project.join(rel).is_file(),
            "expected scaffold file {rel} to exist"
        );
    }

    let pkg = std::fs::read_to_string(project.join("package.json")).unwrap();
    assert!(pkg.contains("\"name\": \"hello_ts\""));

    let toml = std::fs::read_to_string(project.join("moonproof.toml")).unwrap();
    assert!(toml.contains("language = \"typescript\""));
}

#[test]
fn refuses_to_overwrite_existing_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let pre_existing = tmp.path().join("collision");
    std::fs::create_dir(&pre_existing).unwrap();

    let err = init::run_at(tmp.path(), args_for("collision", Language::Rust))
        .expect_err("should refuse existing dir");
    assert!(
        err.to_string().contains("already exists"),
        "error mentions collision: {err}"
    );
}

#[test]
fn refuses_unimplemented_languages_with_clear_message() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let err = init::run_at(tmp.path(), args_for("hello_py", Language::Python))
        .expect_err("python language not yet shipping");
    assert!(
        err.to_string().contains("not yet shipping"),
        "error explains unimplemented language: {err}"
    );
}

#[test]
fn rejects_unknown_template_variant() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_x", Language::Rust);
    args.template = "does-not-exist".into();
    let err = init::run_at(tmp.path(), args).expect_err("missing template should error");
    let msg = err.to_string();
    assert!(msg.contains("not found"), "error mentions missing template: {msg}");
    assert!(msg.contains("counter"), "error lists known variants: {msg}");
}
