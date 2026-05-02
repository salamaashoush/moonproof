//! Top-level command dispatcher.

use anyhow::Result;

use crate::cli::{Cli, Command};

mod build;
mod codegen;
mod completions;
mod config;
mod contract;
mod deploy;
mod dev;
mod doctor;
mod faucet;
pub mod init;
mod keystore;
mod prove;
mod toolchain;
mod version;
mod wallet;

pub fn dispatch(cli: Cli) -> Result<()> {
    let verbose = cli.verbose > 0;
    let no_keychain = cli.no_keychain;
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
        Command::Wallet(args) => wallet::run(args, no_keychain),
        Command::Keystore(args) => keystore::run(args),
        Command::Toolchain(args) => toolchain::run(args),
        Command::Doctor(args) => doctor::run(args),

        Command::Faucet(args) => faucet::run(args, no_keychain),
        Command::Codegen(args) => codegen::run(args),
        Command::Contract(args) => contract::run(args),
        Command::Build(args) => build::run(args),
        Command::Deploy(args) => deploy::run(args, no_keychain),
        Command::Prove(args) => prove::run(args),
    }
}
