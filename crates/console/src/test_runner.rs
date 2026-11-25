//! `moonproof test` for TypeScript and JavaScript: test files run on the
//! `ferrijs-test` runner, in realms that carry the contract environment
//! and the `moonproof/test` module.

use std::sync::Arc;

use ferrijs::{Identity, Limits, Permissions, Runtime};
use ferrijs_bundle::BundlerOptions;
use ferrijs_test::config::{CliOverrides, TestConfig};
use ferrijs_test::runner::TestRunner;
use ferrijs_testjs::JsFrontend;

pub use crate::host::testing::TestProject;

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
    project: TestProject,
    mut config: TestConfig,
    mut overrides: CliOverrides,
    wallet: Option<String>,
) -> anyhow::Result<Option<i32>> {
    let chain_kind = overrides
        .use_options
        .get("chainKind")
        .or_else(|| config.use_options.get("chainKind"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("simulator")
        .to_owned();
    // Every worker on a network signs with the one unlocked wallet, and
    // two transactions spending its coins at once would collide.
    if chain_kind != "simulator" {
        config.workers = Some(1);
        overrides.workers = Some(1);
    }
    let root = project.root.clone();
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
    let code = TestRunner::new(config, overrides).run_with_signals(plan).await;
    sessions.teardown().await;
    Ok(Some(code))
}
