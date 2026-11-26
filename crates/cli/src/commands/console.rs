//! `moonproof console` and `moonproof run`: the prompt in
//! [`moonproof_console`], and a script on Bun or Node.

use anyhow::{Context as _, Result};

use crate::cli::{ConsoleArgs, RunArgs};

pub fn run(args: ConsoleArgs) -> Result<()> {
    moonproof_console::run(moonproof_console::ConsoleArgs {
        network: args.network,
        wallet: args.wallet,
        history_path: args.history_path,
    })
}

/// Run a script on Bun or Node with the `moonproof` module bound, the
/// session's network and wallet passed as `MOONPROOF_NETWORK` and
/// `MOONPROOF_WALLET`. Exits with the script's status.
pub fn run_file(args: &RunArgs) -> Result<()> {
    let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
    let mut command = runtime.script(&args.file, &args.args)?;
    if let Some(network) = &args.network {
        command.env("MOONPROOF_NETWORK", network);
    }
    if let Some(wallet) = &args.wallet {
        command.env("MOONPROOF_WALLET", wallet);
    }
    let status = command.status().context("starting the JavaScript runtime")?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => std::process::exit(code),
        None => anyhow::bail!("the script was ended by a signal"),
    }
}
