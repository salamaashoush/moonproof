//! Top-level command dispatcher.
//!
//! Two commands are wired end-to-end in this build: `completions` and
//! `version`. The remaining subcommand handlers return an explicit
//! `not-implemented` error — each one is replaced by a follow-up
//! commit that wires the real behaviour. The error path is
//! deliberate: the binary refuses to fake success, so users (and CI)
//! see exactly which surfaces have shipped.

use anyhow::{bail, Result};

use crate::cli::{Cli, Command};

mod completions;
mod config;
mod dev;
mod doctor;
mod init;
mod keystore;
mod toolchain;
mod version;
mod wallet;

pub fn dispatch(cli: Cli) -> Result<()> {
    let verbose = cli.verbose > 0;
    match cli.command {
        Command::Completions(args) => {
            completions::run(&args);
            Ok(())
        }
        Command::Version(args) => {
            version::run(&args, verbose);
            Ok(())
        }
        Command::Init(args) => init::run(args),
        Command::Dev(args) => dev::run(args),
        Command::Config(args) => config::run(args),
        Command::Wallet(args) => wallet::run(args),
        Command::Keystore(args) => keystore::run(args),
        Command::Toolchain(args) => toolchain::run(args),
        Command::Doctor(args) => doctor::run(args),

        Command::Faucet(_) => not_yet_wired("faucet"),
    }
}

fn not_yet_wired(name: &str) -> Result<()> {
    bail!(
        "`moonproof {name}` is not implemented in this build of the binary; \
         install a newer release once the corresponding handler ships"
    )
}
