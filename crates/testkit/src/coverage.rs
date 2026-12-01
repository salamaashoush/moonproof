//! Circuit and deep IR execution coverage across a test run.
//!
//! Tracks both call outcomes per exported circuit (`succeeded` / `reverted` /
//! `failed`) and, when IR instrumentation is active, fine-grained IR site
//! hits: internal helper circuits, `if` branch arms (`then` / `else`),
//! `assert` pass & revert outcomes, ledger ADT operations, and event `emit`s.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

use moonproof_runtime::{IrCoverageMap, IrCoverageSnapshot, IrCoverageTotals};
use serde::{Deserialize, Serialize};

use crate::artifact::Artifact;

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    /// An `assert` did not hold.
    Reverted,
    /// Anything else: an overspend, a missing callee, an executor error.
    Failed,
}

/// One circuit's calls, by how they ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitCoverage {
    pub succeeded: u64,
    pub reverted: u64,
    pub failed: u64,
}

impl CircuitCoverage {
    /// Whether any call reached the circuit.
    #[must_use]
    pub fn called(&self) -> bool {
        self.succeeded + self.reverted + self.failed > 0
    }
}

/// Calls by contract and circuit.
pub type Report = BTreeMap<String, BTreeMap<String, CircuitCoverage>>;

/// Full multi-process coverage payload written to disk by [`Coverage::write_to`].
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct CoverageFile {
    pub contracts: Report,
    #[serde(default)]
    pub ir: BTreeMap<String, IrCoverageSnapshot>,
}

/// Backward-compatible reader accepting both the deep [`CoverageFile`] format
/// and the legacy plain [`Report`] JSON object.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCoverage {
    Full(CoverageFile),
    Legacy(Report),
}

#[derive(Debug, Default)]
struct CoverageState {
    contracts: Report,
    ir: BTreeMap<String, IrCoverageSnapshot>,
}

/// The calls and IR site hits a run made, by contract. Shared by every chain
/// of a run, each worker's included; a contract's circuits and IR sites are
/// all listed from its first deploy, called or not.
#[derive(Debug, Default)]
pub struct Coverage {
    state: Mutex<CoverageState>,
}

