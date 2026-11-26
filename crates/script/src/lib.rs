//! moonproof's JavaScript host: one ferrijs realm carrying
//! native bindings over the Rust core. The console's REPL, `moonproof
//! run` and the TypeScript test runner all run in a realm [`realm`]
//! builds; the `moonproof` module and the globals it mirrors are the
//! same in each.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;

mod engine;
mod host;
mod session;
mod witnesses;

pub use engine::Engine;
pub use host::util::format_value;
pub use moonproof_testkit::{Coverage, Project};

/// The declarations of the `moonproof` module.
pub const TYPES: &str = include_str!("moonproof.d.ts");

/// What a realm's session starts from.
#[derive(Debug, Clone, Default)]
pub struct ScriptOptions {
    /// The network the session binds to; `[dev] default_network` when
    /// unset.
    pub network: Option<String>,
    /// The wallet the session signs with; `[dev] default_wallet` when
    /// unset.
    pub wallet: Option<String>,
    /// `process.argv`: a script's path and its arguments; empty at the
    /// prompt.
    pub argv: Vec<String>,
}

/// Where a realm's project comes from.
pub enum ProjectSource {
    /// Handed in, as a test run's is; its network deploys are not
    /// recorded.
    Given(Arc<Project>),
    /// Found from the working directory when first needed; its network
    /// deploys are recorded in the project's deployment cache.
    WorkingDirectory,
}

/// A realm builder carrying moonproof's bindings for `project`, its
/// session from `options`. The grants are the whole filesystem for read
/// and write, the whole environment, and any host; no run has a
/// deadline, since a deploy runs as long as the network takes.
#[must_use]
pub fn realm(options: &ScriptOptions, project: ProjectSource) -> ferrijs::Builder {
    let testing = match project {
        ProjectSource::Given(project) => host::testing::TestingExtension::new(project),
        ProjectSource::WorkingDirectory => host::testing::TestingExtension::from_working_directory(),
    };
    ferrijs::Runtime::builder()
        .permissions(
            ferrijs::Permissions::none()
                .allow_all_read()
                .allow_all_write()
                .allow_all_env()
                .allow_all_net(),
        )
        .limits(ferrijs::Limits {
            timeout: None,
            ..ferrijs::Limits::default()
        })
        .identity(ferrijs::Identity::new("moonproof", env!("CARGO_PKG_VERSION")))
        .fs_global(true)
        .extension(testing)
        .extension(host::MoonproofExtension::new(session::Session::new(options)))
}

/// Run the script at `path`, as `moonproof run` does: TypeScript and ES
/// modules bundled and evaluated as a module, a plain script evaluated
/// whole, its last value printed.
///
/// # Errors
///
/// When the script cannot be read, bundled, or throws.
pub fn run_file(options: ScriptOptions, path: &Path) -> Result<()> {
    let engine = Engine::new(options)?;
    if let Some(rendered) = engine.run_file(path)? {
        println!("{rendered}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_file_evaluates_and_returns_ok() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.js");
        std::fs::write(&path, "let x = 2; x * 21").unwrap();
        run_file(ScriptOptions::default(), &path).unwrap();
    }

    #[test]
    fn run_file_propagates_runtime_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.js");
        std::fs::write(&path, "no_such_global_xyz").unwrap();
        let err = run_file(ScriptOptions::default(), &path).unwrap_err();
        assert!(format!("{err:#}").contains("no_such_global_xyz"));
    }
}
