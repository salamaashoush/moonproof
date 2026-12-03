//! Cheatcodes — Foundry-`vm.*` / Aztec-TXE inspired test mutators
//! for [`crate::CircuitSimulator`].
//!
//! Cheatcodes let a test forcibly drive simulator state into a shape
//! production circuits could reach but production callers cannot
//! easily hit — moving the block clock forward, snapshotting state
//! before a destructive call, expecting a circuit to revert with a
//! specific message.
//!
//! Layer-2-only at this revision; layer-1 / `Simulator` cheats land in
//! a follow-up. The split mirrors Aztec TXE's
//! `env.advance_block_to(...)` (cheap, in-process, witness-mockable)
//! vs `aztec sandbox` integration tests.
//!
//! ## Available cheats
//!
//! | Cheat | Purpose |
//! |---|---|
//! | [`CircuitSimulator::warp`] | Set the block clock; affects circuits that read `tblock`. |
//! | [`CircuitSimulator::prank`] | Override the caller's coin public key. |
//! | [`CircuitSimulator::snapshot`] | Capture the full simulator state. |
//! | [`CircuitSimulator::revert_to`] | Restore a captured snapshot. |
//! | [`CircuitSimulator::expect_revert`] | Run a closure expecting it to error. |
//!
//! ## Example
//!
//! ```ignore
//! let mut sim = CircuitSimulator::deploy(exec, Value::Null).await?;
//! let snap = sim.snapshot();
//! sim.warp(Timestamp::from_secs(1_700_000_000));
//! sim.call("increment", Value::Null).await?;
//! sim.revert_to(snap);                   // back to pre-increment
//! sim.expect_revert(ExpectedRevert::Any, |s| async move {
//!     s.call("nonexistent", Value::Null).await
//! }).await?;
//! ```

use std::fmt::Write as _;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime_ir::RuntimeValue as Value;

use moonproof_contracts::types::CoinPublicKey;
use moonproof_contracts::utils::zswap_utils::CompactZswapLocalState;

/// Captured simulator state. Cheap to clone, opaque to callers —
/// produced by [`crate::CircuitSimulator::snapshot`] and consumed by
/// [`crate::CircuitSimulator::revert_to`].
///
/// Snapshots are values, not references — the simulator stays mutable
/// after a snapshot is taken. A test can take many snapshots and
/// revert to any of them in any order.
#[derive(Clone)]
pub struct Snapshot {
    pub(crate) contract_state: ContractState<InMemoryDB>,
    pub(crate) private_state: Value,
    pub(crate) zswap_local_state: CompactZswapLocalState,
    pub(crate) contract_address: ContractAddress,
    pub(crate) coin_public_key: CoinPublicKey,
    pub(crate) one_shot_prank: Option<CoinPublicKey>,
    pub(crate) block_time: Timestamp,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("contract_address", &self.contract_address)
            .field("block_time", &self.block_time)
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    /// Block time at the moment the snapshot was captured.
    #[must_use]
    pub fn block_time(&self) -> Timestamp {
        self.block_time
    }

    /// Contract state at the moment the snapshot was captured.
    /// Useful for asserting "before the call, state looked like X".
    #[must_use]
    pub fn contract_state(&self) -> &ContractState<InMemoryDB> {
        &self.contract_state
    }

    /// Coin public key snapshotted as the active caller.
    #[must_use]
    pub fn coin_public_key(&self) -> CoinPublicKey {
        self.coin_public_key
    }
}

/// Predicate the failure of an expected-revert cheatcode is matched
/// against. Use [`ExpectedRevert::Any`] when the test only cares that
/// *some* error occurred, [`ExpectedRevert::Contains`] when the
/// message text matters.
#[derive(Debug, Clone)]
pub enum ExpectedRevert {
    /// Match any error. The circuit must fail; the message is not
    /// inspected.
    Any,
    /// Match an error whose `Display` representation contains the
    /// given substring (case-sensitive).
    Contains(String),
}

impl ExpectedRevert {
    /// Convenience — `ExpectedRevert::contains("dust").matches(&err)`.
    pub fn contains(needle: impl Into<String>) -> Self {
        Self::Contains(needle.into())
    }

    /// Returns true when `err` satisfies the predicate.
    pub fn matches(&self, err: &crate::SimulatorError) -> bool {
        match self {
            Self::Any => true,
            Self::Contains(needle) => format!("{err}").contains(needle.as_str()),
        }
    }
}

// ---------------------------------------------------------------------------
// Layer-1 ([`crate::Simulator`]) snapshot type. Holds a full
// [`crate::SimulatorState`] clone — `LedgerState<InMemoryDB>` shares
// storage via `Arc` internally, so the clone is cheap.
// ---------------------------------------------------------------------------

/// Captured layer-1 simulator state. Pair with
/// [`crate::Simulator::snapshot`] / [`crate::Simulator::revert_to`].
#[derive(Clone)]
pub struct LedgerSnapshot {
    pub(crate) state: crate::SimulatorState,
}

