//! `moonproof console` and `moonproof run`: CLI arguments to the prompt
//! in [`moonproof_console`] and to a script run in [`moonproof_script`].

use anyhow::Result;

use crate::cli::{ConsoleArgs, RunArgs};

pub fn run(args: ConsoleArgs) -> Result<()> {
    moonproof_console::run(moonproof_console::ConsoleArgs {
        network: args.network,
        wallet: args.wallet,
        history_path: args.history_path,
    })
}

pub fn run_file(args: RunArgs) -> Result<()> {
    let mut argv = vec![args.file.display().to_string()];
    argv.extend(args.args);
    moonproof_script::run_file(
        moonproof_script::ScriptOptions {
            network: args.network,
            wallet: args.wallet,
            argv,
        },
        &args.file,
    )
}
