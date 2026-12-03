//! Stateful invariant fuzzing sessions and Rust async builder over
//! [`ContractChain`] and [`Chain`].
//!
//! Built directly on top of [`moonproof_simulator::InvariantDriver`] so Rust
//! and every polyglot binding share the exact same deterministic PRNG,
//! weighted action selection, expected-revert rollback, and delta-debugging
//! shrinking engine.
//!
//! Two entry points:
//!
//! 1. [`ChainInvariantSession`] — pull-stepper over `Arc<dyn ContractChain>`
//!    that handles all snapshot, revert, and failure-diff plumbing internally so
//!    host languages only dispatch three steps ([`HostInvariantStep::RunAction`],
//!    [`HostInvariantStep::CheckInvariant`], [`HostInvariantStep::Finished`]).
//! 2. [`ChainInvariantSuite`] — idiomatic Rust async builder returned by
//!    [`Chain::invariants`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use moonproof_simulator::{
    ActionRecord, InvariantConfig, InvariantDirective, InvariantDriver, InvariantReport,
};

use crate::chain::{Chain, ContractStateDiff, Snapshot};
use crate::contract_chain::ContractChain;
use crate::error::Result;

/// Detailed failure report from a chain invariant fuzzing campaign, carrying
/// contract-named [`ContractStateDiff`]s for the delta-debugged minimal
/// counterexample.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ChainInvariantFailure {
    /// Exact seed of the failing run.
    pub seed: u64,
    /// Zero-based index of the failing run.
    pub run_index: usize,
    /// Name of the violated invariant.
    pub invariant_name: String,
    /// Failure message returned by the violated invariant.
    pub message: String,
    /// Full sequence of actions executed in the failing run up to the failure.
    pub original_sequence: Vec<ActionRecord>,
    /// Delta-debugged minimal sequence reproducing the same invariant failure.
    pub minimal_sequence: Vec<ActionRecord>,
    /// Per-contract ledger diffs between the initial snapshot and the state
    /// produced by replaying `minimal_sequence`.
    pub state_diffs: Vec<ContractStateDiff>,
}

/// Summary report returned when a [`ChainInvariantSession`] or
/// [`ChainInvariantSuite`] completes.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ChainInvariantReport {
    /// Number of runs started before completion or first failure.
    pub runs_executed: usize,
    /// Total action steps attempted across all runs before failure.
    pub steps_executed: usize,
    /// Total action steps that reverted and were rolled back & ignored.
    pub reverts_ignored: usize,
    /// First invariant violation encountered, if any.
    pub failure: Option<ChainInvariantFailure>,
}

impl ChainInvariantReport {
    /// Returns `true` when every invariant held across all runs and steps.
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.failure.is_none()
    }

    /// Render a human-readable Foundry-style summary of the campaign and any
    /// shrunk counterexample.
    #[must_use]
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        match &self.failure {
            None => {
                let _ = write!(
                    out,
                    "PASS: {} run(s), {} step(s), {} revert(s) ignored",
                    self.runs_executed, self.steps_executed, self.reverts_ignored
                );
            }
            Some(fail) => {
                let _ = writeln!(
                    out,
                    "FAIL: invariant `{}` violated on run {} (seed=0x{:016x}): {}",
                    fail.invariant_name, fail.run_index, fail.seed, fail.message
                );
                let _ = writeln!(
                    out,
                    "  Campaign: {} run(s), {} step(s), {} revert(s) ignored",
                    self.runs_executed, self.steps_executed, self.reverts_ignored
                );
                let _ = writeln!(
                    out,
                    "  Shrunk sequence: {} -> {} step(s)",
                    fail.original_sequence.len(),
                    fail.minimal_sequence.len()
                );
                for rec in &fail.minimal_sequence {
                    let status = if rec.reverted { " [reverted]" } else { "" };
                    let _ = writeln!(
                        out,
                        "    [{}] {}({}){}",
                        rec.step_index, rec.action_name, rec.detail, status
                    );
                }
                if !fail.state_diffs.is_empty() {
                    let _ = writeln!(out, "  State diffs:");
                    for diff in &fail.state_diffs {
                        for line in diff.pretty().lines() {
                            let _ = writeln!(out, "    {line}");
                        }
                    }
                }
            }
        }
        out
    }

    fn from_driver_report(report: InvariantReport, state_diffs: Vec<ContractStateDiff>) -> Self {
        Self {
            runs_executed: report.runs_executed,
            steps_executed: report.steps_executed,
            reverts_ignored: report.reverts_ignored,
            failure: report.failure.map(|f| ChainInvariantFailure {
                seed: f.seed,
                run_index: f.run_index,
                invariant_name: f.invariant_name,
                message: f.message,
                original_sequence: f.original_sequence,
                minimal_sequence: f.minimal_sequence,
                state_diffs,
            }),
        }
    }
}

impl std::fmt::Display for ChainInvariantReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.pretty())
    }
}

