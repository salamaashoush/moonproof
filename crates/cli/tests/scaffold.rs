//! End-to-end scaffold tests for `moonproof init`.
//!
//! Each test points the scaffolder at the in-repo `templates/` tree
//! via `--local-templates` so the suite never hits the network and
//! doesn't depend on the binary's bundled extraction cache.

use std::path::PathBuf;
use std::process::Command;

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
        no_install: true,
        local_templates: Some(repo_templates_dir()),
        deps: Some(DepMode::Https),
        workspace_root: None,
        deps_version: None,
    }
}

#[test]
fn rust_counter_scaffold_emits_expected_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init::run_at(tmp.path(), &args_for("hello_rs", Language::Rust)).expect("scaffold");

    let project = tmp.path().join("hello_rs");
    for rel in [
        "Cargo.toml",
        "build.rs",
        "moonproof.toml",
        "README.md",
        "AGENTS.md",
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
    assert!(
        cargo.contains("name = \"hello_rs\""),
        "Cargo.toml has substituted name"
    );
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
    assert!(
        cargo.contains("moonproof-test"),
        "Cargo.toml pulls in moonproof-test for the typed test surface"
    );
    assert_eq!(
        cargo.matches("moonproof-test =").count(),
        1,
        "moonproof-test appears once (in [dev-dependencies]), not duplicated in [dependencies]: {cargo}"
    );
    assert!(
        cargo.contains("moonproof-testkit ="),
        "Cargo.toml pulls in moonproof-testkit in [dev-dependencies]: {cargo}"
    );
    assert!(
        cargo.contains("features = [\"sandbox\"]"),
        "dev-dependencies enables moonproof-test's `sandbox` feature"
    );

    let cargo_cfg = std::fs::read_to_string(project.join(".cargo/config.toml")).unwrap();
    assert!(
        cargo_cfg.contains("git-fetch-with-cli = true"),
        ".cargo/config.toml enables system git for git-based deps"
    );

    let toml = std::fs::read_to_string(project.join("moonproof.toml")).unwrap();
    assert!(toml.contains("name = \"hello_rs\""));
    assert!(toml.contains("language = \"rust\""));

    let sandbox = std::fs::read_to_string(project.join("tests/sandbox_integration.rs")).unwrap();
    assert!(
        sandbox.contains("#[moonproof_test::test(layer = \"sandbox\")]"),
        "sandbox test uses the moonproof_test::test macro at the sandbox layer"
    );
    assert!(
        !sandbox.contains("#[moonproof::test"),
        "sandbox test has no stale #[moonproof::test reference: {sandbox}"
    );
    assert!(
        sandbox.contains(".deploy::<Counter"),
        "sandbox test deploys Counter through ctx.deploy"
    );
    assert!(
        sandbox.contains("counter.increment()"),
        "sandbox test calls the typed increment method"
    );

    let sim = std::fs::read_to_string(project.join("tests/circuit_simulation.rs")).unwrap();
    assert!(
        sim.contains("#[moonproof_test::test]"),
        "simulator test uses the moonproof::test macro at the default layer"
    );
    assert!(
        sim.contains(".deploy::<Counter"),
        "simulator test deploys Counter through ctx.deploy"
    );
    assert!(
        sim.contains("counter.ledger().round()"),
        "simulator test reads the typed ledger view"
    );
}

#[test]
fn rust_counter_scaffold_substitutes_main_and_uses_contract_mpir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init::run_at(tmp.path(), &args_for("hello_rs", Language::Rust)).expect("scaffold");
    let project = tmp.path().join("hello_rs");

    let main_rs = std::fs::read_to_string(project.join("src/main.rs")).unwrap();
    assert!(
        main_rs.contains("//! hello_rs — moonproof Rust dapp."),
        "src/main.rs substitutes project name: {main_rs}"
    );
    assert!(
        !main_rs.contains("{{"),
        "src/main.rs has no unexpanded placeholders: {main_rs}"
    );

    let agents = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("managed/<name>/contract.mpir"),
        "AGENTS.md references contract.mpir: {agents}"
    );
    assert!(
        !agents.contains("runtime-ir.cbor"),
        "AGENTS.md has no stale runtime-ir.cbor reference: {agents}"
    );
}

