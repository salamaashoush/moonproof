//! `moonproof console` and `moonproof run`, on Bun or Node with the
//! `moonproof` module bound.

use anyhow::{Context as _, Result};

use crate::cli::{ConsoleArgs, RunArgs};

/// Open the console on Bun or Node: a REPL with the `moonproof` module's
/// exports as globals, on the session's network and wallet.
pub fn run(args: &ConsoleArgs) -> Result<()> {
    let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
    let history = match &args.history_path {
        Some(path) => path.clone(),
        None => dirs::config_dir()
            .ok_or_else(|| anyhow::anyhow!("no config directory for the console history"))?
            .join("moonproof")
            .join("repl_history"),
    };
    if let Some(parent) = history.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    println!("moonproof console v{}", env!("CARGO_PKG_VERSION"));
    let mut command = runtime.console(&history)?;
    pass_session(
        &mut command,
        args.network.as_deref(),
        args.wallet.as_deref(),
    );
    exit_with(
        command
            .status()
            .context("starting the JavaScript runtime")?,
    )
}

fn pass_session(command: &mut std::process::Command, network: Option<&str>, wallet: Option<&str>) {
    if let Some(network) = network {
        command.env("MOONPROOF_NETWORK", network);
    }
    if let Some(wallet) = wallet {
        command.env("MOONPROOF_WALLET", wallet);
    }
}

fn exit_with(status: std::process::ExitStatus) -> Result<()> {
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => std::process::exit(code),
        None => anyhow::bail!("the JavaScript runtime was ended by a signal"),
    }
}

/// Run a script on Bun or Node with the `moonproof` module bound, the
/// session's network and wallet passed as `MOONPROOF_NETWORK` and
/// `MOONPROOF_WALLET`. Exits with the script's status.
pub fn run_file(args: &RunArgs) -> Result<()> {
    let runtime = crate::js::Runtime::find(args.runtime.as_deref())?;
    let mut command = runtime.script(&args.file, &args.args)?;
    pass_session(
        &mut command,
        args.network.as_deref(),
        args.wallet.as_deref(),
    );
    exit_with(
        command
            .status()
            .context("starting the JavaScript runtime")?,
    )
}
