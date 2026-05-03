//! `moonproof console` — thin glue from CLI args to the embedded
//! REPL crate. All session, eval, host-fn wiring lives in
//! [`moonproof_console`].

use anyhow::Result;

use crate::cli::ConsoleArgs;

pub fn run(args: ConsoleArgs) -> Result<()> {
    moonproof_console::run(moonproof_console::ConsoleArgs {
        network: args.network,
        wallet: args.wallet,
        history_path: args.history_path,
        exec: args.exec,
        script_args: args.script_args,
    })
}
