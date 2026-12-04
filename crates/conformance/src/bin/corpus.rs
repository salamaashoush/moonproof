//! Compile every contract in the official Compact repository's
//! `examples/` and `test-contracts/` with the installed compactc, then
//! run each through moonproof and the official compact-runtime.
//!
//! Known disagreements live in `corpus-baseline.txt`. A finding missing
//! from it fails the run; a baseline entry that no longer reproduces is
//! reported so the baseline only ever shrinks.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::Parser;
use moonproof_compactc_runner::{CompileOptions, compile_if_stale_with_options};
use moonproof_conformance::oracle::Oracle;
use moonproof_conformance::runner::{ContractReport, Finding, run_contract};
use rayon::prelude::*;

const UPSTREAM_REPO: &str = "https://github.com/LFDT-Minokawa/compact";
const CORPUS_DIRS: [&str; 2] = ["examples", "test-contracts"];
/// Upstream marks a contract its compiler must reject with this file.
const COMPILE_FAIL_MARKER: &str = "compile.fail.test.ts";

#[derive(Parser)]
#[command(about = "Run the official Compact corpus through moonproof")]
struct Args {
    /// A checkout of the Compact repository at the installed compiler's
    /// release. Defaults to a shallow clone of tag `v<version>` under
    /// `target/compact-src/`.
    #[arg(long, env = "MOONPROOF_COMPACT_SRC")]
    src: Option<PathBuf>,
    /// Only contracts whose path contains this.
    #[arg(long)]
    filter: Option<String>,
    /// Rewrite the baseline to exactly this run's findings.
    #[arg(long)]
    update_baseline: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let root = moonproof_conformance::workspace_root();
    let version = moonproof_conformance::compactc_version()?;
    let src = match args.src {
        Some(src) => src,
        None => checkout(&root.join("target").join("compact-src"), &version)?,
    };
    let out_root = root.join("target").join("compact-corpus").join(&version);
    let baseline_path = root.join("crates/conformance/corpus-baseline.txt");

    let sources = collect_sources(&src, args.filter.as_deref())?;
    println!(
        "compactc {version}: {} contracts from {}",
        sources.len(),
        src.display()
    );

    let started = Instant::now();
    let compiled: Vec<(String, PathBuf)> = sources
        .par_iter()
        .filter_map(|source| {
            let rel = rel_name(&src, source);
            let out = out_root.join(&rel);
            let options = CompileOptions {
                skip_zk: true,
                quiet: true,
                ..CompileOptions::default()
            };
            let ok = compile_if_stale_with_options(source, &out, &options).is_ok()
                && out.join("contract").join("index.js").is_file();
            ok.then_some((rel, out))
        })
        .collect();
    let compile_time = started.elapsed();
    let rejected = sources.len() - compiled.len();

    let started = Instant::now();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut oracle = Oracle::spawn()?;
    let mut compiled = compiled;
    compiled.sort();
    let reports: Vec<ContractReport> = compiled
        .iter()
        .map(|(rel, dir)| run_contract(rel, dir, &mut oracle, &rt))
        .collect();
    let run_time = started.elapsed();

    let report_path = out_root.join("report.json");
    std::fs::create_dir_all(&out_root)?;
    std::fs::write(&report_path, serde_json::to_vec_pretty(&reports)?)?;

    let circuits: usize = reports.iter().map(|r| r.counts.circuits).sum();
    let matched: usize = reports.iter().map(|r| r.counts.matched).sum();
    let both_failed: usize = reports.iter().map(|r| r.counts.both_failed).sum();
    let skipped: usize = reports.iter().map(|r| r.counts.skipped).sum();
    let findings: Vec<_> = reports.iter().flat_map(|r| &r.findings).collect();
    let interpreted: usize = reports.iter().map(|r| r.interpreted.len()).sum();
    println!(
        "compiled {} (compactc rejected {rejected}) in {compile_time:.1?}; ran in {run_time:.1?} \
         against compact-runtime {}",
        compiled.len(),
        oracle.runtime_version()
    );
    println!(
        "exported circuits {circuits}: {matched} match, {both_failed} fail in both, \
         {skipped} skipped; {} findings; {interpreted} circuits without bytecode; report {}",
        findings.len(),
        report_path.display()
    );

