//! Stateful invariant fuzzer with automatic delta-debugging shrinking.
//!
//! Drives multi-contract [`SimWorld`] state machines across randomized,
//! weighted action sequences, verifies user-defined invariants after every
//! step, ignores expected action reverts, and automatically shrinks any
//! failing trace down to a minimal deterministically-reproducible
//! counterexample.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use moonproof_ledger::coin_structure::contract::ContractAddress;
use rand::rngs::StdRng;
use rand::{Rng as _, SeedableRng as _};

use crate::diff::StateDiff;
use crate::world::{diff_world_ledgers, SimWorld, WorldSnapshot};

type ActionFn = Box<dyn Fn(&mut SimWorld, u64) -> std::result::Result<String, String>>;
type InvariantFn = Box<dyn Fn(&SimWorld) -> std::result::Result<(), String>>;

struct RegisteredAction {
    name: String,
    weight: u32,
    func: ActionFn,
}

struct RegisteredInvariant {
    name: String,
    func: InvariantFn,
}

/// Configuration for [`InvariantSuite::run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvariantConfig {
    /// Number of independent randomized runs starting from the initial world
    /// snapshot.
    pub runs: usize,
    /// Maximum number of actions executed per run.
    pub depth: usize,
    /// Base RNG seed; run `i` is seeded deterministically from `seed` and `i`.
    pub seed: u64,
    /// Maximum replay attempts spent shrinking a failing sequence.
    pub max_shrink_steps: usize,
}

impl Default for InvariantConfig {
    fn default() -> Self {
        Self {
            runs: 32,
            depth: 16,
            seed: 0x5EED_0001,
            max_shrink_steps: 64,
        }
    }
}

impl InvariantConfig {
    /// Construct a default [`InvariantConfig`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the number of independent runs.
    #[must_use]
    pub const fn runs(mut self, runs: usize) -> Self {
        self.runs = runs;
        self
    }

    /// Override the number of steps per run.
    #[must_use]
    pub const fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// Override the base deterministic seed.
    #[must_use]
    pub const fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Override the maximum number of shrink replay attempts.
    #[must_use]
    pub const fn max_shrink_steps(mut self, max_shrink_steps: usize) -> Self {
        self.max_shrink_steps = max_shrink_steps;
        self
    }
}

/// One executed action recorded inside an invariant run or shrunk counterexample.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ActionRecord {
    /// Zero-based step position within its sequence.
    pub step_index: usize,
    /// Registered name of the action.
    pub action_name: String,
    /// Human-readable description returned by the action (or its revert reason).
    pub detail: String,
    /// `true` if the action returned `Err` and was rolled back.
    pub reverted: bool,
}

/// Detailed failure report produced when an invariant is violated, including
/// both the original failing trace and the delta-debugged minimal trace.
#[derive(Debug, Clone)]
pub struct InvariantFailure {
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
    /// Per-contract ledger diffs between the initial world state and the state
    /// after replaying `minimal_sequence`.
    pub state_diffs: BTreeMap<ContractAddress, StateDiff>,
}

/// Summary report returned by [`InvariantSuite::run`].
#[derive(Debug, Clone)]
pub struct InvariantReport {
    /// Number of runs started before completion or first failure.
    pub runs_executed: usize,
    /// Total action steps attempted across all runs before failure.
    pub steps_executed: usize,
    /// Total action steps that returned `Err` and were rolled back & ignored.
    pub reverts_ignored: usize,
    /// First invariant violation encountered, if any.
    pub failure: Option<InvariantFailure>,
}

impl InvariantReport {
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
                    for (addr, diff) in &fail.state_diffs {
                        let hex = moonproof_runtime::contract_address_to_hex(addr);
                        let _ = writeln!(out, "    contract {hex}:");
                        for line in diff.pretty().lines() {
                            let _ = writeln!(out, "      {line}");
                        }
                    }
                }
            }
        }
        out
    }
}

/// Stateful invariant test suite pairing weighted actions with invariants over
/// a [`SimWorld`].
#[derive(Default)]
pub struct InvariantSuite {
    actions: Vec<RegisteredAction>,
    invariants: Vec<RegisteredInvariant>,
}

impl std::fmt::Debug for InvariantSuite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let action_names: Vec<&str> = self.actions.iter().map(|a| a.name.as_str()).collect();
        let inv_names: Vec<&str> = self.invariants.iter().map(|i| i.name.as_str()).collect();
        f.debug_struct("InvariantSuite")
            .field("actions", &action_names)
            .field("invariants", &inv_names)
            .finish()
    }
}

impl InvariantSuite {
    /// Create an empty [`InvariantSuite`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a weighted stateful action.
    ///
    /// The action receives `&mut SimWorld` and a deterministic per-step `u64`
    /// seed so that any subsequence of `(action_index, step_seed)` pairs can be
    /// replayed identically during delta-debugging shrinking.
    ///
    /// Returning `Ok(detail)` commits the action; returning `Err(reason)`
    /// rolls back the step and counts it as an ignored expected revert.
    pub fn add_action<F>(&mut self, name: impl Into<String>, weight: u32, f: F)
    where
        F: Fn(&mut SimWorld, u64) -> std::result::Result<String, String> + 'static,
    {
        self.actions.push(RegisteredAction {
            name: name.into(),
            weight,
            func: Box::new(f),
        });
    }

