//! compactc toolchain installs. Downloads an official compactc release,
//! extracts it under `~/.compact/versions/<version>/<triple>/`, and
//! tracks the active version via `~/.compact/active-version`.

pub mod install;
pub mod paths;

use std::path::PathBuf;

use anyhow::Result;

/// The compactc a project compiles with: the version its
/// `[toolchain] compactc` pins, else the one installed and selected, else
/// [`moonproof_compactc_runner::SUPPORTED_COMPACTC`]. A version that is
/// not installed yet is installed first.
///
/// # Errors
///
/// When the version has to be installed and that fails.
pub fn ensure_compactc(pin: Option<&str>) -> Result<PathBuf> {
    if let Some(version) = pin {
        if moonproof_compactc_runner::compactc_for_version(version).is_none() {
            crate::output::hint(&format!(
                "compactc {version} (pinned in moonproof.toml) is not installed; installing it"
            ));
        }
        return install::ensure(version);
    }
    if let Some(found) = moonproof_compactc_runner::resolve_compactc() {
        return Ok(found);
    }
    let version = moonproof_compactc_runner::SUPPORTED_COMPACTC;
    crate::output::hint(&format!(
        "no compactc installed; installing compactc {version}"
    ));
    let bin = install::ensure(version)?;
    install::use_version(version)?;
    Ok(bin)
}
