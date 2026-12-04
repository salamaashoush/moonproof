//! Keeps every Midnight ledger crate behind `crates/ledger`.
//!
//! moonproof builds against two ledger generations. They are separate
//! crate graphs, and which one a build targets is a feature on
//! `moonproof-ledger`. A crate that reaches for `midnight-*` directly
//! pins itself to one generation and silently drops out of the other
//! build, so the boundary is checked rather than merely documented.

use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

/// The one crate allowed to name a `midnight-*` package.
const FACADE: &str = "crates/ledger";

/// This file, relative to the workspace root. Its test module quotes
/// the very lines it asserts are violations.
const SELF: &str = "xtask/src/check_ledger_boundary.rs";

/// The upstream crates the facade owns, hyphenated as cargo spells
/// them. Matching these by name rather than by a `midnight` prefix
/// keeps our own `midnight_keys` module and the `@midnight-ntwrk` npm
/// scope out of it.
const LEDGER_CRATES: [&str; 17] = [
    "midnight-ledger",
    "midnight-ledger-v9",
    "midnight-ledger-static",
    "midnight-zswap",
    "midnight-coin-structure",
    "midnight-transient-crypto",
    "midnight-transient-crypto-old",
    "midnight-onchain-runtime",
    "midnight-onchain-state",
    "midnight-onchain-vm",
    "midnight-base-crypto",
    "midnight-serialize",
    "midnight-storage",
    "midnight-zkir",
    "midnight-zkir-v2",
    "midnight-zkir-v3",
    "midnight-zk-stdlib",
];

struct Violation {
    path: String,
    line: usize,
    text: String,
}

pub fn run(root: &Path) -> Result<()> {
    let mut violations = Vec::new();

    for rel in tracked_files(root)? {
        if rel.starts_with(FACADE) {
            continue;
        }
        let is_manifest = rel.ends_with("Cargo.toml");
        let is_rust = Path::new(&rel).extension().is_some_and(|ext| ext == "rs");
        if !is_manifest && !is_rust {
            continue;
        }
        // The root manifest declares the packages the facade consumes.
        if rel == "Cargo.toml" {
            continue;
        }
        // This checker's own tests quote the violations they assert on,
        // so scanning it reports the fixtures as real findings.
        if rel == SELF {
            continue;
        }

        let text = fs::read_to_string(root.join(&rel)).with_context(|| format!("reading {rel}"))?;
        for (i, line) in text.lines().enumerate() {
            if let Some(hit) = offending(line, is_manifest) {
                violations.push(Violation {
                    path: rel.clone(),
                    line: i + 1,
                    text: hit.to_owned(),
                });
            }
        }
    }

    if violations.is_empty() {
        println!("ledger boundary clean — no crate outside {FACADE} names a midnight-* package");
        return Ok(());
    }

    eprintln!(
        "{} direct use(s) of a Midnight ledger crate outside {FACADE}:\n",
        violations.len()
    );
    for v in &violations {
        eprintln!("  {}:{}  {}", v.path, v.line, v.text.trim());
    }
    eprintln!(
        "\nGo through `moonproof-ledger` instead — it re-exports the ledger,\n\
         zswap, coin_structure, transient_crypto, onchain_runtime,\n\
         base_crypto, serialize, storage and zkir modules for whichever\n\
         generation the build targets:\n\n    \
         use moonproof_ledger::{{ledger, zswap, base_crypto}};\n"
    );
    bail!("ledger boundary violated");
}

/// Returns the offending fragment, or `None` when the line is clean.
/// A manifest line only counts when it *declares a dependency*; a Rust
/// line only when it names a crate path.
fn offending(line: &str, is_manifest: bool) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') || trimmed.starts_with("//") {
        return None;
    }
    if is_manifest {
        // A dependency line leads with the package name, so an exact
        // match on the key is enough — and it ignores the same name
        // appearing inside a `description = "..."`.
        let key = trimmed.split(['=', '.', ' ']).next().unwrap_or("");
        return LEDGER_CRATES.contains(&key).then_some(line);
    }
    // In Rust only a crate *path root* counts. `send_midnight_transaction`
    // and our own `crate::wallet::midnight_keys` are not the boundary.
    LEDGER_CRATES
        .iter()
        .any(|c| names_crate_path(line, &c.replace('-', "_")))
        .then_some(line)
}

/// True when `line` uses `krate::…` as a path root — the identifier
/// must not continue on either side, and must not be reached through
/// `crate::` / `self::` / `super::`.
fn names_crate_path(line: &str, krate: &str) -> bool {
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(off) = line[from..].find(krate) {
        let start = from + off;
        let end = start + krate.len();
        from = end;

        let ident_before = start > 0 && {
            let c = bytes[start - 1] as char;
            c == '_' || c.is_alphanumeric()
        };
        let ident_after = bytes
            .get(end)
            .is_some_and(|b| *b == b'_' || (*b as char).is_alphanumeric());
        if ident_before || ident_after {
            continue;
        }
        if !line[end..].starts_with("::") {
            continue;
        }
        if line[..start].ends_with("::") {
            continue; // crate::… / self::… / super::…
        }
        return true;
    }
    false
}

fn tracked_files(root: &Path) -> Result<Vec<String>> {
    let out = std::process::Command::new("git")
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .context("running `git ls-files`")?;
    if !out.status.success() {
        bail!("`git ls-files` failed in {}", root.display());
    }
    Ok(String::from_utf8(out.stdout)
        .context("`git ls-files` output is not UTF-8")?
        .lines()
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::offending;

    #[test]
    fn manifest_dependency_line_is_a_violation() {
        assert!(offending("midnight-ledger.workspace = true", true).is_some());
        assert!(offending("midnight-zswap = { workspace = true }", true).is_some());
    }

    #[test]
    fn manifest_line_merely_mentioning_a_crate_is_fine() {
        assert!(offending("description = \"mirrors midnight-ledger\"", true).is_none());
    }

    #[test]
    fn rust_crate_path_is_a_violation() {
        assert!(offending("use midnight_ledger::structure::Transaction;", false).is_some());
        assert!(offending("    let x: midnight_zswap::Offer = y;", false).is_some());
    }

    #[test]
    fn our_own_identifiers_that_merely_contain_midnight_are_fine() {
        assert!(offending("    self.send_midnight_transaction(tx).await", false).is_none());
        assert!(offending("use crate::wallet::midnight_keys::DustSecretKey;", false).is_none());
        assert!(offending("use midnight_serialize_shim::serialize_to_hex;", false).is_none());
        assert!(offending("fn midnight_zswap_coin_public_key() -> Key {", false).is_none());
    }

    #[test]
    fn facade_path_is_fine() {
        assert!(offending(
            "use moonproof_ledger::ledger::structure::Transaction;",
            false
        )
        .is_none());
    }

    #[test]
    fn npm_scope_is_not_a_crate() {
        assert!(offending("//! drop-in for @midnight-ntwrk/midnight-js", false).is_none());
        assert!(
            offending("\"@midnight-ntwrk/ledger-v8\": \"8.1.1\"", false).is_none(),
            "npm dependency spellings must not trip the Rust boundary"
        );
    }

    #[test]
    fn comments_are_ignored() {
        assert!(offending("// midnight_ledger used to live here", false).is_none());
        assert!(offending("# midnight-ledger = ...", true).is_none());
    }
}