/// End-to-end regression test that protects the whole pipeline:
/// `moonproof init` → `moonproof build` (compactc + codegen + cargo
/// build) → `cargo test --test circuit_simulation`. Catches breakage
/// of:
/// - the rust template itself (Cargo.toml + tests/* + src/contracts/)
/// - the codegen-emitted `Contract` impl + `impl_calls!` invocation
/// - the moonproof-test trait surface
/// - the `SimulatorBackend` dispatch
/// - the scaffold deps wiring (`{{dep_test}}` etc.)
///
/// `#[ignore]` because it shells out to `cargo` + compactc (slow, can
/// be ~30 s on a cold target dir). Opt in via:
///
/// ```sh
/// cargo test -p moonproof-cli --test scaffold -- --ignored \
///     end_to_end_simulator_test_runs_against_scaffolded_counter
/// ```
#[test]
#[ignore = "heavy: scaffolds + builds + tests a counter project; opt in with --ignored"]
fn end_to_end_simulator_test_runs_against_scaffolded_counter() {
    let workspace_root = workspace_root();
    let moonproof_bin = workspace_root.join("target/debug/moonproof");
    assert!(
        moonproof_bin.is_file(),
        "build the moonproof binary first: cargo build -p moonproof-cli"
    );

    let tmp = tempfile::tempdir().expect("tempdir");
    let project = tmp.path().join("e2e_counter");

    // Scaffold via the CLI (not init::run_at) so we exercise the
    // exact command-line surface a user would hit.
    let init_status = Command::new(&moonproof_bin)
        .arg("init")
        .arg("e2e_counter")
        .arg("--deps")
        .arg("local-paths")
        .arg("--workspace-root")
        .arg(&workspace_root)
        .arg("--local-templates")
        .arg(workspace_root.join("templates"))
        .current_dir(tmp.path())
        .status()
        .expect("spawn moonproof init");
    assert!(init_status.success(), "moonproof init failed");

    // Reuse the workspace target dir so we don't hammer /tmp (which
    // is often a small tmpfs) with fresh full-cargo-cache builds.
    // Also massively speeds the test up — most deps are already
    // compiled.
    let target_dir = workspace_root.join("target");

    // Run `moonproof build` — compactc + codegen + cargo build.
    let build_status = Command::new(&moonproof_bin)
        .arg("build")
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("spawn moonproof build");
    assert!(build_status.success(), "moonproof build failed");

    // Run the simulator-backed integration test — exercises the
    // generated `Contract` impl + `CounterCalls` trait + simulator
    // backend end-to-end against a real circuit.
    let test_status = Command::new("cargo")
        .arg("test")
        .arg("--test")
        .arg("circuit_simulation")
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("spawn cargo test");
    assert!(test_status.success(), "scaffolded simulator test failed");
}

/// End-to-end regression test for the **sandbox** layer — same
/// pipeline as the simulator e2e but runs the docker-driven
/// `tests/sandbox_integration.rs` against a real harness. Requires a
/// running docker daemon. Slow: cold-start spin-up of the node +
/// indexer + proof-server containers takes ~30 s, plus ZK proof
/// generation per call.
///
/// `#[ignore]` because it requires docker + is heavy. Opt in via:
///
/// ```sh
/// cargo test -p moonproof-cli --test scaffold -- --ignored \
///     end_to_end_sandbox_test_runs_against_scaffolded_counter
/// ```
#[test]
#[ignore = "heavy: requires docker; spawns node + indexer + proof-server; opt in with --ignored"]
fn end_to_end_sandbox_test_runs_against_scaffolded_counter() {
    let workspace_root = workspace_root();
    let moonproof_bin = workspace_root.join("target/debug/moonproof");
    assert!(
        moonproof_bin.is_file(),
        "build the moonproof binary first: cargo build -p moonproof-cli"
    );

    let tmp = tempfile::tempdir().expect("tempdir");
    let project = tmp.path().join("e2e_sandbox");

    let init_status = Command::new(&moonproof_bin)
        .arg("init")
        .arg("e2e_sandbox")
        .arg("--deps")
        .arg("local-paths")
        .arg("--workspace-root")
        .arg(&workspace_root)
        .arg("--local-templates")
        .arg(workspace_root.join("templates"))
        .current_dir(tmp.path())
        .status()
        .expect("spawn moonproof init");
    assert!(init_status.success(), "moonproof init failed");

    let target_dir = workspace_root.join("target");

    let build_status = Command::new(&moonproof_bin)
        .arg("build")
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("spawn moonproof build");
    assert!(build_status.success(), "moonproof build failed");

    // Sandbox tests are `#[ignore]`-by-default — run them via
    // `--ignored`. The harness brings up the docker stack on the
    // first deploy in the test process and tears it down on Drop.
    let test_status = Command::new("cargo")
        .arg("test")
        .arg("--test")
        .arg("sandbox_integration")
        .arg("--")
        .arg("--ignored")
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("spawn cargo test");
    assert!(test_status.success(), "scaffolded sandbox test failed");
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("workspace root resolves")
}