/// Next step returned by [`ChainInvariantSession::next_step`].
///
/// Snapshot, revert, and failure-diff operations are executed internally by
/// [`ChainInvariantSession`], leaving callers with only three cases to handle.
#[derive(Debug, Clone)]
pub enum HostInvariantStep {
    /// Execute action `action_index` with deterministic `step_seed`, then call
    /// [`ChainInvariantSession::submit_action`].
    RunAction {
        action_index: usize,
        action_name: String,
        step_seed: u64,
        step_index: usize,
    },
    /// Check invariant `invariant_index`, then call
    /// [`ChainInvariantSession::submit_invariant`].
    CheckInvariant {
        invariant_index: usize,
        invariant_name: String,
    },
    /// Campaign finished and the chain has been restored to its initial
    /// snapshot.
    Finished(ChainInvariantReport),
}

/// Pull-stepper invariant fuzzing session over any [`ContractChain`].
///
/// Executes [`InvariantDirective::SnapshotInitial`],
/// [`InvariantDirective::RevertInitial`], [`InvariantDirective::SnapshotStep`],
/// [`InvariantDirective::RevertStep`], and
/// [`InvariantDirective::CaptureFailureDiffs`] automatically against `chain`
/// inside [`Self::next_step`].
pub struct ChainInvariantSession {
    chain: Arc<dyn ContractChain>,
    driver: Option<InvariantDriver>,
    initial_snap: Option<Snapshot>,
    step_snap: Option<Snapshot>,
    captured_diffs: Vec<ContractStateDiff>,
    finished_report: Option<ChainInvariantReport>,
}

impl std::fmt::Debug for ChainInvariantSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChainInvariantSession")
            .field("chain_kind", &self.chain.kind())
            .field("finished", &self.finished_report.is_some())
            .finish_non_exhaustive()
    }
}

impl ChainInvariantSession {
    /// Create a new [`ChainInvariantSession`] driving `chain` across the
    /// weighted `(name, weight)` actions and named invariants under `config`.
    #[must_use]
    pub fn new(
        chain: Arc<dyn ContractChain>,
        actions: Vec<(String, u32)>,
        invariant_names: Vec<String>,
        config: InvariantConfig,
    ) -> Self {
        Self {
            chain,
            driver: Some(InvariantDriver::new(actions, invariant_names, config)),
            initial_snap: None,
            step_snap: None,
            captured_diffs: Vec::new(),
            finished_report: None,
        }
    }

    /// Advance the session until the host needs to run an action, check an
    /// invariant, or read the final [`ChainInvariantReport`].
    ///
    /// # Errors
    ///
    /// Returns an error if the underlying chain does not support snapshots,
    /// reverts, or state diffs (for example, a live network chain).
    pub async fn next_step(&mut self) -> Result<HostInvariantStep> {
        if let Some(report) = &self.finished_report {
            return Ok(HostInvariantStep::Finished(report.clone()));
        }

        loop {
            let directive = self
                .driver
                .as_mut()
                .expect("driver present until finished")
                .next_directive();
            match directive {
                InvariantDirective::SnapshotInitial => {
                    self.initial_snap = Some(self.chain.snapshot().await?);
                }
                InvariantDirective::RevertInitial => {
                    if let Some(snap) = self.initial_snap {
                        self.chain.revert(snap).await?;
                    }
                }
                InvariantDirective::SnapshotStep => {
                    self.step_snap = Some(self.chain.snapshot().await?);
                }
                InvariantDirective::RevertStep => {
                    if let Some(snap) = self.step_snap.take() {
                        self.chain.revert(snap).await?;
                    }
                }
                InvariantDirective::CaptureFailureDiffs => {
                    if let Some(snap) = self.initial_snap {
                        self.captured_diffs = self.chain.diff_since(snap).await?;
                    }
                    if let Some(driver) = self.driver.as_mut() {
                        driver.submit_failure_diffs(BTreeMap::new());
                    }
                }
                InvariantDirective::RunAction {
                    action_index,
                    action_name,
                    step_seed,
                    step_index,
                } => {
                    return Ok(HostInvariantStep::RunAction {
                        action_index,
                        action_name,
                        step_seed,
                        step_index,
                    });
                }
                InvariantDirective::CheckInvariant {
                    invariant_index,
                    invariant_name,
                } => {
                    return Ok(HostInvariantStep::CheckInvariant {
                        invariant_index,
                        invariant_name,
                    });
                }
                InvariantDirective::Finished => {
                    let base = self
                        .driver
                        .take()
                        .expect("driver present on first Finished")
                        .finish();
                    let diffs = std::mem::take(&mut self.captured_diffs);
                    let report = ChainInvariantReport::from_driver_report(base, diffs);
                    self.finished_report = Some(report.clone());
                    return Ok(HostInvariantStep::Finished(report));
                }
            }
        }
    }

    /// Report the outcome of the most recent [`HostInvariantStep::RunAction`].
    pub fn submit_action(&mut self, ok: bool, detail: impl Into<String>) {
        if let Some(driver) = self.driver.as_mut() {
            driver.submit_action(ok, detail.into());
        }
    }

