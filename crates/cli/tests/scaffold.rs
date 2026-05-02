//! End-to-end scaffold tests for `moonproof init`.
//!
//! Each test points the scaffolder at the in-repo `templates/` tree
//! via `--local-templates` so the suite never hits the network and
//! doesn't depend on the binary's bundled extraction cache.

use std::path::PathBuf;

use moonproof_cli::cli::{DepMode, InitArgs, Language};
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
        deps: DepMode::Https,
        workspace_root: None,
        deps_version: None,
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

    let cargo_cfg = std::fs::read_to_string(project.join(".cargo/config.toml")).unwrap();
    assert!(
        cargo_cfg.contains("git-fetch-with-cli = true"),
        ".cargo/config.toml enables system git for private repo auth"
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
fn rust_scaffold_with_ssh_deps_emits_ssh_url() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_ssh", Language::Rust);
    args.deps = DepMode::Ssh;
    init::run_at(tmp.path(), args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_ssh/Cargo.toml")).unwrap();
    assert!(
        cargo.contains("ssh://git@github.com/salamaashoush/moonproof.git"),
        "ssh URL emitted: {cargo}"
    );
    assert!(
        !cargo.contains("https://github.com/salamaashoush/moonproof"),
        "https URL absent in ssh mode: {cargo}"
    );
}

#[test]
fn rust_scaffold_with_local_paths_emits_path_deps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workspace = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .unwrap();
    let mut args = args_for("hello_local", Language::Rust);
    args.deps = DepMode::LocalPaths;
    args.workspace_root = Some(workspace.clone());
    init::run_at(tmp.path(), args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_local/Cargo.toml")).unwrap();
    assert!(cargo.contains("path = \""), "path = emitted: {cargo}");
    assert!(
        cargo.contains("crates/runtime"),
        "runtime path includes crates/runtime: {cargo}"
    );
    assert!(
        cargo.contains("crates/harness"),
        "harness path includes crates/harness: {cargo}"
    );
    assert!(
        !cargo.contains("github.com"),
        "no github URLs in local-paths mode: {cargo}"
    );
}

#[test]
fn rust_scaffold_with_crates_io_emits_bare_version() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_crates", Language::Rust);
    args.deps = DepMode::CratesIo;
    args.deps_version = Some("0.5.2".into());
    init::run_at(tmp.path(), args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_crates/Cargo.toml")).unwrap();
    assert!(
        cargo.contains("moonproof-runtime = \"0.5.2\""),
        "crates.io version emitted: {cargo}"
    );
    assert!(
        !cargo.contains("github.com"),
        "no github URL in crates-io mode: {cargo}"
    );
    assert!(
        !cargo.contains("path = "),
        "no path = in crates-io mode: {cargo}"
    );
}

#[test]
fn rust_scaffold_with_tag_ref_pins_via_tag_field() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_tag", Language::Rust);
    // Skip git fetch — local templates means `--ref` only flows into deps emission.
    args.git_ref = Some("v0.1.0".into());
    init::run_at(tmp.path(), args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_tag/Cargo.toml")).unwrap();
    assert!(
        cargo.contains("tag = \"v0.1.0\""),
        "v* ref pins via `tag = `: {cargo}"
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