    /// Register an invariant checked against the entire [`SimWorld`] after
    /// every action step.
    pub fn add_invariant<F>(&mut self, name: impl Into<String>, f: F)
    where
        F: Fn(&SimWorld) -> std::result::Result<(), String> + 'static,
    {
        self.invariants.push(RegisteredInvariant {
            name: name.into(),
            func: Box::new(f),
        });
    }

    /// Execute the invariant fuzzing campaign against `world`, shrinking the
    /// first failing trace via deterministic delta-debugging and always
    /// restoring `world` to its initial snapshot before returning.
    pub fn run(&self, world: &mut SimWorld, config: InvariantConfig) -> InvariantReport {
        let initial_snap = world.snapshot();
        let initial_ledgers = world.inspect_all_ledgers().unwrap_or_default();

        // Check invariants on the baseline state before running any actions.
        if let Some((inv_idx, msg)) = self.check_all_invariants(world) {
            let inv_name = self.invariants[inv_idx].name.clone();
            world.revert_to(initial_snap);
            return InvariantReport {
                runs_executed: 0,
                steps_executed: 0,
                reverts_ignored: 0,
                failure: Some(InvariantFailure {
                    seed: config.seed,
                    run_index: 0,
                    invariant_name: inv_name,
                    message: msg,
                    original_sequence: Vec::new(),
                    minimal_sequence: Vec::new(),
                    state_diffs: BTreeMap::new(),
                }),
            };
        }

        if self.actions.is_empty() {
            world.revert_to(initial_snap);
            return InvariantReport {
                runs_executed: config.runs,
                steps_executed: 0,
                reverts_ignored: 0,
                failure: None,
            };
        }

        let total_weight: u64 = self.actions.iter().map(|a| u64::from(a.weight)).sum();
        let mut runs_executed = 0usize;
        let mut steps_executed = 0usize;
        let mut reverts_ignored = 0usize;

        for run_index in 0..config.runs {
            runs_executed += 1;
            let run_seed = config.seed.wrapping_add(run_index as u64);
            let mut rng = StdRng::seed_from_u64(run_seed);
            world.revert_to(initial_snap.clone());

            let mut executed_steps: Vec<(usize, u64)> = Vec::with_capacity(config.depth);
            let mut records: Vec<ActionRecord> = Vec::with_capacity(config.depth);

            for step_index in 0..config.depth {
                let action_idx = self.pick_action(&mut rng, total_weight);
                let step_seed: u64 = rng.gen();
                let record = self.execute_step(world, action_idx, step_seed, step_index);
                if record.reverted {
                    reverts_ignored += 1;
                }
                steps_executed += 1;
                executed_steps.push((action_idx, step_seed));
                records.push(record);

                if let Some((inv_idx, fail_msg)) = self.check_all_invariants(world) {
                    let (minimal_sequence, final_msg, state_diffs) = self.shrink_failure(
                        world,
                        &initial_snap,
                        &initial_ledgers,
                        inv_idx,
                        &executed_steps,
                        &records,
                        fail_msg,
                        config.max_shrink_steps,
                    );
                    world.revert_to(initial_snap);
                    return InvariantReport {
                        runs_executed,
                        steps_executed,
                        reverts_ignored,
                        failure: Some(InvariantFailure {
                            seed: run_seed,
                            run_index,
                            invariant_name: self.invariants[inv_idx].name.clone(),
                            message: final_msg,
                            original_sequence: records,
                            minimal_sequence,
                            state_diffs,
                        }),
                    };
                }
            }
        }

        world.revert_to(initial_snap);
        InvariantReport {
            runs_executed,
            steps_executed,
            reverts_ignored,
            failure: None,
        }
    }

    fn pick_action(&self, rng: &mut StdRng, total_weight: u64) -> usize {
        if total_weight == 0 {
            return rng.gen_range(0..self.actions.len());
        }
        let mut roll = rng.gen_range(0..total_weight);
        for (idx, action) in self.actions.iter().enumerate() {
            let w = u64::from(action.weight);
            if roll < w {
                return idx;
            }
            roll -= w;
        }
        self.actions.len() - 1
    }

    fn execute_step(
        &self,
        world: &mut SimWorld,
        action_idx: usize,
        step_seed: u64,
        step_index: usize,
    ) -> ActionRecord {
        let action = &self.actions[action_idx];
        let pre_step = world.snapshot();
        match (action.func)(world, step_seed) {
            Ok(detail) => ActionRecord {
                step_index,
                action_name: action.name.clone(),
                detail,
                reverted: false,
            },
            Err(reason) => {
                world.revert_to(pre_step);
                ActionRecord {
                    step_index,
                    action_name: action.name.clone(),
                    detail: reason,
                    reverted: true,
                }
            }
        }
    }

