//! `moonproof version [-v]` — print build identity.
//!
//! Verbosity is taken from the inherited global `-v` count: `-v`
//! prints the full vergen-stamped manifest (git sha, commit timestamp,
//! build timestamp, rustc, cargo target, profile) so users pasting
//! `moonproof -v version` into a bug report give a precise binary
//! fingerprint.

use crate::cli::VersionArgs;

const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");
const GIT_SHA: &str = env!("VERGEN_GIT_SHA");
const GIT_COMMIT_TIMESTAMP: &str = env!("VERGEN_GIT_COMMIT_TIMESTAMP");
const BUILD_TIMESTAMP: &str = env!("VERGEN_BUILD_TIMESTAMP");
const RUSTC_SEMVER: &str = env!("VERGEN_RUSTC_SEMVER");
const RUSTC_CHANNEL: &str = env!("VERGEN_RUSTC_CHANNEL");
const CARGO_TARGET: &str = env!("VERGEN_CARGO_TARGET_TRIPLE");
const CARGO_PROFILE: &str = env!("VERGEN_CARGO_DEBUG");

pub fn run(_args: &VersionArgs, verbose: bool) {
    if verbose {
        print_verbose();
    } else {
        print_short();
    }
}

fn print_short() {
    println!("moonproof {PKG_VERSION} ({GIT_SHA})");
}

fn print_verbose() {
    let profile = if CARGO_PROFILE == "true" {
        "debug"
    } else {
        "release"
    };
    println!("moonproof {PKG_VERSION}");
    println!("  git-sha:           {GIT_SHA}");
    println!("  git-commit-time:   {GIT_COMMIT_TIMESTAMP}");
    println!("  build-time:        {BUILD_TIMESTAMP}");
    println!("  rustc:             {RUSTC_SEMVER} ({RUSTC_CHANNEL})");
    println!("  target:            {CARGO_TARGET}");
    println!("  profile:           {profile}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vergen_constants_are_non_empty() {
        // Guards against a future build.rs change that drops one of
        // the expected envs without `version` failing gracefully.
        assert!(!PKG_VERSION.is_empty());
        assert!(!GIT_SHA.is_empty());
        assert!(!BUILD_TIMESTAMP.is_empty());
        assert!(!RUSTC_SEMVER.is_empty());
        assert!(!CARGO_TARGET.is_empty());
    }

    #[test]
    fn run_short_and_verbose_both_succeed() {
        run(&VersionArgs {}, false);
        run(&VersionArgs {}, true);
    }
}