impl Coverage {
    /// List `artifact`'s exported circuits and deep IR sites, none called yet.
    pub fn deployed(&self, artifact: &Artifact) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let circuits = guard
            .contracts
            .entry(artifact.name().to_owned())
            .or_default();
        for circuit in artifact.circuits().iter().filter(|c| c.exported) {
            circuits.entry(circuit.name.clone()).or_default();
        }
        guard
            .ir
            .entry(artifact.name().to_owned())
            .or_insert_with(|| IrCoverageMap::build(artifact.ir()).empty_snapshot());
    }

    /// Count one call of `contract.circuit`.
    pub fn record(&self, contract: &str, circuit: &str, outcome: Outcome) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counts = guard
            .contracts
            .entry(contract.to_owned())
            .or_default()
            .entry(circuit.to_owned())
            .or_default();
        match outcome {
            Outcome::Succeeded => counts.succeeded += 1,
            Outcome::Reverted => counts.reverted += 1,
            Outcome::Failed => counts.failed += 1,
        }
    }

    /// Merge a single call's deep IR coverage snapshot into `contract`.
    pub fn record_ir(&self, contract: &str, snapshot: &IrCoverageSnapshot) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .ir
            .entry(contract.to_owned())
            .and_modify(|existing| existing.merge(snapshot))
            .or_insert_with(|| snapshot.clone());
    }

    /// The call counts so far, by contract and circuit.
    #[must_use]
    pub fn report(&self) -> Report {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contracts
            .clone()
    }

    /// The deep IR coverage snapshots so far, by contract.
    #[must_use]
    pub fn ir_report(&self) -> BTreeMap<String, IrCoverageSnapshot> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ir
            .clone()
    }

    /// Rolled-up deep IR totals across all contracts.
    #[must_use]
    pub fn totals(&self) -> IrCoverageTotals {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut totals = IrCoverageTotals::default();
        for snap in guard.ir.values() {
            totals.add(snap.totals());
        }
        totals
    }

    /// Percentage of exported circuits exercised at least once (`0.0..=100.0`).
    /// Returns `100.0` when there are no contracts or circuits.
    #[must_use]
    pub fn circuit_pct(&self) -> f64 {
        let report = self.report();
        let (mut hit, mut total) = (0usize, 0usize);
        for circuits in report.values() {
            hit += circuits.values().filter(|c| c.called()).count();
            total += circuits.len();
        }
        pct(hit, total)
    }

    /// Percentage of IR branch arms (`then` and `else`) exercised (`0.0..=100.0`).
    /// Returns `100.0` when there are no branches.
    #[must_use]
    pub fn branch_pct(&self) -> f64 {
        let t = self.totals();
        pct(t.branch_arms_hit, t.branch_arms_total)
    }

    /// Add `report`'s call counts to these: how the workers of one run, each a
    /// process with its own coverage, add up.
    pub fn merge(&self, report: &Report) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        merge_reports(&mut guard.contracts, report);
    }

    /// Merge a full [`CoverageFile`] (call counts + deep IR snapshots).
    pub fn merge_file(&self, file: &CoverageFile) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        merge_reports(&mut guard.contracts, &file.contracts);
        for (contract, snap) in &file.ir {
            guard
                .ir
                .entry(contract.clone())
                .and_modify(|existing| existing.merge(snap))
                .or_insert_with(|| snap.clone());
        }
    }

    /// Snapshot both call counts and deep IR counters as a serializable
    /// [`CoverageFile`].
    #[must_use]
    pub fn snapshot(&self) -> CoverageFile {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        CoverageFile {
            contracts: guard.contracts.clone(),
            ir: guard.ir.clone(),
        }
    }

    /// Write the counts into `dir` as one JSON file per process, for the
    /// run to merge.
    ///
    /// # Errors
    ///
    /// When `dir` cannot be written.
    pub fn write_to(&self, dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let body = serde_json::to_vec(&self.snapshot()).map_err(std::io::Error::other)?;
        std::fs::write(
            dir.join(format!("coverage-{}.json", std::process::id())),
            body,
        )
    }

    /// Every count the processes of a run wrote into `dir`.
    ///
    /// # Errors
    ///
    /// When `dir` or a file in it cannot be read or parsed.
    pub fn read_from(dir: &std::path::Path) -> std::io::Result<Self> {
        let merged = Self::default();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let bytes = std::fs::read(&path)?;
                let stored: StoredCoverage =
                    serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
                match stored {
                    StoredCoverage::Full(file) => merged.merge_file(&file),
                    StoredCoverage::Legacy(report) => merged.merge(&report),
                }
            }
        }
        Ok(merged)
    }

    /// Render the full coverage report as a structured JSON value.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let snap = self.snapshot();
        let totals = self.totals();
        serde_json::json!({
            "summary": {
                "circuit_pct": self.circuit_pct(),
                "branch_pct": self.branch_pct(),
                "totals": totals,
            },
            "contracts": snap.contracts,
            "ir": snap.ir,
        })
    }

    /// Render the deep IR coverage report in standard LCOV (`lcov.info`) format
    /// compatible with Codecov, Coveralls, and `genhtml`.
    #[must_use]
    pub fn to_lcov(&self) -> String {
        let snap = self.snapshot();
        let mut out = String::new();
        for (contract, ir_snap) in &snap.ir {
            write_contract_lcov(&mut out, contract, ir_snap);
        }
        // Contracts with only call-level coverage (no IR snapshot).
        for (contract, circuits) in &snap.contracts {
            if snap.ir.contains_key(contract) {
                continue;
            }
            write_legacy_lcov(&mut out, contract, circuits);
        }
        out
    }

    /// The report as a person reads it: rich deep IR table when IR snapshots
    /// are present, falling back to call-only circuit counts otherwise.
    #[must_use]
    pub fn summary(&self) -> String {
        let snap = self.snapshot();
        if snap.ir.is_empty() {
            return format_legacy_summary(&snap.contracts);
        }
        format_deep_summary(&snap)
    }
}

