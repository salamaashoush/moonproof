//! `moonproof version [-v]` — print build identity.
//!
//! Verbosity is taken from the inherited global `-v` count: `-v`
//! prints the full vergen-stamped manifest (git sha, commit timestamp,
//! build timestamp, rustc, cargo target, profile) so users pasting
//! `moonproof -v version` into a bug report give a precise binary
//! fingerprint.

use crate::cli::VersionArgs;
use crate::output;

const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");
const GIT_SHA: &str = env!("VERGEN_GIT_SHA");
const GIT_COMMIT_TIMESTAMP: &str = env!("VERGEN_GIT_COMMIT_TIMESTAMP");
const BUILD_TIMESTAMP: &str = env!("VERGEN_BUILD_TIMESTAMP");
const RUSTC_SEMVER: &str = env!("VERGEN_RUSTC_SEMVER");
const RUSTC_CHANNEL: &str = env!("VERGEN_RUSTC_CHANNEL");
const CARGO_TARGET: &str = env!("VERGEN_CARGO_TARGET_TRIPLE");
const CARGO_PROFILE: &str = env!("VERGEN_CARGO_DEBUG");

pub fn run(_args: &VersionArgs, verbose: bool) {
    let profile = if CARGO_PROFILE == "true" {
        "debug"
    } else {
        "release"
    };
    if output::is_json(false) {
        let payload = serde_json::json!({
            "version": PKG_VERSION,
            "git_sha": GIT_SHA,
            "git_commit_time": GIT_COMMIT_TIMESTAMP,
            "build_time": BUILD_TIMESTAMP,
            "rustc": RUSTC_SEMVER,
            "rustc_channel": RUSTC_CHANNEL,
            "target": CARGO_TARGET,
            "profile": profile,
            "ledger_era": moonproof_ledger::ERA.as_str(),
        });
        let _ = output::print_json(&payload);
        return;
    }
    if verbose {
        print_verbose(profile);
    } else {
        print_short();
    }
}

fn print_short() {
    println!(
        "{} {} {}",
        output::style::bold("moonproof"),
        PKG_VERSION,
        output::style::dim(&format!("({GIT_SHA})"))
    );
}

fn print_verbose(profile: &str) {
    println!("{} {PKG_VERSION}", output::style::bold("moonproof"));
    let mut kv = output::Kv::new().indent(2);
    kv.row("git-sha", GIT_SHA);
    kv.row("git-commit-time", GIT_COMMIT_TIMESTAMP);
    kv.row("build-time", BUILD_TIMESTAMP);
    kv.row("rustc", format!("{RUSTC_SEMVER} ({RUSTC_CHANNEL})"));
    kv.row("target", CARGO_TARGET);
    kv.row("profile", profile);
    kv.row("ledger-era", moonproof_ledger::ERA.as_str());
    kv.print();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vergen_constants_are_non_empty() {
        // Guards against a future build.rs change that drops one of
        // the expected envs without `version` failing gracefully.
        assert_ne!(PKG_VERSION, "");
        assert_ne!(GIT_SHA, "");
        assert_ne!(BUILD_TIMESTAMP, "");
        assert_ne!(RUSTC_SEMVER, "");
        assert_ne!(CARGO_TARGET, "");
    }

    #[test]
    fn run_short_and_verbose_both_succeed() {
        run(&VersionArgs {}, false);
        run(&VersionArgs {}, true);
    }
}