impl std::fmt::Debug for LedgerSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerSnapshot")
            .field("network_id", &self.state.network_id)
            .field("current_time", &self.state.current_time)
            .field("blocks", &self.state.blocks.len())
            .field("mempool", &self.state.mempool.len())
            .finish_non_exhaustive()
    }
}

impl LedgerSnapshot {
    /// Block clock at the moment the snapshot was captured.
    #[must_use]
    pub fn current_time(&self) -> Timestamp {
        self.state.current_time
    }

    /// Block height at the moment the snapshot was captured.
    #[must_use]
    pub fn block_number(&self) -> u64 {
        self.state.blocks.last().map_or(0, |b| b.number)
    }

    /// Mempool size at the moment the snapshot was captured.
    #[must_use]
    pub fn mempool_size(&self) -> usize {
        self.state.mempool.len()
    }
}

// ---------------------------------------------------------------------------
// Fuzz harness — Foundry / snforge / proptest-flavoured iteration
// over circuit calls. Each iteration uses a deterministic seed so a
// failing run is reproducible by replay with the same seed.
// ---------------------------------------------------------------------------

/// Outcome of a single fuzz iteration. Stored in [`FuzzReport`] for
/// post-run analysis. Failed iterations carry the seed so the test
/// can re-run with `--seed N` to reproduce.
#[derive(Debug, Clone)]
pub struct FuzzOutcome {
    pub seed: u64,
    pub iteration: usize,
    pub error: Option<String>,
}

impl FuzzOutcome {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.error.is_none()
    }
}

/// Aggregate report from [`crate::CircuitSimulator::fuzz`]. Mirrors
/// `forge test`'s per-test summary: total runs, failures, the first
/// failing seed (cheapest to reproduce). `forge` shrinks; we don't —
/// the failing seed is exact-replay enough for v1.
#[derive(Debug, Clone, Default)]
pub struct FuzzReport {
    pub runs: usize,
    pub outcomes: Vec<FuzzOutcome>,
}

impl FuzzReport {
    /// Number of iterations that passed.
    #[must_use]
    pub fn passed(&self) -> usize {
        self.outcomes.iter().filter(|o| o.passed()).count()
    }

    /// Number of iterations that failed.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.outcomes.iter().filter(|o| !o.passed()).count()
    }

    /// Returns the first failing outcome, if any. Useful for
    /// `assert!(report.first_failure().is_none())` style asserts.
    #[must_use]
    pub fn first_failure(&self) -> Option<&FuzzOutcome> {
        self.outcomes.iter().find(|o| !o.passed())
    }
}

/// Per-iteration fuzz config. Defaults: `runs = 64`, `seed = 0` (the
/// iteration index 0..runs derives a per-run seed from this base).
#[derive(Debug, Clone, Copy)]
pub struct FuzzConfig {
    pub runs: usize,
    pub base_seed: u64,
}

impl Default for FuzzConfig {
    fn default() -> Self {
        Self {
            runs: 64,
            base_seed: 0,
        }
    }
}

impl FuzzConfig {
    /// New config with `runs` iterations, base seed 0.
    #[must_use]
    pub fn runs(runs: usize) -> Self {
        Self { runs, base_seed: 0 }
    }

    /// Override the base seed. Each iteration's RNG is seeded with
    /// `base_seed.wrapping_add(iteration_index as u64)`.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.base_seed = seed;
        self
    }
}

// ---------------------------------------------------------------------------
// Coverage tracker — circuit-level for v1. Statement-level coverage
// over the contract.mpir body needs runtime interpretation hooks
// inside [`moonproof_runtime::ir::interp`] which the simulator does
// not currently expose. Tracked separately from Foundry's
// `forge coverage` because a Compact circuit either runs end-to-end
// or reverts — partial-line coverage isn't a thing here. What
// matters today: "did my test suite call every circuit declared in
// runtime-ir.json?", and "how many calls landed per circuit?".
// ---------------------------------------------------------------------------

/// Per-call coverage record. Each circuit invocation produces one
/// entry; failing calls are recorded separately so a test suite that
/// happens to call every circuit *with valid args* shows up
/// distinctly from one that calls them all *and the arg-validation
/// paths reject every one*.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CoverageHit {
    pub circuit: String,
    pub iteration: u64,
    pub success: bool,
}

/// Aggregate coverage report. Built up by [`crate::CircuitSimulator`]
/// across calls and emitted via [`Coverage::lcov`] /
/// [`Coverage::summary_json`] / [`Coverage::pretty`].
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Coverage {
    pub hits: Vec<CoverageHit>,
}

impl Coverage {
    /// Record one circuit invocation. Cheap — append-only.
    pub fn record(&mut self, circuit: impl Into<String>, success: bool) {
        let next_iter = self.hits.len() as u64;
        self.hits.push(CoverageHit {
            circuit: circuit.into(),
            iteration: next_iter,
            success,
        });
    }

