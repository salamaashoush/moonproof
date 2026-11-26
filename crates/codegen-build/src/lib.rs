//! `build.rs` helper.  Drop one line into a `moonproof init`-scaffolded
//! project's build script:
//!
//! ```ignore
//! fn main() {
//!     moonproof_codegen_build::run().expect("moonproof codegen failed");
//! }
//! ```
//!
//! On every cargo build, this helper:
//!
//! 1. Reads `moonproof.toml` from `CARGO_MANIFEST_DIR`.
//! 2. For each `[contracts.<name>]`, loads the typed IR from
//!    `<output_dir>/runtime-ir.cbor` (default `zk/<name>/`).
//! 3. Emits Rust source into `OUT_DIR` so the resulting modules are
//!    available to user code via `include!`.  When `[codegen] commit
//!    = true`, also writes the source into `<out_dir>/<name>.rs` in
//!    the project tree so the result can be checked into git for PR
//!    review.
//! 4. Re-runs whenever any `.compact`, `runtime-ir.cbor`,
//!    `manifest.toml`, or key file changes.
//!
//! Top-of-page example uses `ignore` because doc-tests run outside
//! the build-script harness and would fail on the missing
//! `CARGO_MANIFEST_DIR` / `OUT_DIR`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, lock::IrLock};
use serde::Deserialize;

/// Build-time wrapper.  Surface intended for `build.rs main()`:
///
/// ```ignore
/// moonproof_codegen_build::run().expect("moonproof codegen failed");
/// ```
pub fn run() -> Result<()> {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| anyhow!("CARGO_MANIFEST_DIR not set — call this from build.rs"))?;
    let out_dir = std::env::var_os("OUT_DIR")
        .ok_or_else(|| anyhow!("OUT_DIR not set — call this from build.rs"))?;
    run_from_paths(Path::new(&manifest_dir), Path::new(&out_dir))
}

/// Test-friendly variant — works on arbitrary directories.
pub fn run_from_paths(manifest_dir: &Path, out_dir: &Path) -> Result<()> {
    let manifest_path = manifest_dir.join("moonproof.toml");
    if !manifest_path.exists() {
        // No moonproof.toml — nothing to do.  Don't error: callers
        // may be running in a worktree that doesn't yet have a
        // contract layout.
        emit_rerun(&manifest_path);
        return Ok(());
    }

    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let cfg: BuildManifest =
        toml::from_str(&raw).with_context(|| format!("parsing {}", manifest_path.display()))?;

    if cfg.contracts.is_empty() {
        emit_rerun(&manifest_path);
        return Ok(());
    }

    // `[toolchain] ir_source` selects fork-compile vs lift vs auto; the
    // build.rs path defaults to `auto` (use a fresh cbor, else fork-compile
    // when the patched compactc is reachable, else lift the stock output).
    let ir_source = match cfg.toolchain.as_ref().and_then(|t| t.ir_source.as_deref()) {
        Some(s) => s
            .parse::<moonproof_compactc_runner::IrSource>()
            .map_err(|e| anyhow::anyhow!("[toolchain] ir_source: {e}"))?,
        None => moonproof_compactc_runner::IrSource::default(),
    };

    let codegen_out_in_tree = cfg
        .codegen
        .as_ref()
        .and_then(|c| c.commit.unwrap_or(false).then_some(()))
        .map(|()| {
            cfg.codegen
                .as_ref()
                .and_then(|c| c.out_dir.clone())
                .unwrap_or_else(|| "src/contracts".to_owned())
        });

    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    if let Some(in_tree) = &codegen_out_in_tree {
        let p = manifest_dir.join(in_tree);
        std::fs::create_dir_all(&p).with_context(|| format!("creating {}", p.display()))?;
    }

    emit_rerun(&manifest_path);

    for (name, section) in &cfg.contracts {
        // Default output dir matches the canonical `managed/<name>/`
        // layout (see `moonproof_config::paths::managed_dir`); kept
        // hardcoded here so the build-script crate doesn't take a
        // dep on `moonproof-config` for one path-join.
        let contract_dir = section.output_dir.as_ref().map_or_else(
            || manifest_dir.join("managed").join(name),
            |d| manifest_dir.join(d),
        );

        // Run compactc if the .compact source is newer than the
        // contract's runtime-ir.cbor (or no output exists yet). Lets
        // `cargo build` / `cargo run` drive the full compactc →
        // codegen cycle without requiring a prior `moonproof build`.
        let source_rel = section
            .source
            .clone()
            .unwrap_or_else(|| format!("contracts/{name}.compact"));
        let source_path = manifest_dir.join(&source_rel);
        if let Some(src) = &section.source {
            emit_rerun(&manifest_dir.join(src));
        }
        match moonproof_compactc_runner::ensure_runtime_ir(&contract_dir, &source_path, ir_source)
            .with_context(|| format!("compactc step for `{name}`"))?
        {
            moonproof_compactc_runner::CompileOutcome::Compiled
            | moonproof_compactc_runner::CompileOutcome::UpToDate => {}
            moonproof_compactc_runner::CompileOutcome::NoSource => {
                // Pre-compiled artifacts may already be on disk;
                // proceed if so, skip otherwise.
                if !contract_dir.exists() {
                    continue;
                }
            }
        }
        if !contract_dir.exists() {
            continue;
        }

        emit_rerun_recursively(&contract_dir);
        if let Some(src) = &section.source {
            emit_rerun(&manifest_dir.join(src));
        }

        let typed = load_typed_contract_ir(name, &contract_dir)
            .with_context(|| format!("loading typed IR for `{name}`"))?;

        let emitted = moonproof_codegen::emit(&typed, moonproof_codegen::Lang::Rust)
            .with_context(|| format!("emitting `{name}`"))?;
        let runtime_ir_filename = emitted.runtime_ir_filename.clone();
        let lock = IrLock::from_typed(&typed);

        // Always write into OUT_DIR so build-script consumers can
        // `include!` the path-resolved file.
        write_atomic(&out_dir.join(&emitted.source_filename), &emitted.source)?;
        write_atomic_bytes(
            &out_dir.join(&runtime_ir_filename),
            &emitted.runtime_ir_cbor,
        )?;

        // Optionally also write into the source tree.
        if let Some(in_tree_rel) = &codegen_out_in_tree {
            let in_tree = manifest_dir.join(in_tree_rel);
            std::fs::create_dir_all(&in_tree)
                .with_context(|| format!("creating {}", in_tree.display()))?;
            write_atomic(&in_tree.join(&emitted.source_filename), &emitted.source)?;
            write_atomic_bytes(
                &in_tree.join(&runtime_ir_filename),
                &emitted.runtime_ir_cbor,
            )?;
            write_atomic(
                &in_tree.join(format!("{name}.ir.lock.json")),
                &lock
                    .to_json_string()
                    .map_err(|e| anyhow!("serializing ir.lock.json: {e}"))?,
            )?;
        }
    }

    Ok(())
}

