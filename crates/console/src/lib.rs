//! `moonproof console`: an interactive prompt in a `moonproof-script`
//! realm, with history, completion over the live realm, and syntax
//! highlighting.

use std::path::PathBuf;

use anyhow::Result;

mod repl;

/// Arguments accepted by `moonproof console`.
#[derive(Debug, Clone, Default)]
pub struct ConsoleArgs {
    /// Network preset to bind the session to (e.g. `localdev`,
    /// `testnet`). Defaults to `[dev] default_network`.
    pub network: Option<String>,
    /// Wallet keystore name to unlock for the session.
    pub wallet: Option<String>,
    /// Override location of the persistent history file. Defaults to
    /// `~/.config/moonproof/repl_history`.
    pub history_path: Option<PathBuf>,
}

/// Open the prompt; blocks until the user leaves (Ctrl-D, Ctrl-C or
/// `.exit`).
///
/// # Errors
///
/// When the realm does not build or the terminal cannot be read.
pub fn run(args: ConsoleArgs) -> Result<()> {
    repl::run(args)
}