#[test]
fn rust_scaffold_with_ssh_deps_emits_ssh_url() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_ssh", Language::Rust);
    args.deps = Some(DepMode::Ssh);
    init::run_at(tmp.path(), &args).expect("scaffold");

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
    args.deps = Some(DepMode::LocalPaths);
    args.workspace_root = Some(workspace.clone());
    init::run_at(tmp.path(), &args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_local/Cargo.toml")).unwrap();
    assert!(cargo.contains("path = \""), "path = emitted: {cargo}");
    assert!(
        cargo.contains("crates/vm"),
        "runtime path includes crates/vm: {cargo}"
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
    args.deps = Some(DepMode::CratesIo);
    args.deps_version = Some("0.5.2".into());
    init::run_at(tmp.path(), &args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_crates/Cargo.toml")).unwrap();
    assert!(
        cargo.contains("moonproof-vm = \"0.5.2\""),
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
    assert!(
        !tmp.path().join("hello_crates/.cargo/config.toml").exists(),
        ".cargo/config.toml must not be written in crates-io mode"
    );
}

/// Every Midnight ledger crate moonproof depends on resolves from
/// crates.io, so a scaffolded project needs no `[patch]` table of its
/// own. One would also go stale silently: cargo applies `[patch]` only
/// in the manifest that starts the build, so nothing would refresh it
/// as moonproof's pins move.
#[test]
fn rust_scaffold_carries_no_patch_table() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let args = args_for("hello_patch", Language::Rust);
    init::run_at(tmp.path(), &args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_patch/Cargo.toml")).unwrap();
    assert!(!cargo.contains("[patch"), "no patch table emitted: {cargo}");
}

#[test]
fn rust_scaffold_with_tag_ref_pins_via_tag_field() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_tag", Language::Rust);
    // Skip git fetch — local templates means `--ref` only flows into deps emission.
    args.git_ref = Some("v0.1.0".into());
    init::run_at(tmp.path(), &args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("hello_tag/Cargo.toml")).unwrap();
    assert!(
        cargo.contains("tag = \"v0.1.0\""),
        "v* ref pins via `tag = `: {cargo}"
    );
}

#[test]
fn typescript_counter_scaffold_emits_expected_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    init::run_at(tmp.path(), &args_for("hello_ts", Language::Typescript)).expect("scaffold");

    let project = tmp.path().join("hello_ts");
    for rel in [
        "package.json",
        "tsconfig.json",
        "moonproof.toml",
        "README.md",
        "AGENTS.md",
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
fn typescript_react_scaffold_emits_expected_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("my-react-dapp", Language::Typescript);
    args.template = "react".into();
    init::run_at(tmp.path(), &args).expect("scaffold react");

    let project = tmp.path().join("my-react-dapp");
    for rel in [
        "moonproof.toml",
        "contracts/counter.compact",
        "package.json",
        "vite.config.ts",
        "tsconfig.json",
        "index.html",
        "src/main.tsx",
        "src/App.tsx",
        "tests/counter.test.ts",
        "README.md",
        "AGENTS.md",
        ".gitignore",
        ".env",
        "src/vite-env.d.ts",
    ] {
        let path = project.join(rel);
        assert!(
            path.is_file(),
            "expected react scaffold file {rel} to exist"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("{{"),
            "react scaffold file {rel} has unresolved placeholder:\n{text}"
        );
    }

    let version = env!("CARGO_PKG_VERSION");
    let pkg_raw = std::fs::read_to_string(project.join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_str(&pkg_raw).expect("valid package.json");
    assert_eq!(pkg["name"], "my-react-dapp");
    for dep in [
        "@moonproof/react",
        "@moonproof/wallet",
        "@moonproof/wallet-ui",
        "@moonproof/wasm",
        "@moonproof/vm",
    ] {
        assert_eq!(pkg["dependencies"][dep], format!("^{version}"));
    }
    for dev_dep in ["@moonproof/node", "@moonproof/test"] {
        assert_eq!(pkg["devDependencies"][dev_dep], format!("^{version}"));
    }
    for script in ["dev", "build", "preview", "test", "typecheck"] {
        assert!(
            pkg["scripts"][script].is_string(),
            "missing script `{script}` in package.json"
        );
    }

    let toml_text = std::fs::read_to_string(project.join("moonproof.toml")).unwrap();
    let parsed: moonproof_config::Config =
        toml::from_str(&toml_text).expect("valid react moonproof.toml");
    parsed
        .validate()
        .expect("react moonproof.toml passes Config::validate()");
    assert!(toml_text.contains("[[codegen.targets]]"));

    let app = std::fs::read_to_string(project.join("src/App.tsx")).unwrap();
    assert!(app.contains("ConnectButton"));
    assert!(app.contains("useWallet"));
    assert!(app.contains("useBalances"));
    assert!(app.contains("localStorage"));
    assert!(
        app.contains(r#"import type { CounterShape } from "./contracts/counter";"#),
        "the dApp types its contract with the bindings `moonproof build` generates"
    );

    let main = std::fs::read_to_string(project.join("src/main.tsx")).unwrap();
    assert!(main.contains("import.meta.env.VITE_MIDNIGHT_NETWORK"));
    let env = std::fs::read_to_string(project.join(".env")).unwrap();
    assert!(env.contains("VITE_MIDNIGHT_NETWORK=undeployed"));
}

#[test]
fn refuses_to_overwrite_existing_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let pre_existing = tmp.path().join("collision");
    std::fs::create_dir(&pre_existing).unwrap();

    let err = init::run_at(tmp.path(), &args_for("collision", Language::Rust))
        .expect_err("should refuse existing dir");
    assert!(
        err.to_string().contains("already exists"),
        "error mentions collision: {err}"
    );
}

#[test]
fn every_shipping_language_scaffolds_a_counter() {
    // Smoke check that every `Language` value the CLI accepts has a
    // template tree under `templates/<lang>/counter/` and renders to
    // a non-empty project. Replaces the obsolete
    // `refuses_unimplemented_languages_with_clear_message` test, which
    // assumed only `rust` + `typescript` shipped — every language now
    // has at least a counter scaffold.
    let langs = [
        ("hello_rs", Language::Rust),
        ("hello_ts", Language::Typescript),
        ("hello_py", Language::Python),
        ("hello_go", Language::Go),
        ("hello_kt", Language::Kotlin),
        ("hello_sw", Language::Swift),
        ("hello_cs", Language::Csharp),
        ("hello_rb", Language::Ruby),
    ];
    for (name, lang) in langs {
        let tmp = tempfile::tempdir().expect("tempdir");
        init::run_at(tmp.path(), &args_for(name, lang))
            .unwrap_or_else(|e| panic!("scaffold {lang:?} failed: {e:#}"));
        let project = tmp.path().join(name);
        assert!(
            project.is_dir(),
            "scaffold for {lang:?} created project dir at {}",
            project.display()
        );
        let entries: Vec<_> = std::fs::read_dir(&project)
            .expect("read project dir")
            .collect();
        assert!(!entries.is_empty(), "scaffold for {lang:?} is non-empty");

        for rel in ["moonproof.toml", "README.md", "AGENTS.md", ".gitignore"] {
            assert!(
                project.join(rel).is_file(),
                "scaffold for {lang:?} missing {rel}"
            );
        }

        let toml_text = std::fs::read_to_string(project.join("moonproof.toml")).unwrap();
        assert!(
            !toml_text.contains("{{"),
            "scaffold for {lang:?} left unresolved placeholder in moonproof.toml:\n{toml_text}"
        );
        let parsed: moonproof_config::Config = toml::from_str(&toml_text).unwrap_or_else(|e| {
            panic!("scaffold {lang:?} emitted invalid moonproof.toml: {e}\n{toml_text}")
        });
        parsed
            .validate()
            .unwrap_or_else(|e| panic!("scaffold {lang:?} failed Config::validate(): {e:?}"));

        let agents = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
        assert!(
            !agents.contains("{{"),
            "scaffold for {lang:?} left unresolved placeholder in AGENTS.md"
        );
        let readme = std::fs::read_to_string(project.join("README.md")).unwrap();
        assert!(
            !readme.contains("{{"),
            "scaffold for {lang:?} left unresolved placeholder in README.md"
        );
        let gitignore = std::fs::read_to_string(project.join(".gitignore")).unwrap();
        assert!(
            gitignore.contains("test-results/"),
            "scaffold for {lang:?} .gitignore should ignore test-results/"
        );
    }
}

/// The host-language scaffolds install the published moonproof-ffi
/// package at the CLI's own version, never from a git subdirectory or a
/// path into a moonproof checkout, and each documents how to point it at
/// a locally generated package instead.
#[test]
fn ffi_scaffolds_pin_the_published_binding() {
    let version = env!("CARGO_PKG_VERSION");
    let cases = [
        (
            Language::Python,
            "pyproject.toml",
            format!("\"moonproof=={version}\""),
            "README.md",
            "pip install /path/to/moonproof/bindings/ffi/python",
        ),
        (
            Language::Go,
            "go.mod",
            format!("require github.com/salamaashoush/moonproof-go v{version}"),
            "go.mod",
            "replace github.com/salamaashoush/moonproof-go => /path/to/moonproof/bindings/ffi/go",
        ),
        (
            Language::Kotlin,
            "build.gradle.kts",
            format!("implementation(\"io.github.salamaashoush:moonproof:{version}\")"),
            "settings.gradle.kts",
            "includeBuild(\"$packages/kotlin\")",
        ),
        (
            Language::Swift,
            "Package.swift",
            format!(
                ".package(url: \"https://github.com/salamaashoush/moonproof-swift.git\", exact: \"{version}\")"
            ),
            "Package.swift",
            "MOONPROOF_FFI_PACKAGES",
        ),
        (
            Language::Csharp,
            "Counter.csproj",
            format!("<PackageReference Include=\"Moonproof\" Version=\"{version}\" />"),
            "Counter.csproj",
            "$(MOONPROOF_FFI_PACKAGES)/csharp/Moonproof.csproj",
        ),
        (
            Language::Ruby,
            "Gemfile",
            format!("gem \"moonproof\", \"{version}\""),
            "Gemfile",
            "MOONPROOF_FFI_PACKAGES",
        ),
    ];
    for (lang, manifest, pin, override_file, override_marker) in cases {
        let tmp = tempfile::tempdir().expect("tempdir");
        init::run_at(tmp.path(), &args_for("hello_ffi", lang))
            .unwrap_or_else(|e| panic!("scaffold {lang:?} failed: {e:#}"));
        let project = tmp.path().join("hello_ffi");

        let text = std::fs::read_to_string(project.join(manifest)).unwrap();
        assert!(
            text.contains(&pin),
            "{lang:?} {manifest} pins `{pin}`: {text}"
        );
        for stale in ["git+", "subdirectory=", "MOONPROOF_HOME", "glob:"] {
            assert!(
                !text.contains(stale),
                "{lang:?} {manifest} still has `{stale}`: {text}"
            );
        }

        let text = std::fs::read_to_string(project.join(override_file)).unwrap();
        assert!(
            text.contains(override_marker),
            "{lang:?} {override_file} documents the local override `{override_marker}`: {text}"
        );
    }
}

#[test]
fn rejects_unknown_template_variant() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("hello_x", Language::Rust);
    args.template = "does-not-exist".into();
    let err = init::run_at(tmp.path(), &args).expect_err("missing template should error");
    let msg = err.to_string();
    assert!(
        msg.contains("not found"),
        "error mentions missing template: {msg}"
    );
    assert!(msg.contains("counter"), "error lists known variants: {msg}");
}

/// With no source, ref or deps mode, a scaffold uses the templates built
/// into the binary and, from a debug build of this checkout, depends on
/// the checkout itself.
#[test]
fn a_plain_init_scaffolds_what_the_binary_was_built_from() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut args = args_for("plain", Language::Rust);
    args.local_templates = None;
    args.deps = None;
    init::run_at(tmp.path(), &args).expect("scaffold");

    let cargo = std::fs::read_to_string(tmp.path().join("plain/Cargo.toml")).unwrap();
    let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let checkout_raw = checkout.to_string_lossy();
    let checkout_norm = checkout_raw
        .strip_prefix(r"\\?\")
        .unwrap_or(&checkout_raw)
        .replace('\\', "/");
    assert!(
        cargo.contains(&format!("path = \"{checkout_norm}/crates/vm\"")),
        "{cargo}"
    );
    assert!(tmp.path().join("plain/contracts/counter.compact").is_file());
}
