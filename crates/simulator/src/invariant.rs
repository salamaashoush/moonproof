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

/// Pull-stepper directive emitted by [`InvariantDriver::next_directive`].
///
/// Decouples deterministic PRNG scheduling, weighted action selection, expected
/// revert rollback, and delta-debugging shrinking from the underlying chain or
/// simulator runtime so Rust and polyglot hosts execute the exact same engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvariantDirective {
    /// Capture the baseline state snapshot before any actions execute.
    SnapshotInitial,
    /// Restore the baseline state captured on [`Self::SnapshotInitial`].
    RevertInitial,
    /// Capture a pre-step snapshot before executing the next action.
    SnapshotStep,
    /// Restore the pre-step snapshot after an action returned an expected
    /// revert.
    RevertStep,
    /// Execute the action at `action_index` using deterministic `step_seed`,
    /// then report the result with [`InvariantDriver::submit_action`].
    RunAction {
        action_index: usize,
        action_name: String,
        step_seed: u64,
        step_index: usize,
    },
    /// Evaluate the invariant at `invariant_index`, then report `None` (passed)
    /// or `Some(message)` (violated) with [`InvariantDriver::submit_invariant`].
    CheckInvariant {
        invariant_index: usize,
        invariant_name: String,
    },
    /// Compute per-contract ledger state diffs between the initial snapshot and
    /// the state produced by replaying the minimal counterexample, then report
    /// them with [`InvariantDriver::submit_failure_diffs`].
    CaptureFailureDiffs,
    /// Campaign is complete and state has been reverted to the initial
    /// snapshot; call [`InvariantDriver::finish`] to obtain the
    /// [`InvariantReport`].
    Finished,
}

#[derive(Debug)]
struct ShrinkState {
    run_index: usize,
    run_seed: u64,
    target_inv_idx: usize,
    original_records: Vec<ActionRecord>,
    best_steps: Vec<(usize, u64)>,
    best_records: Vec<ActionRecord>,
    best_msg: String,
    budget: usize,
    stage: ShrinkStage,
}

#[derive(Debug)]
enum ShrinkStage {
    StripReverts,
    StripRevertsApplied,
    BinaryChunk {
        chunk_size: usize,
        start: usize,
        removed_any: bool,
    },
    BinaryChunkApplied {
        chunk_size: usize,
        start: usize,
        end: usize,
        removed_any: bool,
    },
    OneByOne {
        idx: usize,
        removed_in_sweep: bool,
    },
    OneByOneApplied {
        idx: usize,
        removed_in_sweep: bool,
    },
    FinalReplay,
}

#[derive(Debug)]
struct ReplayState {
    steps: Vec<(usize, u64)>,
    cursor: usize,
    records: Vec<ActionRecord>,
    step_phase: ReplayStepPhase,
    for_final_diffs: bool,
}