    fn check_all_invariants(&self, world: &SimWorld) -> Option<(usize, String)> {
        for (idx, inv) in self.invariants.iter().enumerate() {
            if let Err(msg) = (inv.func)(world) {
                return Some((idx, msg));
            }
        }
        None
    }

    fn replay_for_invariant(
        &self,
        world: &mut SimWorld,
        initial_snap: &WorldSnapshot,
        steps: &[(usize, u64)],
        target_inv_idx: usize,
    ) -> Option<(Vec<ActionRecord>, String)> {
        world.revert_to(initial_snap.clone());
        let mut records = Vec::with_capacity(steps.len());
        for (idx, &(action_idx, step_seed)) in steps.iter().enumerate() {
            records.push(self.execute_step(world, action_idx, step_seed, idx));
        }
        match (self.invariants[target_inv_idx].func)(world) {
            Ok(()) => None,
            Err(msg) => Some((records, msg)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shrink_failure(
        &self,
        world: &mut SimWorld,
        initial_snap: &WorldSnapshot,
        initial_ledgers: &BTreeMap<
            ContractAddress,
            BTreeMap<String, crate::ledger_inspect::LedgerValue>,
        >,
        target_inv_idx: usize,
        original_steps: &[(usize, u64)],
        original_records: &[ActionRecord],
        initial_msg: String,
        max_shrink_steps: usize,
    ) -> (
        Vec<ActionRecord>,
        String,
        BTreeMap<ContractAddress, StateDiff>,
    ) {
        let mut best_steps = original_steps.to_vec();
        let mut best_records = original_records.to_vec();
        let mut best_msg = initial_msg;
        let mut budget = max_shrink_steps;

        // Fast-path: strip all reverted no-op steps in one attempt.
        if budget > 0 && best_records.iter().any(|r| r.reverted) {
            let non_reverted: Vec<(usize, u64)> = best_steps
                .iter()
                .zip(best_records.iter())
                .filter(|(_, rec)| !rec.reverted)
                .map(|(step, _)| *step)
                .collect();
            if non_reverted.len() < best_steps.len() {
                budget -= 1;
                if let Some((recs, msg)) =
                    self.replay_for_invariant(world, initial_snap, &non_reverted, target_inv_idx)
                {
                    best_steps = non_reverted;
                    best_records = recs;
                    best_msg = msg;
                }
            }
        }

        // Pass 1: Binary chunk removal (delta debugging).
        let mut chunk_size = best_steps.len() / 2;
        while chunk_size >= 1 && budget > 0 && best_steps.len() > 1 {
            let mut removed_any = false;
            let mut start = 0usize;
            while start < best_steps.len() && budget > 0 && best_steps.len() > 1 {
                let end = (start + chunk_size).min(best_steps.len());
                let mut candidate = Vec::with_capacity(best_steps.len() - (end - start));
                candidate.extend_from_slice(&best_steps[..start]);
                candidate.extend_from_slice(&best_steps[end..]);
                if candidate.is_empty() {
                    start = end;
                    continue;
                }
                budget -= 1;
                if let Some((recs, msg)) =
                    self.replay_for_invariant(world, initial_snap, &candidate, target_inv_idx)
                {
                    best_steps = candidate;
                    best_records = recs;
                    best_msg = msg;
                    removed_any = true;
                    if chunk_size > best_steps.len() / 2 {
                        chunk_size = (best_steps.len() / 2).max(1);
                    }
                } else {
                    start = end;
                }
            }
            if !removed_any {
                chunk_size /= 2;
            }
        }

        // Pass 2: 1-by-1 removal sweep for minimality within remaining budget.
        while budget > 0 && best_steps.len() > 1 {
            let mut removed_in_sweep = false;
            let mut idx = best_steps.len();
            while idx > 0 && budget > 0 && best_steps.len() > 1 {
                idx -= 1;
                let mut candidate = Vec::with_capacity(best_steps.len() - 1);
                candidate.extend_from_slice(&best_steps[..idx]);
                candidate.extend_from_slice(&best_steps[idx + 1..]);
                budget -= 1;
                if let Some((recs, msg)) =
                    self.replay_for_invariant(world, initial_snap, &candidate, target_inv_idx)
                {
                    best_steps = candidate;
                    best_records = recs;
                    best_msg = msg;
                    removed_in_sweep = true;
                }
            }
            if !removed_in_sweep {
                break;
            }
        }

        // Replay the final minimal sequence once to capture exact state diffs.
        let _ = self.replay_for_invariant(world, initial_snap, &best_steps, target_inv_idx);
        let final_ledgers = world.inspect_all_ledgers().unwrap_or_default();
        let state_diffs = diff_world_ledgers(initial_ledgers, &final_ledgers);

        (best_records, best_msg, state_diffs)
    }
}
