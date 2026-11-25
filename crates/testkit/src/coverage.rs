//! Which circuits of which contracts a run called, and how the calls ended.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::Serialize;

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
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
        let mut contracts = self.contracts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let circuits = contracts.entry(artifact.name().to_owned()).or_default();
        for circuit in artifact.circuits().iter().filter(|c| c.exported) {
            circuits.entry(circuit.name.clone()).or_default();
        }
    }

    /// Count one call of `contract.circuit`.
    pub fn record(&self, contract: &str, circuit: &str, outcome: Outcome) {
        let mut contracts = self.contracts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
    pub fn report(&self) -> BTreeMap<String, BTreeMap<String, CircuitCoverage>> {
        self.contracts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
