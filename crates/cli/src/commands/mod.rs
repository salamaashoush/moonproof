//! Top-level command dispatcher.

use anyhow::Result;

use crate::cli::{Cli, Command};

mod agent;
mod audit;
mod build;
mod check;
mod codegen;
mod compactc;
mod completions;
mod config;
mod console;
mod contract;
pub mod deploy;
mod dev;
mod doctor;
mod faucet;
mod fmt;
pub mod init;
mod inspect;
mod lsp;
mod mcp;
mod network;
mod pkg;
mod profile;
mod prove;
mod status;
mod test;
mod toolchain;
mod tx;
mod verify;
mod version;
mod wallet;
mod watch;

pub fn dispatch(cli: Cli) -> Result<()> {
    let verbose = cli.verbose;
    let no_keychain = cli.no_keychain;

    // Surface the global `--yes` to every confirm-prompt site via a
    // process-wide OnceLock. The session-level `confirm_irreversible_op`
    // helper reads that flag (and the `MOONPROOF_ASSUME_YES` env var)
    // so command call sites don't have to plumb the flag through their
    // argument signatures.
    if cli.assume_yes {
        moonproof_session::wallet::confirm::set_global_assume_yes();
    }

    match cli.command {
        Command::Completions(args) => {
            completions::run(&args);
            Ok(())
        }
        Command::Version(args) => {
            version::run(&args, verbose > 0);
            Ok(())
        }
        Command::Init(args) => init::run(&args),
        Command::Dev(args) => dev::run(args),
        Command::Config(args) => config::run(args),
        Command::Wallet(args) => wallet::run(args, no_keychain),
        Command::Network(args) => network::run(args),
        Command::Toolchain(args) => toolchain::run(args),
        Command::Doctor(args) => doctor::run(&args),

        Command::Faucet(args) => faucet::run(args, no_keychain),
        Command::Codegen(args) => codegen::run(&args),
        Command::Contract(args) => contract::run(args),
        Command::Build(args) => build::run(&args),
        Command::Check(args) => check::run(&args),
        Command::Fmt(args) => fmt::run_fmt(&args),
        Command::Fixup(args) => fmt::run_fixup(&args),
        Command::Lsp(args) => lsp::run(&args),
        Command::Mcp(args) => mcp::run(&args),
        Command::Agent(args) => agent::run(&args),
        Command::Deploy(args) => deploy::run(args, no_keychain),
        Command::Test(args) => test::run(&args, verbose),
        Command::Watch(args) => watch::run(&args),
        Command::Verify(args) => verify::run(args),
        Command::Profile(args) => profile::run(args),
        Command::Audit(args) => audit::run(&args),
        Command::Pkg(args) => pkg::run(args),
        Command::Tx(args) => tx::run(args, no_keychain),
        Command::Inspect(args) => match args.command {
            crate::cli::InspectCommand::Tx(tx_args) => tx::inspect_proven_tx_cmd(&tx_args),
            crate::cli::InspectCommand::Address(addr_args) => inspect::inspect_address(&addr_args),
            crate::cli::InspectCommand::Contract(contract_args) => {
                contract::inspect::run(&contract_args)
            }
        },
        Command::Status(args) => status::run(&args),
        Command::Console(args) => console::run(&args),
        Command::Run(args) => console::run_file(&args),
        Command::Prove(args) => prove::run(args),
    }
}
