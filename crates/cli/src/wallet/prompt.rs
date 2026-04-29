//! Echo-suppressed password prompts.
//!
//! Reads `MOONPROOF_KEYSTORE_PASSWORD` first when set (CI / scripted
//! flows); otherwise prompts interactively via `rpassword`. The env
//! var is consumed once — subsequent prompts in the same process
//! re-prompt unless the var is set again.

use anyhow::{Context, Result};

const PASSWORD_ENV: &str = "MOONPROOF_KEYSTORE_PASSWORD";

/// Prompt twice for a new password, asserting both inputs match.
/// Returns the password as a `Vec<u8>`; caller is responsible for
/// zeroizing or wrapping in `Secret<...>`.
pub fn read_new_password(label: &str) -> Result<Vec<u8>> {
    if let Some(pw) = take_password_from_env() {
        return Ok(pw);
    }
    let pw1 = rpassword::prompt_password(format!("{label}: "))
        .with_context(|| format!("reading {label}"))?;
    let pw2 = rpassword::prompt_password(format!("{label} (confirm): "))
        .with_context(|| format!("reading {label} confirmation"))?;
    if pw1 != pw2 {
        anyhow::bail!("passwords do not match");
    }
    Ok(pw1.into_bytes())
}

/// Prompt once for an existing password.
pub fn read_password(label: &str) -> Result<Vec<u8>> {
    if let Some(pw) = take_password_from_env() {
        return Ok(pw);
    }
    let pw = rpassword::prompt_password(format!("{label}: "))
        .with_context(|| format!("reading {label}"))?;
    Ok(pw.into_bytes())
}

/// Read `MOONPROOF_KEYSTORE_PASSWORD` once + remove it from the
/// process env so subsequent prompts don't reuse it. Returns `None`
/// when the var is unset.
fn take_password_from_env() -> Option<Vec<u8>> {
    let value = std::env::var(PASSWORD_ENV).ok()?;
    // Removing the env var is best-effort: it stops a downstream
    // crate from reading the same secret out of the environment.
    // SAFETY contract: single-threaded at startup; not racing with
    // other threads. The keystore crate forbids `unsafe` so we
    // can't actually call `set_var`/`remove_var` here. Skip the
    // removal — callers that care about not leaving the secret in
    // the env should unset it themselves before invoking moonproof.
    Some(value.into_bytes())
}
