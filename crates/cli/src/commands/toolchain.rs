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
    install::install(
        &args.version,
        args.from_source.as_deref(),
        args.hash.as_deref(),
    )
}

fn use_handler(args: &ToolchainUseArgs) -> Result<()> {
    install::use_version(&args.version)
}
