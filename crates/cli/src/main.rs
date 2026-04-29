//! `moonproof` — single-binary CLI for the Compact contract dev
//! workflow on Midnight.

mod cli;
mod commands;
mod config;
mod dev;
mod logging;
mod toolchain;
mod wallet;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    logging::init(cli.verbose, cli.quiet, cli.log_format);

    match commands::dispatch(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Print the cause chain one per line so a wrapped lower
            // error (e.g. `io::Error` under a bollard call) is visible
            // instead of being flattened into the top-level message.
            eprintln!("error: {err}");
            for cause in err.chain().skip(1) {
                eprintln!("       caused by: {cause}");
            }
            ExitCode::FAILURE
        }
    }
}