    /// Report the outcome of the most recent
    /// [`HostInvariantStep::CheckInvariant`].
    pub fn submit_invariant(&mut self, violation: Option<String>) {
        if let Some(driver) = self.driver.as_mut() {
            driver.submit_invariant(violation);
        }
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type ChainActionFn<'a> =
    Box<dyn Fn(&'a Chain, u64) -> BoxFuture<'a, std::result::Result<String, String>> + Send + 'a>;
type ChainInvariantFn<'a> =
    Box<dyn Fn(&'a Chain) -> BoxFuture<'a, std::result::Result<(), String>> + Send + 'a>;

/// Idiomatic Rust async builder for stateful invariant fuzzing over a
/// [`Chain`], created with [`Chain::invariants`].
pub struct ChainInvariantSuite<'a> {
    chain: &'a Chain,
    actions: Vec<(String, u32, ChainActionFn<'a>)>,
    invariants: Vec<(String, ChainInvariantFn<'a>)>,
}

impl std::fmt::Debug for ChainInvariantSuite<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let actions: Vec<&str> = self.actions.iter().map(|(n, _, _)| n.as_str()).collect();
        let invariants: Vec<&str> = self.invariants.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("ChainInvariantSuite")
            .field("actions", &actions)
            .field("invariants", &invariants)
            .finish()
    }
}

impl<'a> ChainInvariantSuite<'a> {
    pub(crate) fn new(chain: &'a Chain) -> Self {
        Self {
            chain,
            actions: Vec::new(),
            invariants: Vec::new(),
        }
    }

    /// Register a weighted async stateful action.
    ///
    /// Returning `Ok(detail)` commits the step; returning `Err(reason)` rolls
    /// back the step and counts it as an ignored expected revert.
    #[must_use]
    pub fn action<F, Fut>(mut self, name: impl Into<String>, weight: u32, f: F) -> Self
    where
        F: Fn(&'a Chain, u64) -> Fut + Send + 'a,
        Fut: Future<Output = std::result::Result<String, String>> + Send + 'a,
    {
        self.actions.push((
            name.into(),
            weight,
            Box::new(move |chain, seed| Box::pin(f(chain, seed))),
        ));
        self
    }

    /// Register an async invariant checked after every action step.
    #[must_use]
    pub fn invariant<F, Fut>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&'a Chain) -> Fut + Send + 'a,
        Fut: Future<Output = std::result::Result<(), String>> + Send + 'a,
    {
        self.invariants
            .push((name.into(), Box::new(move |chain| Box::pin(f(chain)))));
        self
    }

    /// Execute the invariant fuzzing campaign against the chain, shrinking any
    /// failing counterexample via delta-debugging and always restoring the
    /// chain to its initial snapshot before returning.
    ///
    /// # Errors
    ///
    /// Returns an error if snapshot revert or diff capture fails.
    pub async fn run(self, config: InvariantConfig) -> Result<ChainInvariantReport> {
        let action_specs = self
            .actions
            .iter()
            .map(|(name, weight, _)| (name.clone(), *weight))
            .collect();
        let invariant_names = self
            .invariants
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        let mut driver = InvariantDriver::new(action_specs, invariant_names, config);

        let mut initial_snap: Option<Snapshot> = None;
        let mut step_snap: Option<Snapshot> = None;
        let mut captured_diffs = Vec::new();

        loop {
            match driver.next_directive() {
                InvariantDirective::SnapshotInitial => {
                    initial_snap = Some(self.chain.snapshot().await);
                }
                InvariantDirective::RevertInitial => {
                    if let Some(snap) = initial_snap {
                        self.chain.revert(snap).await?;
                    }
                }
                InvariantDirective::SnapshotStep => {
                    step_snap = Some(self.chain.snapshot().await);
                }
                InvariantDirective::RevertStep => {
                    if let Some(snap) = step_snap.take() {
                        self.chain.revert(snap).await?;
                    }
                }
                InvariantDirective::RunAction {
                    action_index,
                    step_seed,
                    ..
                } => match (self.actions[action_index].2)(self.chain, step_seed).await {
                    Ok(detail) => driver.submit_action(true, detail),
                    Err(reason) => driver.submit_action(false, reason),
                },
                InvariantDirective::CheckInvariant {
                    invariant_index, ..
                } => match (self.invariants[invariant_index].1)(self.chain).await {
                    Ok(()) => driver.submit_invariant(None),
                    Err(msg) => driver.submit_invariant(Some(msg)),
                },
                InvariantDirective::CaptureFailureDiffs => {
                    if let Some(snap) = initial_snap {
                        captured_diffs = self.chain.diff_since(snap).await?;
                    }
                    driver.submit_failure_diffs(BTreeMap::new());
                }
                InvariantDirective::Finished => break,
            }
        }

        Ok(ChainInvariantReport::from_driver_report(
            driver.finish(),
            captured_diffs,
        ))
    }
}
