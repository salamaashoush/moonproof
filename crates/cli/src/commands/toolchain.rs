//! `moonproof toolchain` subcommand handlers.

use anyhow::Result;

use crate::cli::{
    ToolchainArgs, ToolchainCommand, ToolchainInstallArgs, ToolchainSource, ToolchainUseArgs,
};
use crate::toolchain::install;

pub fn run(args: ToolchainArgs) -> Result<()> {
    match args.command {
        ToolchainCommand::Install(a) => install_handler(&a),
        ToolchainCommand::List => install::list(),
        ToolchainCommand::Use(a) => use_handler(&a),
        ToolchainCommand::Verify => install::verify_all(),
    }
}

fn install_handler(args: &ToolchainInstallArgs) -> Result<()> {
    let source = args.source.map(|s| match s {
        ToolchainSource::Upstream => install::Source::Upstream,
        ToolchainSource::Fork => install::Source::Fork,
    });
    let version = if !args.version.is_empty() {
        args.version.clone()
    } else if source == Some(install::Source::Fork) {
        // `--source fork` with no version → the pinned runtime-ir build.
        install::DEFAULT_FORK_VERSION.to_owned()
    } else {
        // Default (and `--source upstream`): newest official release.
        "latest".to_owned()
    };
    install::install(&version, source, args.from_url.as_deref(), args.force)
}

fn use_handler(args: &ToolchainUseArgs) -> Result<()> {
    install::use_version(&args.version)
}