    /// Total invocations recorded.
    #[must_use]
    pub fn total_hits(&self) -> usize {
        self.hits.len()
    }

    /// Number of distinct circuit names that were invoked.
    #[must_use]
    pub fn unique_circuits(&self) -> usize {
        let mut names = std::collections::BTreeSet::new();
        for h in &self.hits {
            names.insert(h.circuit.clone());
        }
        names.len()
    }

    /// Per-circuit hit counter. Sorted by circuit name for stable
    /// JSON output.
    #[must_use]
    pub fn per_circuit(&self) -> std::collections::BTreeMap<String, CoverageStats> {
        let mut out: std::collections::BTreeMap<String, CoverageStats> =
            std::collections::BTreeMap::new();
        for h in &self.hits {
            let entry = out.entry(h.circuit.clone()).or_default();
            entry.calls += 1;
            if h.success {
                entry.successes += 1;
            } else {
                entry.failures += 1;
            }
        }
        out
    }

    /// Compute coverage against the contract's circuit roster (e.g.
    /// `IrExecutable::provable_circuit_ids()`). Reports
    /// covered / uncovered names so a test suite can fail when a
    /// declared circuit was never exercised.
    #[must_use]
    pub fn against_roster(&self, declared: &[String]) -> RosterReport {
        let called: std::collections::BTreeSet<&str> =
            self.hits.iter().map(|h| h.circuit.as_str()).collect();
        let mut covered = Vec::new();
        let mut uncovered = Vec::new();
        for name in declared {
            if called.contains(name.as_str()) {
                covered.push(name.clone());
            } else {
                uncovered.push(name.clone());
            }
        }
        RosterReport {
            covered,
            uncovered,
            total_declared: declared.len(),
        }
    }

    /// Render a Foundry-compatible summary line. Not the full lcov
    /// `DA:`/`BRDA:` shape — just enough for a CI gate to read
    /// `100.00% (3/3)` and decide whether to proceed.
    #[must_use]
    pub fn summary_json(&self) -> serde_json::Value {
        let per = self.per_circuit();
        serde_json::json!({
            "total_hits": self.total_hits(),
            "unique_circuits": self.unique_circuits(),
            "per_circuit": per,
        })
    }

    /// Render an lcov-compatible report. Each circuit is treated as
    /// one "function" — `FN:` declares it, `FNDA:` records the
    /// hit count. Statement-level coverage is reserved for a future
    /// revision when the runtime exposes node-level visit hooks.
    #[must_use]
    pub fn lcov(&self, source_file: &str) -> String {
        let mut out = String::new();
        let _ = write!(out, "TN:\nSF:{source_file}\n");
        let per = self.per_circuit();
        for (circuit, stats) in &per {
            // Line numbers are unknown from the IR alone; emit 0 as
            // a sentinel and rely on the function name for diffing.
            let _ = writeln!(out, "FN:0,{circuit}");
            let _ = writeln!(out, "FNDA:{},{}", stats.calls, circuit);
        }
        let _ = write!(
            out,
            "FNF:{}\nFNH:{}\nend_of_record\n",
            per.len(),
            per.iter().filter(|(_, s)| s.calls > 0).count()
        );
        out
    }

    /// Human-readable summary for terminal output.
    #[must_use]
    pub fn pretty(&self) -> String {
        let per = self.per_circuit();
        if per.is_empty() {
            return "no circuit calls recorded".to_owned();
        }
        let mut s = format!(
            "{} call(s) across {} circuit(s):\n",
            self.total_hits(),
            per.len()
        );
        for (name, stats) in &per {
            let _ = writeln!(
                s,
                "  {name:30}  calls={:<3} ok={:<3} fail={}",
                stats.calls, stats.successes, stats.failures
            );
        }
        s
    }

    /// Reset the coverage tracker to an empty state. Useful between
    /// fuzz batches / benchmark runs.
    pub fn clear(&mut self) {
        self.hits.clear();
    }
}

/// Per-circuit hit counts. Default = all-zero (no calls).
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub struct CoverageStats {
    pub calls: usize,
    pub successes: usize,
    pub failures: usize,
}

/// Coverage report against a declared circuit roster (e.g. all
/// provable circuits in the contract). `uncovered` is the gating
/// signal a CI suite cares about: any non-empty entry means a
/// declared circuit was never invoked by the test suite.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RosterReport {
    pub covered: Vec<String>,
    pub uncovered: Vec<String>,
    pub total_declared: usize,
}

impl RosterReport {
    /// Coverage ratio in `[0.0, 1.0]`.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a ratio is approximate; rounding a count past 2^52 moves it by under 1e-15"
    )]
    pub fn ratio(&self) -> f64 {
        if self.total_declared == 0 {
            return 1.0;
        }
        self.covered.len() as f64 / self.total_declared as f64
    }

    /// True when every declared circuit was invoked at least once.
    #[must_use]
    pub fn fully_covered(&self) -> bool {
        self.uncovered.is_empty()
    }
}
