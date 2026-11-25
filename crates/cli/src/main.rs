//! `moonproof` — single-binary CLI for the Compact contract dev
//! workflow on Midnight. Internal modules live in the sibling
//! [`moonproof_cli`] library crate so benches and downstream tooling
//! can exercise them.

use std::process::ExitCode;

use clap::Parser;
use moonproof_cli::{cli, commands, logging};

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    // A command running the user's own program leaves the terminal to
    // it: moonproof's progress logs start one level quieter there.
    let hosts_program = matches!(
        cli.command,
        cli::Command::Run(_) | cli::Command::Console(_) | cli::Command::Test(_)
    );
    let quiet = cli.quiet.saturating_add(u8::from(hosts_program));
    logging::init(cli.verbose, quiet, cli.log_format);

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