fn merge_reports(dst: &mut Report, src: &Report) {
    for (contract, circuits) in src {
        let into = dst.entry(contract.clone()).or_default();
        for (circuit, counts) in circuits {
            let total = into.entry(circuit.clone()).or_default();
            total.succeeded += counts.succeeded;
            total.reverted += counts.reverted;
            total.failed += counts.failed;
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn pct(hit: usize, total: usize) -> f64 {
    if total == 0 {
        100.0
    } else {
        (hit as f64 / total as f64) * 100.0
    }
}

fn fmt_ratio(hit: usize, total: usize) -> String {
    if total == 0 {
        "n/a".to_owned()
    } else {
        format!("{hit}/{total} ({:.0}%)", pct(hit, total))
    }
}

fn format_legacy_summary(report: &Report) -> String {
    let mut out = String::from("Circuit coverage\n");
    let (mut called, mut total) = (0usize, 0usize);
    for (contract, circuits) in report {
        let hit = circuits.values().filter(|c| c.called()).count();
        called += hit;
        total += circuits.len();
        let _ = writeln!(out, "  {contract}: {hit}/{} circuits", circuits.len());
        for (circuit, counts) in circuits {
            let mark = if counts.called() { "+" } else { "-" };
            let _ = writeln!(
                out,
                "    {mark} {circuit}: {} ok, {} reverted, {} failed",
                counts.succeeded, counts.reverted, counts.failed
            );
        }
    }
    let _ = writeln!(out, "  {called}/{total} circuits called");
    out
}

fn format_deep_summary(snap: &CoverageFile) -> String {
    let mut out = String::from("IR coverage\n");
    let _ = writeln!(
        out,
        "  {:<22} {:<16} {:<16} {:<18} {:<14} {:<10}",
        "Contract", "Circuits", "Branches", "Asserts (ok/rev)", "Ledger Ops", "Emits"
    );
    let _ = writeln!(out, "  {}", "-".repeat(98));

    let mut grand = IrCoverageTotals::default();
    let mut uncovered_circuits = Vec::new();
    let mut untested_reverts = Vec::new();

    for (contract, ir_snap) in &snap.ir {
        let t = ir_snap.totals();
        grand.add(t);
        let asserts_col = if t.asserts_total == 0 {
            "n/a".to_owned()
        } else {
            format!(
                "{}/{} of {}",
                t.asserts_passed, t.asserts_reverted, t.asserts_total
            )
        };
        let _ = writeln!(
            out,
            "  {:<22} {:<16} {:<16} {:<18} {:<14} {:<10}",
            contract,
            fmt_ratio(t.exported_circuits_hit, t.exported_circuits_total),
            fmt_ratio(t.branch_arms_hit, t.branch_arms_total),
            asserts_col,
            fmt_ratio(t.ledger_ops_hit, t.ledger_ops_total),
            fmt_ratio(t.emits_hit, t.emits_total),
        );
        for circuit in &ir_snap.circuits {
            if circuit.exported && circuit.calls == 0 {
                uncovered_circuits.push(format!("{contract}.{}", circuit.name));
            }
            for assert in &circuit.asserts {
                if assert.fail_hits == 0 {
                    untested_reverts.push(format!(
                        "{contract}.{}: \"{}\"",
                        circuit.name, assert.message
                    ));
                }
            }
        }
    }

    let _ = writeln!(out, "  {}", "-".repeat(98));
    let total_asserts = if grand.asserts_total == 0 {
        "n/a".to_owned()
    } else {
        format!(
            "{}/{} of {}",
            grand.asserts_passed, grand.asserts_reverted, grand.asserts_total
        )
    };
    let _ = writeln!(
        out,
        "  {:<22} {:<16} {:<16} {:<18} {:<14} {:<10}",
        "Total",
        fmt_ratio(grand.exported_circuits_hit, grand.exported_circuits_total),
        fmt_ratio(grand.branch_arms_hit, grand.branch_arms_total),
        total_asserts,
        fmt_ratio(grand.ledger_ops_hit, grand.ledger_ops_total),
        fmt_ratio(grand.emits_hit, grand.emits_total),
    );
    if grand.internal_circuits_total > 0 {
        let _ = writeln!(
            out,
            "  Internal helpers: {}",
            fmt_ratio(grand.internal_circuits_hit, grand.internal_circuits_total)
        );
    }
    if !uncovered_circuits.is_empty() {
        let _ = writeln!(
            out,
            "  Uncovered circuits: {}",
            uncovered_circuits.join(", ")
        );
    }
    if !untested_reverts.is_empty() {
        let shown = untested_reverts.len().min(8);
        let _ = writeln!(
            out,
            "  Untested assert reverts ({}):",
            untested_reverts.len()
        );
        for item in &untested_reverts[..shown] {
            let _ = writeln!(out, "    - {item}");
        }
        if untested_reverts.len() > shown {
            let _ = writeln!(out, "    ... and {} more", untested_reverts.len() - shown);
        }
    }
    out
}

fn write_contract_lcov(out: &mut String, contract: &str, snap: &IrCoverageSnapshot) {
    let _ = writeln!(out, "TN:{contract}");
    let _ = writeln!(out, "SF:{contract}.compact");
    let mut line: usize = 1;
    let (mut fn_found, mut fn_hit) = (0usize, 0usize);
    let (mut br_found, mut br_hit) = (0usize, 0usize);
    let (mut ln_found, mut ln_hit) = (0usize, 0usize);

    for circuit in &snap.circuits {
        let fn_name = if let Some(uniq) = circuit.internal_uniq {
            if circuit.exported {
                circuit.name.clone()
            } else {
                format!("{}#{uniq}", circuit.name)
            }
        } else {
            circuit.name.clone()
        };
        let _ = writeln!(out, "FN:{line},{fn_name}");
        let _ = writeln!(out, "FNDA:{},{fn_name}", circuit.calls);
        fn_found += 1;
        if circuit.calls > 0 {
            fn_hit += 1;
        }
        line += 1;

        for (b_idx, branch) in circuit.branches.iter().enumerate() {
            let _ = writeln!(out, "BRDA:{line},{b_idx},0,{}", branch.then_hits);
            let _ = writeln!(out, "BRDA:{line},{b_idx},1,{}", branch.else_hits);
            br_found += 2;
            if branch.then_hits > 0 {
                br_hit += 1;
            }
            if branch.else_hits > 0 {
                br_hit += 1;
            }
            line += 1;
        }
        for assert in &circuit.asserts {
            let hits = assert.pass_hits + assert.fail_hits;
            let _ = writeln!(out, "DA:{line},{hits}");
            ln_found += 1;
            if hits > 0 {
                ln_hit += 1;
            }
            line += 1;
        }
        for op in &circuit.ledger_ops {
            let _ = writeln!(out, "DA:{line},{}", op.hits);
            ln_found += 1;
            if op.hits > 0 {
                ln_hit += 1;
            }
            line += 1;
        }
        for ev in &circuit.emits {
            let _ = writeln!(out, "DA:{line},{}", ev.hits);
            ln_found += 1;
            if ev.hits > 0 {
                ln_hit += 1;
            }
            line += 1;
        }
    }

    let _ = writeln!(out, "FNF:{fn_found}");
    let _ = writeln!(out, "FNH:{fn_hit}");
    let _ = writeln!(out, "BRF:{br_found}");
    let _ = writeln!(out, "BRH:{br_hit}");
    let _ = writeln!(out, "LF:{ln_found}");
    let _ = writeln!(out, "LH:{ln_hit}");
    let _ = writeln!(out, "end_of_record");
}

fn write_legacy_lcov(
    out: &mut String,
    contract: &str,
    circuits: &BTreeMap<String, CircuitCoverage>,
) {
    let _ = writeln!(out, "TN:{contract}");
    let _ = writeln!(out, "SF:{contract}.compact");
    let (mut fn_found, mut fn_hit) = (0usize, 0usize);
    for (idx, (name, counts)) in circuits.iter().enumerate() {
        let line = idx + 1;
        let hits = counts.succeeded + counts.reverted + counts.failed;
        let _ = writeln!(out, "FN:{line},{name}");
        let _ = writeln!(out, "FNDA:{hits},{name}");
        fn_found += 1;
        if hits > 0 {
            fn_hit += 1;
        }
    }
    let _ = writeln!(out, "FNF:{fn_found}");
    let _ = writeln!(out, "FNH:{fn_hit}");
    let _ = writeln!(out, "end_of_record");
}
