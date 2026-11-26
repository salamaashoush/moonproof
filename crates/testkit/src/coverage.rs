//! Which circuits of which contracts a run called, and how the calls ended.

use std::collections::BTreeMap;
use std::sync::Mutex;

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

/// The calls a run made, by contract and exported circuit. Shared by
/// every chain of a run, each worker's included; a contract's circuits
/// are all listed from its first deploy, called or not.
#[derive(Debug, Default)]
pub struct Coverage {
    contracts: Mutex<BTreeMap<String, BTreeMap<String, CircuitCoverage>>>,
}

impl Coverage {
    /// List `artifact`'s exported circuits, none called yet.
    pub fn deployed(&self, artifact: &Artifact) {
        let mut contracts = self
            .contracts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let circuits = contracts.entry(artifact.name().to_owned()).or_default();
        for circuit in artifact.circuits().iter().filter(|c| c.exported) {
            circuits.entry(circuit.name.clone()).or_default();
        }
    }

    /// Count one call of `contract.circuit`.
    pub fn record(&self, contract: &str, circuit: &str, outcome: Outcome) {
        let mut contracts = self
            .contracts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counts = contracts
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

    /// The counts so far, by contract and circuit.
    #[must_use]
    pub fn report(&self) -> Report {
        self.contracts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Add `report`'s counts to these: how the workers of one run, each a
    /// process with its own coverage, add up.
    pub fn merge(&self, report: &Report) {
        let mut contracts = self
            .contracts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (contract, circuits) in report {
            let into = contracts.entry(contract.clone()).or_default();
            for (circuit, counts) in circuits {
                let total = into.entry(circuit.clone()).or_default();
                total.succeeded += counts.succeeded;
                total.reverted += counts.reverted;
                total.failed += counts.failed;
            }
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
        let body = serde_json::to_vec(&self.report()).map_err(std::io::Error::other)?;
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
                let report: Report = serde_json::from_slice(&std::fs::read(&path)?)
                    .map_err(std::io::Error::other)?;
                merged.merge(&report);
            }
        }
        Ok(merged)
    }

    /// The report as a person reads it: each contract's circuits called,
    /// and how many of all.
    #[must_use]
    pub fn summary(&self) -> String {
        use std::fmt::Write as _;
        let report = self.report();
        let mut out = String::from("Circuit coverage\n");
        let (mut called, mut total) = (0usize, 0usize);
        for (contract, circuits) in &report {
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
}
