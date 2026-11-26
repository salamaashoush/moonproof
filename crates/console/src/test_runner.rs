//! `moonproof test` for TypeScript and JavaScript: test files run on the
//! `ferrijs-test` runner, in realms that carry the contract environment
//! and the `moonproof/test` module.

use std::sync::Arc;

use ferrijs::{Identity, Limits, Permissions, Runtime};
use ferrijs_bundle::BundlerOptions;
use ferrijs_test::config::{CliOverrides, TestConfig};
use ferrijs_test::runner::TestRunner;
use ferrijs_testjs::JsFrontend;

pub use moonproof_testkit::{Coverage, Project};

/// The `moonproof/test` module's source, bundled into every test run.
const TEST_MODULE: &str = include_str!("test_module.js");

/// The specifier test files import the contract fixtures from.
pub const TEST_MODULE_SPECIFIER: &str = "moonproof/test";

/// Run the project's test files: discover them under `config`, bundle
/// them once, and run them on workers whose realms carry the project's
/// contract environment, signing on a network with `wallet` (else the
/// configured default). `Ok(None)` when no test file matched.
///
/// # Errors
///
/// When the test files cannot be bundled or collected.
pub async fn run(
    project: Project,
    config: TestConfig,
    overrides: CliOverrides,
    wallet: Option<String>,
) -> anyhow::Result<Option<i32>> {
    let root = project
        .root()
        .ok_or_else(|| anyhow::anyhow!("running a project's tests needs its moonproof.toml"))?
        .to_path_buf();
    let coverage = project.coverage().cloned();
    let project = Arc::new(project);
    let realm = move || {
        Runtime::builder()
            .permissions(
                Permissions::none()
                    .allow_all_read()
                    .allow_all_write()
                    .allow_all_env()
                    .allow_all_net(),
            )
            // The runner arms each test's own deadline on the realm.
            .limits(Limits {
                timeout: None,
                ..Limits::default()
            })
            .identity(Identity::new("moonproof", env!("CARGO_PKG_VERSION")))
            .fs_global(true)
            .extension(crate::host::testing::TestingExtension::new(Arc::clone(&project)))
            .extension(crate::host::MoonproofExtension::new(crate::session::ReplSession::new(
                crate::ConsoleArgs {
                    wallet: wallet.clone(),
                    ..crate::ConsoleArgs::default()
                },
            )))
    };
    let frontend = JsFrontend::new(Arc::new(realm), "moonproof")
        .with_bundler_options(BundlerOptions::default().virtual_module(TEST_MODULE_SPECIFIER, TEST_MODULE));
    let Some((plan, sessions)) = frontend.plan(&config, &root).await? else {
        return Ok(None);
    };
    let output_dir = config.output_dir.clone();
    let code = TestRunner::new(config, overrides).run_with_signals(plan).await;
    sessions.teardown().await;
    if let Some(coverage) = &coverage {
        report_coverage(coverage, &output_dir)?;
    }
    Ok(Some(code))
}

/// Print which circuits the run called, per contract, and write the
/// counts to `coverage.json` in the output directory for CI to read.
fn report_coverage(coverage: &moonproof_testkit::Coverage, output_dir: &std::path::Path) -> anyhow::Result<()> {
    use std::fmt::Write as _;
    let report = coverage.report();
    let mut out = String::from("\nCircuit coverage\n");
    let (mut called, mut total) = (0usize, 0usize);
    for (contract, circuits) in &report {
        let hit = circuits.values().filter(|c| c.called()).count();
        called += hit;
        total += circuits.len();
        let _ = writeln!(out, "  {contract}: {hit}/{} circuits", circuits.len());
        for (circuit, counts) in circuits {
            let mark = if counts.called() { "+" } else { "-" };
            let _ = writeln!(
                out,
                "    {mark} {circuit}: {} ok, {} reverted, {} failed",
                counts.succeeded, counts.reverted, counts.failed
            );
        }
    }
    let _ = writeln!(out, "  {called}/{total} circuits called");
    print!("{out}");
    std::fs::create_dir_all(output_dir)?;
    let path = output_dir.join("coverage.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    println!("  written to {}", path.display());
    Ok(())
}