    check_baseline(
        &baseline_path,
        &findings,
        args.filter.as_deref(),
        args.update_baseline,
    )
}

/// Compare this run's findings with the committed baseline, or rewrite
/// it with `update`.
fn check_baseline(
    baseline_path: &Path,
    findings: &[&Finding],
    filter: Option<&str>,
    update: bool,
) -> Result<()> {
    let current: BTreeSet<String> = findings.iter().map(|f| f.key()).collect();
    if update {
        let mut text = String::from(
            "# Known disagreements between moonproof and the official Compact toolchain,\n\
             # one `<contract> <subject> <kind>` per line. Written by\n\
             # `cargo xtask compact-corpus --update-baseline`; fix entries, never add by hand.\n",
        );
        for key in &current {
            text.push_str(key);
            text.push('\n');
        }
        std::fs::write(baseline_path, text)?;
        println!("baseline rewritten with {} entries", current.len());
        return Ok(());
    }

    let baseline: BTreeSet<String> = std::fs::read_to_string(baseline_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();
    let in_scope =
        |key: &str| filter.is_none_or(|f| key.split(' ').next().is_some_and(|c| c.contains(f)));
    let fixed: Vec<_> = baseline
        .iter()
        .filter(|k| in_scope(k) && !current.contains(*k))
        .collect();
    for key in &fixed {
        println!("fixed (remove from the baseline): {key}");
    }
    let new: Vec<_> = findings
        .iter()
        .filter(|f| !baseline.contains(&f.key()))
        .collect();
    for f in &new {
        println!("NEW {}: {}", f.key(), f.detail);
    }
    if !new.is_empty() {
        bail!("{} findings not in the baseline", new.len());
    }
    if !fixed.is_empty() {
        bail!(
            "{} baseline entries no longer reproduce; run with --update-baseline",
            fixed.len()
        );
    }
    Ok(())
}

/// A shallow clone of the Compact repository at `v<version>`, reused
/// when already present.
fn checkout(cache: &Path, version: &str) -> Result<PathBuf> {
    let dir = cache.join(format!("v{version}"));
    if dir.join("examples").is_dir() {
        return Ok(dir);
    }
    std::fs::create_dir_all(cache)?;
    let status = Command::new("git")
        .args(["clone", "--quiet", "--depth", "1", "--branch"])
        .arg(format!("v{version}"))
        .arg(UPSTREAM_REPO)
        .arg(&dir)
        .status()
        .context("running git clone")?;
    if !status.success() {
        bail!("cloning {UPSTREAM_REPO} at v{version} failed");
    }
    Ok(dir)
}

/// Every `.compact` under the corpus directories, minus the ones
/// upstream expects its compiler to reject.
fn collect_sources(src: &Path, filter: Option<&str>) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        if dir.join(COMPILE_FAIL_MARKER).is_file() {
            return Ok(());
        }
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else if path.extension().is_some_and(|e| e == "compact") {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for corpus in CORPUS_DIRS {
        let dir = src.join(corpus);
        if !dir.is_dir() {
            bail!("{} has no {corpus}/ directory", src.display());
        }
        walk(&dir, &mut out)?;
    }
    out.retain(|p| filter.is_none_or(|f| p.to_string_lossy().contains(f)));
    out.sort();
    Ok(out)
}

/// `examples/adt/tests/set_field` for `<src>/examples/adt/tests/set_field.compact`.
fn rel_name(src: &Path, source: &Path) -> String {
    source
        .strip_prefix(src)
        .unwrap_or(source)
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/")
}
