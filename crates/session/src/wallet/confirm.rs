//! Host-side confirmation prompts for irreversible operations.
//!
//! moonproof supports every Midnight network as plain config (matching
//! `midnight-wallet/packages/abstractions/src/NetworkId.ts`). Any
//! safety belt for accidental fund-loss-class commands is the CLI's
//! job, not the SDK's — this module is that belt.
//!
//! Policy:
//!
//! - `mainnet` carries real funds → prompt `[y/N]` before broadcasting
//!   the tx, unless the caller passes `assume_yes = true` (the global
//!   `--yes` / `-y` flag) or sets `MOONPROOF_ASSUME_YES=1`.
//! - All other networks (`localdev`, `devnet`, `qanet`, `testnet`,
//!   `preview`, `preprod`, custom) execute without prompting — the
//!   user picked them.
//!
//! When stdin is not a TTY and `assume_yes` is `false`, the helper
//! refuses rather than blocking forever — automation in a non-TTY
//! environment must opt in to mainnet via `--yes` or the env var.

use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};

use moonproof_wallet::session::NetworkConfig;

const ASSUME_YES_ENV: &str = "MOONPROOF_ASSUME_YES";

/// Process-wide `--yes` flag. Set once by the CLI's `dispatch` and
/// read by every confirm-prompt site. Atomic so it's safe under the
/// crate-wide `forbid(unsafe_code)` lint.
static GLOBAL_ASSUME_YES: AtomicBool = AtomicBool::new(false);

/// Mark the current process as `--yes`-assumed for every subsequent
/// `confirm_irreversible_op` call. One-way switch — there is no
/// `unset` because the CLI sets it once at startup.
pub fn set_global_assume_yes() {
    GLOBAL_ASSUME_YES.store(true, Ordering::SeqCst);
}

/// `true` when the operator has opted into non-interactive confirmation
/// (global `--yes` / `-y` flag or `MOONPROOF_ASSUME_YES`). Lets callers
/// outside the mainnet safety belt — e.g. the faucet's "press Enter"
/// gate — skip blocking prompts in automation.
#[must_use]
pub fn assume_yes() -> bool {
    env_assume_yes()
}

/// Prompt the operator before issuing an irreversible operation against
/// `network`. `op_label` is shown verbatim in the prompt (e.g.
/// `"transfer 1000 NIGHT to mn1qxyz…"`). Returns `Ok(())` on confirm
/// and an error otherwise.
///
/// No-op on every network except mainnet. Reads `MOONPROOF_ASSUME_YES`
/// to short-circuit (the CLI's global `--yes` flag sets it for the
/// duration of the process).
pub fn confirm_irreversible_op(network: &NetworkConfig, op_label: &str) -> Result<()> {
    if !network.is_mainnet() {
        return Ok(());
    }
    if env_assume_yes() {
        tracing::warn!(
            network = %network.name,
            op = op_label,
            "mainnet op auto-confirmed ({ASSUME_YES_ENV} set)"
        );
        return Ok(());
    }

    let stdin = io::stdin();
    if !stdin.is_terminal() {
        bail!(
            "refusing to broadcast `{op_label}` against mainnet without confirmation. \
             stdin is not a TTY; re-run interactively or pass `--yes` (or set \
             `{ASSUME_YES_ENV}=1`) to acknowledge."
        );
    }

    let mut stderr = io::stderr().lock();
    writeln!(
        stderr,
        "\nABOUT TO BROADCAST AGAINST MAINNET ({}). This is irreversible.",
        network.name
    )?;
    writeln!(stderr, "  operation: {op_label}")?;
    write!(stderr, "Type `yes` to proceed: ")?;
    stderr.flush()?;
    drop(stderr);

    let mut line = String::new();
    stdin.lock().read_line(&mut line)?;
    if line.trim().eq_ignore_ascii_case("yes") {
        Ok(())
    } else {
        bail!("user declined mainnet confirmation");
    }
}

fn env_assume_yes() -> bool {
    if GLOBAL_ASSUME_YES.load(Ordering::SeqCst) {
        return true;
    }
    matches!(
        std::env::var(ASSUME_YES_ENV).ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    )
}
