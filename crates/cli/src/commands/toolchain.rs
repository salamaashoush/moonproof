//! `moonproof toolchain` subcommand handlers.

use anyhow::Result;

use crate::cli::{ToolchainArgs, ToolchainCommand, ToolchainInstallArgs, ToolchainUseArgs};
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
    let version = if args.version.is_empty() {
        install::DEFAULT_FORK_VERSION
    } else {
        args.version.as_str()
    };
    install::install(version, args.from_url.as_deref())
}

fn use_handler(args: &ToolchainUseArgs) -> Result<()> {
    install::use_version(&args.version)
}
