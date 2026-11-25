//! Embedded JavaScript REPL for the moonproof dev workflow.
//!
//! `moonproof console` opens a QuickJS prompt with host functions
//! bound to the same Rust crates the CLI uses (`moonproof-runtime`,
//! `moonproof-runtime-ir`, etc.). The REPL is the dynamic-IR
//! counterpart of the codegen-emitted typed surface — circuit names
//! resolve at runtime against a loaded `runtime-ir.cbor` rather than
//! at compile time.
//!
//! The crate is organised so the engine wiring (`engine`) is
//! independent from the REPL loop (`repl`) — both reachable through
//! [`run`].

pub mod engine;
mod host;
mod repl;
mod session;
pub mod test_runner;
pub mod test_types;
mod witnesses;

pub use engine::Engine;

use std::path::PathBuf;

use anyhow::Result;

/// Arguments accepted by `moonproof console`. Kept here (rather than
/// in `crates/cli`) so the crate stays usable as a library even if
/// the CLI binary is bypassed.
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
    /// Evaluate a JS file and exit instead of entering the interactive
    /// loop. The file body is evaluated in promise mode so top-level
    /// `await` parses; the last expression's value is printed if not
    /// `undefined`. Errors propagate as the process exit code.
    pub exec: Option<PathBuf>,
    /// Positional arguments forwarded to the script as `process.argv`
    /// (with the script path as `argv[0]`). Empty when running
    /// interactively.
    pub script_args: Vec<String>,
}

/// Entry point invoked from the CLI binary. Blocks until the user
/// exits the REPL (Ctrl-D / Ctrl-C / `.exit`), or — when
/// `args.exec` is set — until the script file finishes.
pub fn run(args: ConsoleArgs) -> Result<()> {
    if let Some(path) = args.exec.clone() {
        return repl::exec_file(args, &path);
    }
    repl::run(args)
}