impl ReplayState {
    fn new(steps: Vec<(usize, u64)>, for_final_diffs: bool) -> Self {
        let cap = steps.len();
        Self {
            steps,
            cursor: 0,
            records: Vec::with_capacity(cap),
            step_phase: ReplayStepPhase::InitialRevert,
            for_final_diffs,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplayStepPhase {
    InitialRevert,
    StepSnapshot,
    Action,
    StepRevert,
    InvariantCheck,
}

#[derive(Debug)]
struct RunState {
    run_index: usize,
    run_seed: u64,
    rng: StdRng,
    step_index: usize,
    executed_steps: Vec<(usize, u64)>,
    records: Vec<ActionRecord>,
}

#[derive(Debug)]
enum DriverPhase {
    Init,
    BaselineCheck {
        inv_idx: usize,
    },
    StartRun {
        run_index: usize,
    },
    FuzzStepSnapshot(Box<RunState>),
    FuzzStepAction {
        run: Box<RunState>,
        action_index: usize,
        step_seed: u64,
    },
    FuzzStepRevert(Box<RunState>),
    FuzzCheckInvariant {
        run: Box<RunState>,
        inv_idx: usize,
    },
    ShrinkPlan(Box<ShrinkState>),
    ShrinkReplay(Box<ShrinkState>, ReplayState),
    CaptureDiffs(Box<ShrinkState>),
    FinalRevert,
    Done,
}

/// Chain-agnostic pull-stepper state machine for stateful invariant fuzzing and
/// deterministic delta-debugging shrinking.
///
/// Drive it in a loop calling [`Self::next_directive`], executing snapshot /
/// revert / action / invariant operations against any target chain or
/// simulator, and reporting outcomes back via [`Self::submit_action`],
/// [`Self::submit_invariant`], and [`Self::submit_failure_diffs`].
#[derive(Debug)]
pub struct InvariantDriver {
    actions: Vec<(String, u32)>,
    total_weight: u64,
    invariants: Vec<String>,
    config: InvariantConfig,
    phase: DriverPhase,
    runs_executed: usize,
    steps_executed: usize,
    reverts_ignored: usize,
    failure: Option<InvariantFailure>,
}

impl InvariantDriver {
    /// Create a new [`InvariantDriver`] for the given weighted `(name, weight)`
    /// actions, invariant names, and fuzzing configuration.
    #[must_use]
    pub fn new(
        actions: Vec<(String, u32)>,
        invariant_names: Vec<String>,
        config: InvariantConfig,
    ) -> Self {
        let total_weight: u64 = actions.iter().map(|(_, w)| u64::from(*w)).sum();
        Self {
            actions,
            total_weight,
            invariants: invariant_names,
            config,
            phase: DriverPhase::Init,
            runs_executed: 0,
            steps_executed: 0,
            reverts_ignored: 0,
            failure: None,
        }
    }

    /// Advance the state machine and return the next [`InvariantDirective`] for
    /// the host to execute.
    #[allow(clippy::too_many_lines)]
    pub fn next_directive(&mut self) -> InvariantDirective {
        loop {
            let phase = std::mem::replace(&mut self.phase, DriverPhase::Done);
            match phase {
                DriverPhase::Init => {
                    self.phase = DriverPhase::BaselineCheck { inv_idx: 0 };
                    return InvariantDirective::SnapshotInitial;
                }
                DriverPhase::BaselineCheck { inv_idx } => {
                    if inv_idx < self.invariants.len() {
                        let invariant_name = self.invariants[inv_idx].clone();
                        self.phase = DriverPhase::BaselineCheck { inv_idx };
                        return InvariantDirective::CheckInvariant {
                            invariant_index: inv_idx,
                            invariant_name,
                        };
                    }
                    if self.actions.is_empty() {
                        self.runs_executed = self.config.runs;
                        self.phase = DriverPhase::FinalRevert;
                    } else {
                        self.phase = DriverPhase::StartRun { run_index: 0 };
                    }
                }
                DriverPhase::StartRun { run_index } => {
                    if run_index >= self.config.runs {
                        self.phase = DriverPhase::FinalRevert;
                        continue;
                    }
                    self.runs_executed += 1;
                    let run_seed = self.config.seed.wrapping_add(run_index as u64);
                    if self.config.depth == 0 {
                        self.phase = DriverPhase::StartRun {
                            run_index: run_index + 1,
                        };
                    } else {
                        let run = Box::new(RunState {
                            run_index,
                            run_seed,
                            rng: StdRng::seed_from_u64(run_seed),
                            step_index: 0,
                            executed_steps: Vec::with_capacity(self.config.depth),
                            records: Vec::with_capacity(self.config.depth),
                        });
                        self.phase = DriverPhase::FuzzStepSnapshot(run);
                    }
                    return InvariantDirective::RevertInitial;
                }
                DriverPhase::FuzzStepSnapshot(mut run) => {
                    let action_index = pick_action(&self.actions, &mut run.rng, self.total_weight);
                    let step_seed: u64 = run.rng.gen();
                    self.phase = DriverPhase::FuzzStepAction {
                        run,
                        action_index,
                        step_seed,
                    };
                    return InvariantDirective::SnapshotStep;
                }
                DriverPhase::FuzzStepAction {
                    run,
                    action_index,
                    step_seed,
                } => {
                    let step_index = run.step_index;
                    let action_name = self.actions[action_index].0.clone();
                    self.phase = DriverPhase::FuzzStepAction {
                        run,
                        action_index,
                        step_seed,
                    };
                    return InvariantDirective::RunAction {
                        action_index,
                        action_name,
                        step_seed,
                        step_index,
                    };
                }
                DriverPhase::FuzzStepRevert(run) => {
                    self.phase = DriverPhase::FuzzCheckInvariant { run, inv_idx: 0 };
                    return InvariantDirective::RevertStep;
                }
                DriverPhase::FuzzCheckInvariant { mut run, inv_idx } => {
                    if inv_idx < self.invariants.len() {
                        let invariant_name = self.invariants[inv_idx].clone();
                        self.phase = DriverPhase::FuzzCheckInvariant { run, inv_idx };
                        return InvariantDirective::CheckInvariant {
                            invariant_index: inv_idx,
                            invariant_name,
                        };
                    }
                    if run.step_index + 1 < self.config.depth {
                        run.step_index += 1;
                        self.phase = DriverPhase::FuzzStepSnapshot(run);
                    } else {
                        self.phase = DriverPhase::StartRun {
                            run_index: run.run_index + 1,
                        };
                    }
                }
                DriverPhase::ShrinkPlan(state) => {
                    self.phase = plan_next_shrink(state);
                }
                DriverPhase::ShrinkReplay(state, replay) => {
                    let (next_phase, directive) = self.step_shrink_replay(state, replay);
                    self.phase = next_phase;
                    return directive;
                }
                DriverPhase::CaptureDiffs(state) => {
                    self.phase = DriverPhase::CaptureDiffs(state);
                    return InvariantDirective::CaptureFailureDiffs;
                }
                DriverPhase::FinalRevert => {
                    self.phase = DriverPhase::Done;
                    return InvariantDirective::RevertInitial;
                }
                DriverPhase::Done => {
                    self.phase = DriverPhase::Done;
                    return InvariantDirective::Finished;
                }
            }
        }
    }

    fn step_shrink_replay(
        &self,
        state: Box<ShrinkState>,
        mut replay: ReplayState,
    ) -> (DriverPhase, InvariantDirective) {
        match replay.step_phase {
            ReplayStepPhase::InitialRevert => {
                let next_phase = if replay.steps.is_empty() {
                    if replay.for_final_diffs {
                        DriverPhase::CaptureDiffs(state)
                    } else {
                        replay.step_phase = ReplayStepPhase::InvariantCheck;
                        DriverPhase::ShrinkReplay(state, replay)
                    }
                } else {
                    replay.step_phase = ReplayStepPhase::StepSnapshot;
                    DriverPhase::ShrinkReplay(state, replay)
                };
                (next_phase, InvariantDirective::RevertInitial)
            }
            ReplayStepPhase::StepSnapshot => {
                replay.step_phase = ReplayStepPhase::Action;
                (
                    DriverPhase::ShrinkReplay(state, replay),
                    InvariantDirective::SnapshotStep,
                )
            }
            ReplayStepPhase::Action => {
                let (action_index, step_seed) = replay.steps[replay.cursor];
                let step_index = replay.cursor;
                let action_name = self.actions[action_index].0.clone();
                (
                    DriverPhase::ShrinkReplay(state, replay),
                    InvariantDirective::RunAction {
                        action_index,
                        action_name,
                        step_seed,
                        step_index,
                    },
                )
            }
            ReplayStepPhase::StepRevert => {
                let next_phase = if replay.cursor < replay.steps.len() {
                    replay.step_phase = ReplayStepPhase::StepSnapshot;
                    DriverPhase::ShrinkReplay(state, replay)
                } else if replay.for_final_diffs {
                    DriverPhase::CaptureDiffs(state)
                } else {
                    replay.step_phase = ReplayStepPhase::InvariantCheck;
                    DriverPhase::ShrinkReplay(state, replay)
                };
                (next_phase, InvariantDirective::RevertStep)
            }
            ReplayStepPhase::InvariantCheck => {
                let invariant_index = state.target_inv_idx;
                let invariant_name = self.invariants[invariant_index].clone();
                (
                    DriverPhase::ShrinkReplay(state, replay),
                    InvariantDirective::CheckInvariant {
                        invariant_index,
                        invariant_name,
                    },
                )
            }
        }
    }

    /// Report the result of the most recent [`InvariantDirective::RunAction`].
    ///
    /// Pass `ok = true` when the action succeeded and `ok = false` when it
    /// reverted (the driver will emit [`InvariantDirective::RevertStep`] to
    /// roll back the step).
    pub fn submit_action(&mut self, ok: bool, detail: String) {
        let phase = std::mem::replace(&mut self.phase, DriverPhase::Done);
        match phase {
            DriverPhase::FuzzStepAction {
                mut run,
                action_index,
                step_seed,
            } => {
                self.steps_executed += 1;
                if !ok {
                    self.reverts_ignored += 1;
                }
                run.executed_steps.push((action_index, step_seed));
                run.records.push(ActionRecord {
                    step_index: run.step_index,
                    action_name: self.actions[action_index].0.clone(),
                    detail,
                    reverted: !ok,
                });
                self.phase = if ok {
                    DriverPhase::FuzzCheckInvariant { run, inv_idx: 0 }
                } else {
                    DriverPhase::FuzzStepRevert(run)
                };
            }
            DriverPhase::ShrinkReplay(state, mut replay)
                if replay.step_phase == ReplayStepPhase::Action =>
            {
                let (action_index, _) = replay.steps[replay.cursor];
                replay.records.push(ActionRecord {
                    step_index: replay.cursor,
                    action_name: self.actions[action_index].0.clone(),
                    detail,
                    reverted: !ok,
                });
                replay.cursor += 1;
                if !ok {
                    replay.step_phase = ReplayStepPhase::StepRevert;
                    self.phase = DriverPhase::ShrinkReplay(state, replay);
                } else if replay.cursor < replay.steps.len() {
                    replay.step_phase = ReplayStepPhase::StepSnapshot;
                    self.phase = DriverPhase::ShrinkReplay(state, replay);
                } else if replay.for_final_diffs {
                    self.phase = DriverPhase::CaptureDiffs(state);
                } else {
                    replay.step_phase = ReplayStepPhase::InvariantCheck;
                    self.phase = DriverPhase::ShrinkReplay(state, replay);
                }
            }
            other => {
                self.phase = other;
            }
        }
    }

    /// Report the result of the most recent
    /// [`InvariantDirective::CheckInvariant`].
    ///
    /// Pass `None` when the invariant held or `Some(message)` when violated.
    pub fn submit_invariant(&mut self, violation: Option<String>) {
        let phase = std::mem::replace(&mut self.phase, DriverPhase::Done);
        match phase {
            DriverPhase::BaselineCheck { inv_idx } => {
                if let Some(msg) = violation {
                    self.failure = Some(InvariantFailure {
                        seed: self.config.seed,
                        run_index: 0,
                        invariant_name: self.invariants[inv_idx].clone(),
                        message: msg,
                        original_sequence: Vec::new(),
                        minimal_sequence: Vec::new(),
                        state_diffs: BTreeMap::new(),
                    });
                    self.phase = DriverPhase::FinalRevert;
                } else {
                    self.phase = DriverPhase::BaselineCheck {
                        inv_idx: inv_idx + 1,
                    };
                }
            }
            DriverPhase::FuzzCheckInvariant { run, inv_idx } => {
                if let Some(fail_msg) = violation {
                    let shrink = Box::new(ShrinkState {
                        run_index: run.run_index,
                        run_seed: run.run_seed,
                        target_inv_idx: inv_idx,
                        original_records: run.records.clone(),
                        best_steps: run.executed_steps,
                        best_records: run.records,
                        best_msg: fail_msg,
                        budget: self.config.max_shrink_steps,
                        stage: ShrinkStage::StripReverts,
                    });
                    self.phase = DriverPhase::ShrinkPlan(shrink);
                } else {
                    self.phase = DriverPhase::FuzzCheckInvariant {
                        run,
                        inv_idx: inv_idx + 1,
                    };
                }
            }
            DriverPhase::ShrinkReplay(state, replay)
                if replay.step_phase == ReplayStepPhase::InvariantCheck =>
            {
                self.phase = apply_shrink_replay_result(state, replay, violation);
            }
            other => {
                self.phase = other;
            }
        }
    }

    /// Report per-contract ledger state diffs requested by
    /// [`InvariantDirective::CaptureFailureDiffs`].
    pub fn submit_failure_diffs(&mut self, diffs: BTreeMap<ContractAddress, StateDiff>) {
        let phase = std::mem::replace(&mut self.phase, DriverPhase::Done);
        match phase {
            DriverPhase::CaptureDiffs(state) => {
                self.failure = Some(InvariantFailure {
                    seed: state.run_seed,
                    run_index: state.run_index,
                    invariant_name: self.invariants[state.target_inv_idx].clone(),
                    message: state.best_msg,
                    original_sequence: state.original_records,
                    minimal_sequence: state.best_records,
                    state_diffs: diffs,
                });
                self.phase = DriverPhase::FinalRevert;
            }
            other => {
                self.phase = other;
            }
        }
    }

    /// Consume the finished driver and return the final [`InvariantReport`].
    #[must_use]
    pub fn finish(self) -> InvariantReport {
        InvariantReport {
            runs_executed: self.runs_executed,
            steps_executed: self.steps_executed,
            reverts_ignored: self.reverts_ignored,
            failure: self.failure,
        }
    }
}

fn pick_action(actions: &[(String, u32)], rng: &mut StdRng, total_weight: u64) -> usize {
    if total_weight == 0 {
        return rng.gen_range(0..actions.len());
    }
    let mut roll = rng.gen_range(0..total_weight);
    for (idx, (_, weight)) in actions.iter().enumerate() {
        let w = u64::from(*weight);
        if roll < w {
            return idx;
        }
        roll -= w;
    }
    actions.len() - 1
}

fn apply_shrink_replay_result(
    mut state: Box<ShrinkState>,
    replay: ReplayState,
    violation: Option<String>,
) -> DriverPhase {
    let reproduced = violation.map(|msg| (replay.steps, replay.records, msg));
    match state.stage {
        ShrinkStage::StripRevertsApplied => {
            if let Some((steps, recs, msg)) = reproduced {
                state.best_steps = steps;
                state.best_records = recs;
                state.best_msg = msg;
            }
            state.stage = ShrinkStage::BinaryChunk {
                chunk_size: state.best_steps.len() / 2,
                start: 0,
                removed_any: false,
            };
        }
        ShrinkStage::BinaryChunkApplied {
            mut chunk_size,
            mut start,
            end,
            mut removed_any,
        } => {
            if let Some((steps, recs, msg)) = reproduced {
                state.best_steps = steps;
                state.best_records = recs;
                state.best_msg = msg;
                removed_any = true;
                if chunk_size > state.best_steps.len() / 2 {
                    chunk_size = (state.best_steps.len() / 2).max(1);
                }
            } else {
                start = end;
            }
            state.stage = ShrinkStage::BinaryChunk {
                chunk_size,
                start,
                removed_any,
            };
        }
        ShrinkStage::OneByOneApplied {
            idx,
            mut removed_in_sweep,
        } => {
            if let Some((steps, recs, msg)) = reproduced {
                state.best_steps = steps;
                state.best_records = recs;
                state.best_msg = msg;
                removed_in_sweep = true;
            }
            state.stage = ShrinkStage::OneByOne {
                idx,
                removed_in_sweep,
            };
        }
        _ => {
            state.stage = ShrinkStage::FinalReplay;
        }
    }
    DriverPhase::ShrinkPlan(state)
}

#[allow(clippy::too_many_lines)]
fn plan_next_shrink(mut state: Box<ShrinkState>) -> DriverPhase {
    loop {
        match state.stage {
            ShrinkStage::StripReverts => {
                if state.budget > 0 && state.best_records.iter().any(|r| r.reverted) {
                    let non_reverted: Vec<(usize, u64)> = state
                        .best_steps
                        .iter()
                        .zip(state.best_records.iter())
                        .filter(|(_, rec)| !rec.reverted)
                        .map(|(step, _)| *step)
                        .collect();
                    if non_reverted.len() < state.best_steps.len() {
                        state.budget -= 1;
                        state.stage = ShrinkStage::StripRevertsApplied;
                        return DriverPhase::ShrinkReplay(
                            state,
                            ReplayState::new(non_reverted, false),
                        );
                    }
                }
                state.stage = ShrinkStage::BinaryChunk {
                    chunk_size: state.best_steps.len() / 2,
                    start: 0,
                    removed_any: false,
                };
            }
            ShrinkStage::BinaryChunk {
                mut chunk_size,
                mut start,
                mut removed_any,
            } => {
                if !(chunk_size >= 1 && state.budget > 0 && state.best_steps.len() > 1) {
                    state.stage = ShrinkStage::OneByOne {
                        idx: state.best_steps.len(),
                        removed_in_sweep: false,
                    };
                    continue;
                }
                if start < state.best_steps.len() {
                    let end = (start + chunk_size).min(state.best_steps.len());
                    let mut candidate = Vec::with_capacity(state.best_steps.len() - (end - start));
                    candidate.extend_from_slice(&state.best_steps[..start]);
                    candidate.extend_from_slice(&state.best_steps[end..]);
                    if candidate.is_empty() {
                        state.stage = ShrinkStage::BinaryChunk {
                            chunk_size,
                            start: end,
                            removed_any,
                        };
                        continue;
                    }
                    state.budget -= 1;
                    state.stage = ShrinkStage::BinaryChunkApplied {
                        chunk_size,
                        start,
                        end,
                        removed_any,
                    };
                    return DriverPhase::ShrinkReplay(state, ReplayState::new(candidate, false));
                }
                if !removed_any {
                    chunk_size /= 2;
                }
                start = 0;
                removed_any = false;
                state.stage = ShrinkStage::BinaryChunk {
                    chunk_size,
                    start,
                    removed_any,
                };
            }
            ShrinkStage::OneByOne {
                mut idx,
                removed_in_sweep,
            } => {
                if state.budget > 0 && state.best_steps.len() > 1 {
                    if idx > 0 {
                        idx -= 1;
                        let mut candidate = Vec::with_capacity(state.best_steps.len() - 1);
                        candidate.extend_from_slice(&state.best_steps[..idx]);
                        candidate.extend_from_slice(&state.best_steps[idx + 1..]);
                        state.budget -= 1;
                        state.stage = ShrinkStage::OneByOneApplied {
                            idx,
                            removed_in_sweep,
                        };
                        return DriverPhase::ShrinkReplay(
                            state,
                            ReplayState::new(candidate, false),
                        );
                    }
                    if removed_in_sweep {
                        state.stage = ShrinkStage::OneByOne {
                            idx: state.best_steps.len(),
                            removed_in_sweep: false,
                        };
                        continue;
                    }
                }
                state.stage = ShrinkStage::FinalReplay;
            }
            ShrinkStage::FinalReplay
            | ShrinkStage::StripRevertsApplied
            | ShrinkStage::BinaryChunkApplied { .. }
            | ShrinkStage::OneByOneApplied { .. } => {
                let steps = state.best_steps.clone();
                return DriverPhase::ShrinkReplay(state, ReplayState::new(steps, true));
            }
        }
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
        let actions = self
            .actions
            .iter()
            .map(|a| (a.name.clone(), a.weight))
            .collect();
        let invariants = self.invariants.iter().map(|i| i.name.clone()).collect();
        let mut driver = InvariantDriver::new(actions, invariants, config);

        let mut initial_snap: Option<WorldSnapshot> = None;
        let mut initial_ledgers = BTreeMap::new();
        let mut step_snap: Option<WorldSnapshot> = None;

        loop {
            match driver.next_directive() {
                InvariantDirective::SnapshotInitial => {
                    initial_snap = Some(world.snapshot());
                    initial_ledgers = world.inspect_all_ledgers().unwrap_or_default();
                }
                InvariantDirective::RevertInitial => {
                    if let Some(snap) = initial_snap.clone() {
                        world.revert_to(snap);
                    }
                }
                InvariantDirective::SnapshotStep => {
                    step_snap = Some(world.snapshot());
                }
                InvariantDirective::RevertStep => {
                    if let Some(snap) = step_snap.take() {
                        world.revert_to(snap);
                    }
                }
                InvariantDirective::RunAction {
                    action_index,
                    step_seed,
                    ..
                } => match (self.actions[action_index].func)(world, step_seed) {
                    Ok(detail) => driver.submit_action(true, detail),
                    Err(reason) => driver.submit_action(false, reason),
                },
                InvariantDirective::CheckInvariant {
                    invariant_index, ..
                } => match (self.invariants[invariant_index].func)(world) {
                    Ok(()) => driver.submit_invariant(None),
                    Err(msg) => driver.submit_invariant(Some(msg)),
                },
                InvariantDirective::CaptureFailureDiffs => {
                    let final_ledgers = world.inspect_all_ledgers().unwrap_or_default();
                    let diffs = diff_world_ledgers(&initial_ledgers, &final_ledgers);
                    driver.submit_failure_diffs(diffs);
                }
                InvariantDirective::Finished => break,
            }
        }

        driver.finish()
    }
}
