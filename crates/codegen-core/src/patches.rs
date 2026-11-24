//! The `[patch.crates-io]` block a project outside this workspace needs
//! to resolve moonproof's ledger stack.
//!
//! moonproof builds against two Midnight ledger generations at once.
//! Ledger 8 comes from crates.io and ledger 9 from git, and the crates
//! they share — `midnight-storage`, `midnight-base-crypto`,
//! `midnight-serialize`, `midnight-zkir` — have to resolve to a single
//! copy or the two graphs disagree on types at the seam. `[patch]` is
//! the only mechanism that redirects a *transitive* crates.io dep, so
//! the block is load-bearing. Some of the required versions
//! (`midnight-zkir ^2.2.0`) were never published at all.
//!
//! Cargo does not propagate `[patch]` to consumers: it applies only in
//! the root manifest of the build. So a scaffolded project, or any
//! scratch crate a test builds, has to carry its own copy. Both take it
//! from here rather than restating it, so neither can drift as the
//! ledger pins move.

/// Extract the `[patch.crates-io]` table from a Cargo manifest,
/// header line included. Empty when the manifest has no such table.
///
/// Runs to the next top-level table or to end of input. The block is
/// flat — a nested `[patch.crates-io.foo]` would terminate it early,
/// which is why the workspace manifest keeps every entry inline.
#[must_use]
pub fn patch_crates_io_section(manifest: &str) -> &str {
    const HEADER: &str = "[patch.crates-io]";
    let Some(start) = manifest.find(HEADER) else {
        return "";
    };
    let body_at = start + HEADER.len();
    let end = manifest[body_at..]
        .find("\n[")
        .map_or(manifest.len(), |i| body_at + i);
    manifest[start..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_section_yields_empty() {
        assert_eq!(patch_crates_io_section("[workspace]\nmembers = []\n"), "");
    }

    #[test]
    fn section_runs_to_the_next_top_level_table() {
        let manifest = "\
[package]
name = \"x\"

[patch.crates-io]
a = { git = \"g\" }
b = { git = \"g\" }

[profile.release]
lto = true
";
        assert_eq!(
            patch_crates_io_section(manifest),
            "[patch.crates-io]\na = { git = \"g\" }\nb = { git = \"g\" }"
        );
    }

    #[test]
    fn section_at_end_of_file_runs_to_eof() {
        let manifest = "[workspace]\n\n[patch.crates-io]\na = { git = \"g\" }\n";
        assert_eq!(
            patch_crates_io_section(manifest),
            "[patch.crates-io]\na = { git = \"g\" }"
        );
    }

    #[test]
    fn comments_inside_the_section_survive() {
        let manifest = "[patch.crates-io]\n# why this entry exists\na = { git = \"g\" }\n";
        assert!(patch_crates_io_section(manifest).contains("# why this entry exists"));
    }

    /// The real manifest must keep a flat block: a nested
    /// `[patch.crates-io.<name>]` table would truncate the extraction.
    #[test]
    fn workspace_manifest_section_is_flat_and_nonempty() {
        let manifest = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"));
        let section = patch_crates_io_section(manifest);
        assert!(section.starts_with("[patch.crates-io]"), "{section}");
        assert!(section.contains("midnight-zkir"), "{section}");
        assert!(
            !section.contains("[patch.crates-io."),
            "nested patch table would truncate the extraction"
        );
    }
}