fn emit_rerun(p: &Path) {
    println!("cargo:rerun-if-changed={}", p.display());
}

fn emit_rerun_recursively(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                emit_rerun_recursively(&p);
            } else {
                emit_rerun(&p);
            }
        }
    }
    emit_rerun(dir);
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn write_atomic_bytes(path: &Path, content: &[u8]) -> Result<()> {
    if let Ok(existing) = std::fs::read(path) {
        if existing == content {
            return Ok(());
        }
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Minimal mirror of the bits of moonproof.toml the build script reads.
// Mirrors crates/cli/src/config/schema.rs's ContractSection +
// CodegenSection without pulling that crate in (build deps stay
// lean).
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct BuildManifest {
    contracts: BTreeMap<String, ContractSection>,
    codegen: Option<CodegenSection>,
    toolchain: Option<ToolchainSection>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ToolchainSection {
    ir_source: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ContractSection {
    source: Option<String>,
    output_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CodegenSection {
    commit: Option<bool>,
    out_dir: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn no_manifest_is_a_no_op() {
        let tmp = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        run_from_paths(tmp.path(), out.path()).unwrap();
        // No source file emitted — directory should be empty.
        let entries: Vec<_> = std::fs::read_dir(out.path()).unwrap().collect();
        assert!(entries.is_empty());
    }

    #[test]
    fn empty_contracts_section_is_a_no_op() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("moonproof.toml"),
            "[project]\nname = \"x\"\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        run_from_paths(tmp.path(), out.path()).unwrap();
        let entries: Vec<_> = std::fs::read_dir(out.path()).unwrap().collect();
        assert!(entries.is_empty());
    }

    #[test]
    fn writes_emitted_source_to_out_dir() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path();
        // Mirror the counter fixture into the project tree so the
        // build script has something to load.
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("test-fixtures/contracts/counter");
        let dst = project.join("managed/counter");
        copy_dir(&fixture, &dst);
        std::fs::write(
            project.join("moonproof.toml"),
            "[contracts.counter]\noutput_dir = \"managed/counter\"\n",
        )
        .unwrap();

        let out = TempDir::new().unwrap();
        run_from_paths(project, out.path()).unwrap();

        let src_path = out.path().join("counter.rs");
        let ir_path = out.path().join("counter.runtime-ir.cbor");
        assert!(src_path.exists(), "{}", src_path.display());
        assert!(ir_path.exists(), "{}", ir_path.display());
        let body = std::fs::read_to_string(&src_path).unwrap();
        assert!(body.contains("pub struct Counter"));
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let dst = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_dir(&e.path(), &dst);
            } else {
                std::fs::copy(e.path(), dst).unwrap();
            }
        }
    }
}
