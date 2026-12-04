//! Lifting each committed fixture's compactc output reproduces the
//! `contract.mpir` committed beside it, so a lifter change shows up as
//! a diff to review. Regenerate with `cargo xtask fixtures`; whether the
//! lifted IR behaves like the official runtime is checked by
//! `upstream_conformance` and `cargo xtask compact-corpus`.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `(stock emit directory, committed IR)` for every fixture.
fn fixtures() -> Vec<(PathBuf, PathBuf)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) {
        if dir.join("contract/index.js").is_file() && dir.join("contract.mpir").is_file() {
            out.push((dir.to_path_buf(), dir.join("contract.mpir")));
        }
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root().join("crates/test-fixtures/contracts"), &mut out);
    out.push((
        root().join("crates/compact-lift/tests/fixtures/foreign_curves"),
        root().join("crates/runtime-ir/tests/fixtures/extracted_foreign_curves.mpir"),
    ));
    out
}

#[test]
fn lifting_reproduces_every_committed_fixture() {
    let fixtures = fixtures();
    assert!(fixtures.len() >= 20, "found {} fixtures", fixtures.len());
    let mut stale = Vec::new();
    for (dir, committed) in &fixtures {
        let lifted = moonproof_compact_lift::lift_index_js(dir)
            .unwrap_or_else(|e| panic!("lift {}: {e}", dir.display()));
        let committed_ir = moonproof_runtime_ir::from_path(committed)
            .unwrap_or_else(|e| panic!("load {}: {e}", committed.display()));
        if serde_json::to_value(&lifted).unwrap() != serde_json::to_value(&committed_ir).unwrap() {
            stale.push(dir.display().to_string());
        }
    }
    assert!(
        stale.is_empty(),
        "lifting no longer reproduces these fixtures; review the change and run \
         `cargo xtask fixtures`:\n{}",
        stale.join("\n")
    );
}
