//! Regenerate every committed contract fixture with the installed
//! compactc and moonproof's lifter.
//!
//! - `crates/test-fixtures/contracts/**/<name>.compact`: compiled in
//!   place (keys included), then lifted into `contract.mpir`.
//! - `crates/ir/tests/fixtures/<name>.compact`: lifted into
//!   `<name>.mpir`; `extracted_foreign_curves_provable` also keeps its
//!   manifest, ZKIR and verifier keys. The counter, mint, registry,
//!   schnorr and vault `.mpir` files are copies of the test-fixtures IR.
//! - `crates/compact-lift/tests/fixtures/foreign_curves`: the stock
//!   emit of `extracted_foreign_curves.compact`, with its source map.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Parser;
use moonproof_compactc_runner::{CompileOptions, ensure_mpir_with_options};
use rayon::prelude::*;

/// Generated outputs of one compile, cleared before recompiling so a
/// renamed or removed circuit leaves nothing behind.
const OUTPUTS: [&str; 5] = ["contract", "compiler", "keys", "zkir", "contract.mpir"];
const PROVABLE: &str = "extracted_foreign_curves_provable";
const TEST_FIXTURE_COPIES: [&str; 5] = ["counter", "mint", "registry", "schnorr", "vault"];

#[derive(Parser)]
#[command(about = "Regenerate contract fixtures with compactc and the lifter")]
struct Args {
    /// Only fixtures whose path contains this.
    #[arg(long)]
    only: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let root = moonproof_conformance::workspace_root();
    println!("compactc {}", moonproof_conformance::compactc_version()?);
    let selected = |p: &Path| {
        args.only
            .as_deref()
            .is_none_or(|o| p.to_string_lossy().contains(o))
    };

    let contracts = root.join("crates/test-fixtures/contracts");
    // A directory holds one compiled contract; where it has several
    // sources (library modules compiled standalone), the last wins.
    let mut sources: Vec<PathBuf> = compact_files(&contracts, true)?
        .into_iter()
        .filter(|p| selected(p))
        .collect();
    sources.reverse();
    sources.dedup_by(|a, b| a.parent() == b.parent());
    run_all(&sources, |source| {
        let dir = source.parent().context("fixture source has a directory")?;
        compile_into(source, dir, false)
    })?;

    let ir_fixtures = root.join("crates/ir/tests/fixtures");
    let scratch = root.join("target/conformance-fixtures");
    let sources: Vec<PathBuf> = compact_files(&ir_fixtures, false)?
        .into_iter()
        .filter(|p| selected(p))
        .collect();
    run_all(&sources, |source| {
        let stem = file_stem(source)?;
        let out = scratch.join(stem);
        compile_into(source, &out, stem != PROVABLE)?;
        std::fs::copy(
            out.join("contract.mpir"),
            ir_fixtures.join(format!("{stem}.mpir")),
        )?;
        if stem == PROVABLE {
            copy_zk_artifacts(&out, &ir_fixtures.join(PROVABLE))?;
        }
        if stem == "extracted_foreign_curves" {
            let stock = root.join("crates/compact-lift/tests/fixtures/foreign_curves");
            for rel in [
                "contract/index.js",
                "compiler/contract-info.json",
                moonproof_compact_lift::TYPED_IR_FILE,
                moonproof_compact_lift::SOURCE_MAP_FILE,
            ] {
                std::fs::create_dir_all(stock.join(rel).parent().context("parent")?)?;
                std::fs::copy(out.join(rel), stock.join(rel))?;
            }
        }
        Ok(())
    })?;
    for name in TEST_FIXTURE_COPIES {
        std::fs::copy(
            contracts.join(name).join("contract.mpir"),
            ir_fixtures.join(format!("{name}.mpir")),
        )?;
    }
    println!("fixtures regenerated");
    Ok(())
}

/// Compile `source` into `out`, clearing previous outputs, and lift it.
fn compile_into(source: &Path, out: &Path, skip_zk: bool) -> Result<()> {
    for name in OUTPUTS {
        let path = out.join(name);
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else if path.is_file() {
            std::fs::remove_file(&path)?;
        }
    }
    let options = CompileOptions {
        skip_zk,
        quiet: true,
        ..CompileOptions::default()
    };
    ensure_mpir_with_options(out, source, &options)
        .with_context(|| format!("{}", source.display()))?;
    if !skip_zk && !out.join("keys").is_dir() && has_provable_circuits(out) {
        bail!("{}: compactc produced no keys", source.display());
    }
    Ok(())
}

fn has_provable_circuits(out: &Path) -> bool {
    std::fs::read_dir(out.join("zkir")).is_ok_and(|mut entries| entries.next().is_some())
}

fn copy_zk_artifacts(out: &Path, dest: &Path) -> Result<()> {
    if dest.is_dir() {
        std::fs::remove_dir_all(dest)?;
    }
    for (dir, ext) in [("zkir", "bzkir"), ("keys", "verifier")] {
        std::fs::create_dir_all(dest.join(dir))?;
        for entry in std::fs::read_dir(out.join(dir))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == ext) {
                std::fs::copy(
                    &path,
                    dest.join(dir).join(path.file_name().context("name")?),
                )?;
            }
        }
    }
    std::fs::create_dir_all(dest.join("compiler"))?;
    std::fs::copy(
        out.join("compiler/contract-manifest.json"),
        dest.join("compiler/contract-manifest.json"),
    )?;
    Ok(())
}

fn run_all(sources: &[PathBuf], job: impl Fn(&Path) -> Result<()> + Sync) -> Result<()> {
    let failures: Vec<String> = sources
        .par_iter()
        .filter_map(|source| {
            println!("  {}", source.display());
            job(source).err().map(|e| format!("{e:#}"))
        })
        .collect();
    if !failures.is_empty() {
        bail!(
            "{} fixtures failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
    Ok(())
}

/// `.compact` files in `dir`, descending into subdirectories when
/// `recursive`.
fn compact_files(dir: &Path, recursive: bool) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("{}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            if recursive {
                out.extend(compact_files(&path, true)?);
            }
        } else if path.extension().is_some_and(|e| e == "compact") {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn file_stem(path: &Path) -> Result<&str> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .with_context(|| format!("{} has no file name", path.display()))
}
