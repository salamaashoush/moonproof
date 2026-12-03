//! Five-dimensional execution profiler for simulated Midnight circuits.
//!
//! Captures per-call timing, public transcript pressure, `Op::Popeq` read
//! counts, private witness outputs, emitted events, ledger `RunningCost`
//! dimensions (`compute_time`, `read_time`, `bytes_written`, `bytes_deleted`),
//! and optional static ZK metadata (`zkir_instructions`, `halo2_k`).
//!
//! Aggregates recorded [`CallSample`]s per `(contract, circuit)` into
//! deterministic [`CircuitProfile`] rows and renders either an aligned
//! Markdown/ASCII table ([`SimProfiler::pretty_table`]) or structured JSON
//! ([`SimProfiler::to_json`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use moonproof_ledger::base_crypto::cost_model::RunningCost;
use moonproof_runtime::executable::ExecuteCircuitResult;
use serde::{Deserialize, Serialize};

/// Raw telemetry captured for a single simulated circuit invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSample {
    /// Contract name or identifier owning the invoked circuit.
    pub contract: String,
    /// Invoked circuit name.
    pub circuit: String,
    /// Wall-clock execution time in microseconds.
    pub duration_us: u64,
    /// Number of VM operations emitted into `public_transcript`.
    pub public_transcript_ops: usize,
    /// Number of ledger state reads gathered (`popeq_read_results.len()`).
    pub popeq_reads: usize,
    /// Number of private witness outputs emitted during execution.
    pub private_transcript_outputs: usize,
    /// Number of contract events emitted across the execution.
    pub emitted_events: usize,
    /// Ledger modeled single-threaded compute time in picoseconds.
    pub compute_time: u128,
    /// Ledger modeled storage read time in picoseconds.
    pub read_time: u128,
    /// Ledger modeled absolute bytes written.
    pub bytes_written: u128,
    /// Ledger modeled bytes deleted.
    pub bytes_deleted: u128,
    /// Optional ZKIR instruction count for the circuit.
    pub zkir_instructions: Option<usize>,
    /// Optional Halo2 circuit parameter `k` (`2^k` rows).
    pub halo2_k: Option<u32>,
    /// Whether the circuit invocation succeeded (`false` on revert/error).
    pub succeeded: bool,
}

impl CallSample {
    /// Construct a successful [`CallSample`] from an [`ExecuteCircuitResult`].
    ///
    /// Ledger `RunningCost` dimensions default to zero because
    /// [`ExecuteCircuitResult`] does not carry an inline `RunningCost`; attach
    /// one with [`Self::with_running_cost`] or
    /// [`SimProfiler::record_result_with_cost`] when measured.
    #[must_use]
    pub fn from_result(
        contract: impl Into<String>,
        circuit: impl Into<String>,
        duration: Duration,
        res: &ExecuteCircuitResult,
        zkir_instructions: Option<usize>,
        halo2_k: Option<u32>,
    ) -> Self {
        Self {
            contract: contract.into(),
            circuit: circuit.into(),
            duration_us: duration_to_us(duration),
            public_transcript_ops: res.public_transcript.len(),
            popeq_reads: res.popeq_read_results.len(),
            private_transcript_outputs: res.private_transcript_outputs.len(),
            emitted_events: res.emitted_events.len(),
            compute_time: 0,
            read_time: 0,
            bytes_written: 0,
            bytes_deleted: 0,
            zkir_instructions,
            halo2_k,
            succeeded: true,
        }
    }

    /// Construct a failed [`CallSample`] recording a reverted or errored call.
    #[must_use]
    pub fn failure(
        contract: impl Into<String>,
        circuit: impl Into<String>,
        duration: Duration,
    ) -> Self {
        Self {
            contract: contract.into(),
            circuit: circuit.into(),
            duration_us: duration_to_us(duration),
            public_transcript_ops: 0,
            popeq_reads: 0,
            private_transcript_outputs: 0,
            emitted_events: 0,
            compute_time: 0,
            read_time: 0,
            bytes_written: 0,
            bytes_deleted: 0,
            zkir_instructions: None,
            halo2_k: None,
            succeeded: false,
        }
    }

    /// Populate the four ledger [`RunningCost`] dimensions on this sample.
    #[must_use]
    pub fn with_running_cost(mut self, cost: &RunningCost) -> Self {
        self.compute_time = u128::from(cost.compute_time.into_picoseconds());
        self.read_time = u128::from(cost.read_time.into_picoseconds());
        self.bytes_written = u128::from(cost.bytes_written);
        self.bytes_deleted = u128::from(cost.bytes_deleted);
        self
    }
}

/// Aggregated profile statistics for a single `(contract, circuit)` pair.
///
/// Latency statistics (`min_us`, `avg_us`, `p95_us`, `max_us`) cover all
/// recorded calls (including failures). Transcript and ledger cost averages
/// (`avg_public_ops`, `avg_popeq_reads`, `avg_private_outputs`,
/// `avg_emitted_events`, `avg_compute_time`, `avg_read_time`,
/// `avg_bytes_written`, `avg_bytes_deleted`) are averaged over successful calls
/// so reverted stubs do not dilute circuit execution cost, and report `0` when
/// every recorded call failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitProfile {
    pub contract: String,
    pub circuit: String,
    pub calls: usize,
    pub failures: usize,
    pub min_us: u64,
    pub avg_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    pub avg_public_ops: usize,
    pub avg_popeq_reads: usize,
    pub avg_private_outputs: usize,
    pub avg_emitted_events: usize,
    pub avg_compute_time: u128,
    pub avg_read_time: u128,
    pub avg_bytes_written: u128,
    pub avg_bytes_deleted: u128,
    pub zkir_instructions: Option<usize>,
    pub halo2_k: Option<u32>,
}

/// Multi-dimensional circuit execution profiler for simulator runs.
#[derive(Debug, Default, Clone)]
pub struct SimProfiler {
    samples: Vec<CallSample>,
}

impl SimProfiler {
    /// Create an empty profiler with no recorded samples.
    #[must_use]
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
        }
    }

    /// Record a successful circuit execution from its [`ExecuteCircuitResult`].
    pub fn record_result(
        &mut self,
        contract: impl Into<String>,
        circuit: impl Into<String>,
        duration: Duration,
        res: &ExecuteCircuitResult,
        zkir_instructions: Option<usize>,
        halo2_k: Option<u32>,
    ) {
        self.record_sample(CallSample::from_result(
            contract,
            circuit,
            duration,
            res,
            zkir_instructions,
            halo2_k,
        ));
    }

    /// Record a successful circuit execution alongside an optional ledger
    /// [`RunningCost`].
    #[allow(clippy::too_many_arguments)]
    pub fn record_result_with_cost(
        &mut self,
        contract: impl Into<String>,
        circuit: impl Into<String>,
        duration: Duration,
        res: &ExecuteCircuitResult,
        gas_cost: Option<&RunningCost>,
        zkir_instructions: Option<usize>,
        halo2_k: Option<u32>,
    ) {
        let mut sample =
            CallSample::from_result(contract, circuit, duration, res, zkir_instructions, halo2_k);
        if let Some(cost) = gas_cost {
            sample = sample.with_running_cost(cost);
        }
        self.record_sample(sample);
    }

    /// Record a failed or reverted circuit execution.
    pub fn record_failure(
        &mut self,
        contract: impl Into<String>,
        circuit: impl Into<String>,
        duration: Duration,
    ) {
        self.record_sample(CallSample::failure(contract, circuit, duration));
    }

    /// Append a pre-built [`CallSample`] directly.
    pub fn record_sample(&mut self, sample: CallSample) {
        self.samples.push(sample);
    }

    /// Return all recorded raw samples in insertion order.
    #[must_use]
    pub fn samples(&self) -> &[CallSample] {
        &self.samples
    }

    /// Aggregate recorded samples per `(contract, circuit)`, sorted
    /// deterministically by `(contract, circuit)`.
    #[must_use]
    pub fn summary(&self) -> Vec<CircuitProfile> {
        let mut grouped: BTreeMap<(&str, &str), Vec<&CallSample>> = BTreeMap::new();
        for sample in &self.samples {
            grouped
                .entry((sample.contract.as_str(), sample.circuit.as_str()))
                .or_default()
                .push(sample);
        }

        grouped
            .into_iter()
            .map(|((contract, circuit), group)| aggregate_group(contract, circuit, &group))
            .collect()
    }

    /// Compute the aggregated [`CircuitProfile`] for a single
    /// `(contract, circuit)` pair, or `None` if no calls were recorded for it.
    #[must_use]
    pub fn circuit_profile(&self, contract: &str, circuit: &str) -> Option<CircuitProfile> {
        let group: Vec<&CallSample> = self
            .samples
            .iter()
            .filter(|s| s.contract == contract && s.circuit == circuit)
            .collect();
        if group.is_empty() {
            return None;
        }
        Some(aggregate_group(contract, circuit, &group))
    }

    /// Total number of recorded circuit calls (successes + failures).
    #[must_use]
    pub fn total_calls(&self) -> usize {
        self.samples.len()
    }

    /// Total number of recorded failed circuit calls.
    #[must_use]
    pub fn total_failures(&self) -> usize {
        self.samples.iter().filter(|s| !s.succeeded).count()
    }

    /// Returns `true` when no samples have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Discard all recorded samples.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Render a crisp, vertically aligned Markdown/ASCII summary table covering
    /// every profiled `(contract, circuit)` pair.
    #[must_use]
    pub fn pretty_table(&self) -> String {
        let rows = self.summary();
        if rows.is_empty() {
            return "No circuit calls recorded.".to_owned();
        }

        let mut widths = [0usize; 10];
        for (i, header) in TABLE_HEADERS.iter().enumerate() {
            widths[i] = header.chars().count();
        }

        let formatted_rows: Vec<[String; 10]> = rows
            .iter()
            .map(|r| {
                let cells = [
                    r.contract.clone(),
                    r.circuit.clone(),
                    r.calls.to_string(),
                    r.avg_us.to_string(),
                    r.p95_us.to_string(),
                    r.avg_public_ops.to_string(),
                    r.avg_popeq_reads.to_string(),
                    r.avg_private_outputs.to_string(),
                    r.zkir_instructions
                        .map_or_else(|| "-".to_owned(), |v| v.to_string()),
                    r.halo2_k.map_or_else(|| "-".to_owned(), |v| v.to_string()),
                ];
                for (i, cell) in cells.iter().enumerate() {
                    widths[i] = widths[i].max(cell.chars().count());
                }
                cells
            })
            .collect();

        let mut out = String::new();
        write_table_row(&mut out, &TABLE_HEADERS, &widths, &TABLE_RIGHT_ALIGN);

        // Separator row: `---` for left-aligned, `---:` for right-aligned.
        out.push('|');
        for (i, &w) in widths.iter().enumerate() {
            out.push(' ');
            if TABLE_RIGHT_ALIGN[i] {
                for _ in 0..w.saturating_sub(1) {
                    out.push('-');
                }
                out.push(':');
            } else {
                for _ in 0..w {
                    out.push('-');
                }
            }
            out.push_str(" |");
        }
        out.push('\n');

        for row in &formatted_rows {
            let refs = [
                row[0].as_str(),
                row[1].as_str(),
                row[2].as_str(),
                row[3].as_str(),
                row[4].as_str(),
                row[5].as_str(),
                row[6].as_str(),
                row[7].as_str(),
                row[8].as_str(),
                row[9].as_str(),
            ];
            write_table_row(&mut out, &refs, &widths, &TABLE_RIGHT_ALIGN);
        }

        out
    }

    /// Serialize the aggregated profile summary as a structured
    /// [`serde_json::Value`].
    ///
    /// Large `u128` cost counters that fit in `u64` are emitted as JSON
    /// numbers; values exceeding `u64::MAX` fall back to decimal strings so
    /// serialization never panics.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let circuits: Vec<serde_json::Value> = self
            .summary()
            .into_iter()
            .map(|p| {
                serde_json::json!({
                    "contract": p.contract,
                    "circuit": p.circuit,
                    "calls": p.calls,
                    "failures": p.failures,
                    "min_us": p.min_us,
                    "avg_us": p.avg_us,
                    "p95_us": p.p95_us,
                    "max_us": p.max_us,
                    "avg_public_ops": p.avg_public_ops,
                    "avg_popeq_reads": p.avg_popeq_reads,
                    "avg_private_outputs": p.avg_private_outputs,
                    "avg_emitted_events": p.avg_emitted_events,
                    "avg_compute_time": u128_to_json(p.avg_compute_time),
                    "avg_read_time": u128_to_json(p.avg_read_time),
                    "avg_bytes_written": u128_to_json(p.avg_bytes_written),
                    "avg_bytes_deleted": u128_to_json(p.avg_bytes_deleted),
                    "zkir_instructions": p.zkir_instructions,
                    "halo2_k": p.halo2_k,
                })
            })
            .collect();

        serde_json::json!({
            "total_calls": self.total_calls(),
            "total_failures": self.total_failures(),
            "circuits": circuits,
        })
    }
}

const TABLE_HEADERS: [&str; 10] = [
    "Contract",
    "Circuit",
    "Calls",
    "Avg µs",
    "p95 µs",
    "Pub Ops",
    "Popeqs",
    "Priv",
    "ZKIR Instrs",
    "Halo2 k",
];

const TABLE_RIGHT_ALIGN: [bool; 10] =
    [false, false, true, true, true, true, true, true, true, true];

fn duration_to_us(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn usize_to_u128(value: usize) -> u128 {
    u128::try_from(value).unwrap_or(u128::MAX)
}

fn mean_usize(sum: u128, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    usize::try_from(sum / usize_to_u128(count)).unwrap_or(usize::MAX)
}

fn mean_u128(sum: u128, count: usize) -> u128 {
    if count == 0 {
        return 0;
    }
    sum / usize_to_u128(count)
}

fn percentile_u64(sorted: &[u64], pct: u128) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = usize_to_u128(sorted.len())
        .saturating_mul(pct)
        .div_ceil(100);
    let idx = usize::try_from(rank.saturating_sub(1))
        .unwrap_or(sorted.len() - 1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn aggregate_group(contract: &str, circuit: &str, group: &[&CallSample]) -> CircuitProfile {
    let calls = group.len();
    let mut failures = 0usize;
    let mut durations = Vec::with_capacity(calls);
    let mut total_us = 0u128;

    let mut ok_calls = 0usize;
    let mut sum_public_ops = 0u128;
    let mut sum_popeq_reads = 0u128;
    let mut sum_private_outputs = 0u128;
    let mut sum_emitted_events = 0u128;
    let mut sum_compute_time = 0u128;
    let mut sum_read_time = 0u128;
    let mut sum_bytes_written = 0u128;
    let mut sum_bytes_deleted = 0u128;

    let mut zkir_instructions = None;
    let mut halo2_k = None;

    for sample in group {
        durations.push(sample.duration_us);
        total_us = total_us.saturating_add(u128::from(sample.duration_us));

        if sample.succeeded {
            ok_calls += 1;
            sum_public_ops =
                sum_public_ops.saturating_add(usize_to_u128(sample.public_transcript_ops));
            sum_popeq_reads = sum_popeq_reads.saturating_add(usize_to_u128(sample.popeq_reads));
            sum_private_outputs = sum_private_outputs
                .saturating_add(usize_to_u128(sample.private_transcript_outputs));
            sum_emitted_events =
                sum_emitted_events.saturating_add(usize_to_u128(sample.emitted_events));
            sum_compute_time = sum_compute_time.saturating_add(sample.compute_time);
            sum_read_time = sum_read_time.saturating_add(sample.read_time);
            sum_bytes_written = sum_bytes_written.saturating_add(sample.bytes_written);
            sum_bytes_deleted = sum_bytes_deleted.saturating_add(sample.bytes_deleted);
        } else {
            failures += 1;
        }

        if let Some(instrs) = sample.zkir_instructions {
            zkir_instructions = Some(instrs);
        }
        if let Some(k) = sample.halo2_k {
            halo2_k = Some(k);
        }
    }

    durations.sort_unstable();
    let min_us = durations.first().copied().unwrap_or(0);
    let max_us = durations.last().copied().unwrap_or(0);
    let avg_us = if calls == 0 {
        0
    } else {
        u64::try_from(total_us / usize_to_u128(calls)).unwrap_or(u64::MAX)
    };
    let p95_us = percentile_u64(&durations, 95);

    CircuitProfile {
        contract: contract.to_owned(),
        circuit: circuit.to_owned(),
        calls,
        failures,
        min_us,
        avg_us,
        p95_us,
        max_us,
        avg_public_ops: mean_usize(sum_public_ops, ok_calls),
        avg_popeq_reads: mean_usize(sum_popeq_reads, ok_calls),
        avg_private_outputs: mean_usize(sum_private_outputs, ok_calls),
        avg_emitted_events: mean_usize(sum_emitted_events, ok_calls),
        avg_compute_time: mean_u128(sum_compute_time, ok_calls),
        avg_read_time: mean_u128(sum_read_time, ok_calls),
        avg_bytes_written: mean_u128(sum_bytes_written, ok_calls),
        avg_bytes_deleted: mean_u128(sum_bytes_deleted, ok_calls),
        zkir_instructions,
        halo2_k,
    }
}

fn write_table_row(
    out: &mut String,
    cells: &[&str; 10],
    widths: &[usize; 10],
    right_align: &[bool; 10],
) {
    out.push('|');
    for i in 0..10 {
        let cell = cells[i];
        let pad = widths[i].saturating_sub(cell.chars().count());
        out.push(' ');
        if right_align[i] {
            for _ in 0..pad {
                out.push(' ');
            }
            let _ = write!(out, "{cell}");
        } else {
            let _ = write!(out, "{cell}");
            for _ in 0..pad {
                out.push(' ');
            }
        }
        out.push_str(" |");
    }
    out.push('\n');
}

fn u128_to_json(value: u128) -> serde_json::Value {
    match u64::try_from(value) {
        Ok(v) => serde_json::Value::Number(v.into()),
        Err(_) => serde_json::Value::String(value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use moonproof_ledger::base_crypto::cost_model::CostDuration;
    use moonproof_ledger::base_crypto::fab::AlignedValue;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::coin_structure::contract::ContractAddress;
    use moonproof_ledger::onchain_runtime::context::Effects;
    use moonproof_ledger::onchain_runtime::ops::Op;
    use moonproof_ledger::onchain_runtime::state::{ContractState, StateValue};
    use moonproof_runtime::ir::interp::EmittedEvent;
    use moonproof_runtime::types::CoinPublicKey;
    use moonproof_runtime::zswap_local::CompactZswapLocalState;
    use moonproof_runtime_ir::RuntimeValue;

    fn empty_aligned() -> AlignedValue {
        AlignedValue::concat(std::iter::empty())
    }

    fn sample_execute_result(
        pub_ops: usize,
        popeqs: usize,
        priv_outs: usize,
        events: usize,
    ) -> ExecuteCircuitResult {
        let public_transcript = (0..pub_ops).map(|_| Op::Size).collect();
        let popeq_read_results = (0..popeqs).map(|_| empty_aligned()).collect();
        let private_transcript_outputs = (0..priv_outs).map(|_| empty_aligned()).collect();
        let emitted_events = (0..events)
            .map(|i| EmittedEvent {
                contract_address: ContractAddress(HashOutput([0x11u8; 32])),
                version: 1,
                tag: u32::try_from(i).unwrap_or(0),
                value: StateValue::Null,
            })
            .collect();

        ExecuteCircuitResult {
            effects: Effects::default(),
            next_contract_state: ContractState::default(),
            next_private_state: RuntimeValue::Null,
            next_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
            emitted_events,
            input: empty_aligned(),
            output: empty_aligned(),
            result: RuntimeValue::Null,
            public_transcript,
            private_transcript_outputs,
            popeq_read_results,
            trace: None,
        }
    }

    #[test]
    fn empty_profiler_behaviour() {
        let profiler = SimProfiler::new();
        assert!(profiler.is_empty());
        assert_eq!(profiler.total_calls(), 0);
        assert_eq!(profiler.total_failures(), 0);
        assert_eq!(profiler.summary(), Vec::new());
        assert!(profiler.circuit_profile("Counter", "inc").is_none());
        assert_eq!(profiler.pretty_table(), "No circuit calls recorded.");

        let json = profiler.to_json();
        assert_eq!(json["total_calls"], 0);
        assert_eq!(json["total_failures"], 0);
        assert_eq!(json["circuits"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn record_result_and_running_cost_extracts_exact_fields() {
        let mut profiler = SimProfiler::new();
        let res = sample_execute_result(7, 3, 2, 4);
        let cost = RunningCost {
            read_time: CostDuration::from_picoseconds(12_500),
            compute_time: CostDuration::from_picoseconds(48_000),
            bytes_written: 1_024,
            bytes_deleted: 256,
        };

        profiler.record_result_with_cost(
            "Vault",
            "deposit",
            Duration::from_micros(320),
            &res,
            Some(&cost),
            Some(2_048),
            Some(12),
        );

        assert_eq!(profiler.total_calls(), 1);
        assert_eq!(profiler.total_failures(), 0);

        let profile = profiler
            .circuit_profile("Vault", "deposit")
            .expect("profile should exist");
        assert_eq!(profile.calls, 1);
        assert_eq!(profile.failures, 0);
        assert_eq!(profile.min_us, 320);
        assert_eq!(profile.avg_us, 320);
        assert_eq!(profile.p95_us, 320);
        assert_eq!(profile.max_us, 320);
        assert_eq!(profile.avg_public_ops, 7);
        assert_eq!(profile.avg_popeq_reads, 3);
        assert_eq!(profile.avg_private_outputs, 2);
        assert_eq!(profile.avg_emitted_events, 4);
        assert_eq!(profile.avg_compute_time, 48_000);
        assert_eq!(profile.avg_read_time, 12_500);
        assert_eq!(profile.avg_bytes_written, 1_024);
        assert_eq!(profile.avg_bytes_deleted, 256);
        assert_eq!(profile.zkir_instructions, Some(2_048));
        assert_eq!(profile.halo2_k, Some(12));
    }

    #[test]
    fn record_result_without_cost_defaults_cost_dimensions_to_zero() {
        let mut profiler = SimProfiler::new();
        let res = sample_execute_result(5, 2, 1, 0);

        profiler.record_result(
            "Counter",
            "increment",
            Duration::from_micros(85),
            &res,
            Some(420),
            Some(10),
        );

        let profile = profiler
            .circuit_profile("Counter", "increment")
            .expect("profile should exist");
        assert_eq!(profile.avg_public_ops, 5);
        assert_eq!(profile.avg_popeq_reads, 2);
        assert_eq!(profile.avg_private_outputs, 1);
        assert_eq!(profile.avg_compute_time, 0);
        assert_eq!(profile.avg_read_time, 0);
        assert_eq!(profile.avg_bytes_written, 0);
        assert_eq!(profile.avg_bytes_deleted, 0);
        assert_eq!(profile.zkir_instructions, Some(420));
        assert_eq!(profile.halo2_k, Some(10));
    }

    #[test]
    fn summary_is_deterministically_sorted_and_aggregates_percentiles() {
        let mut profiler = SimProfiler::new();

        // Insert out of alphabetical order across contracts and circuits.
        for us in (1u64..=20).rev() {
            profiler.record_sample(CallSample {
                contract: "Zeta".to_owned(),
                circuit: "transfer".to_owned(),
                duration_us: us * 10,
                public_transcript_ops: 10,
                popeq_reads: 4,
                private_transcript_outputs: 2,
                emitted_events: 1,
                compute_time: 1_000,
                read_time: 500,
                bytes_written: 64,
                bytes_deleted: 16,
                zkir_instructions: Some(900),
                halo2_k: Some(11),
                succeeded: true,
            });
        }
        profiler.record_failure("Zeta", "transfer", Duration::from_micros(500));

        profiler.record_sample(CallSample {
            contract: "Alpha".to_owned(),
            circuit: "mint".to_owned(),
            duration_us: 100,
            public_transcript_ops: 6,
            popeq_reads: 1,
            private_transcript_outputs: 0,
            emitted_events: 1,
            compute_time: 2_000,
            read_time: 200,
            bytes_written: 128,
            bytes_deleted: 0,
            zkir_instructions: None,
            halo2_k: None,
            succeeded: true,
        });
        profiler.record_sample(CallSample {
            contract: "Alpha".to_owned(),
            circuit: "burn".to_owned(),
            duration_us: 50,
            public_transcript_ops: 4,
            popeq_reads: 2,
            private_transcript_outputs: 1,
            emitted_events: 0,
            compute_time: 1_500,
            read_time: 300,
            bytes_written: 32,
            bytes_deleted: 64,
            zkir_instructions: Some(300),
            halo2_k: Some(9),
            succeeded: true,
        });

        let summary = profiler.summary();
        let keys: Vec<(&str, &str)> = summary
            .iter()
            .map(|p| (p.contract.as_str(), p.circuit.as_str()))
            .collect();
        assert_eq!(
            keys,
            vec![("Alpha", "burn"), ("Alpha", "mint"), ("Zeta", "transfer")]
        );

        let zeta = &summary[2];
        assert_eq!(zeta.calls, 21);
        assert_eq!(zeta.failures, 1);
        assert_eq!(zeta.min_us, 10);
        assert_eq!(zeta.max_us, 500);
        // 21 sorted durations: [10, 20, ..., 200, 500]; ceil(21 * 95 / 100) = 20 -> idx 19 -> 200.
        assert_eq!(zeta.p95_us, 200);
        // Mean duration across all 21 calls: (2100 + 500) / 21 = 123.
        assert_eq!(zeta.avg_us, 123);
        // Transcript/cost averages reflect the 20 successful calls (not diluted by the failure).
        assert_eq!(zeta.avg_public_ops, 10);
        assert_eq!(zeta.avg_popeq_reads, 4);
        assert_eq!(zeta.avg_private_outputs, 2);
        assert_eq!(zeta.avg_compute_time, 1_000);
        assert_eq!(zeta.avg_bytes_written, 64);
        // Static ZK metadata survives trailing failures that have None.
        assert_eq!(zeta.zkir_instructions, Some(900));
        assert_eq!(zeta.halo2_k, Some(11));
    }

    #[test]
    fn all_failed_circuit_reports_zero_transcript_and_cost_averages() {
        let mut profiler = SimProfiler::new();
        profiler.record_failure("Auth", "verify", Duration::from_micros(40));
        profiler.record_failure("Auth", "verify", Duration::from_micros(80));

        let profile = profiler
            .circuit_profile("Auth", "verify")
            .expect("profile should exist");
        assert_eq!(profile.calls, 2);
        assert_eq!(profile.failures, 2);
        assert_eq!(profile.min_us, 40);
        assert_eq!(profile.avg_us, 60);
        assert_eq!(profile.p95_us, 80);
        assert_eq!(profile.max_us, 80);
        assert_eq!(profile.avg_public_ops, 0);
        assert_eq!(profile.avg_popeq_reads, 0);
        assert_eq!(profile.avg_private_outputs, 0);
        assert_eq!(profile.avg_compute_time, 0);
        assert_eq!(profile.avg_bytes_written, 0);
        assert_eq!(profile.zkir_instructions, None);
        assert_eq!(profile.halo2_k, None);
    }

    #[test]
    fn pretty_table_has_aligned_columns_and_expected_headers() {
        let mut profiler = SimProfiler::new();
        profiler.record_sample(CallSample {
            contract: "Counter".to_owned(),
            circuit: "increment".to_owned(),
            duration_us: 120,
            public_transcript_ops: 6,
            popeq_reads: 2,
            private_transcript_outputs: 1,
            emitted_events: 0,
            compute_time: 100,
            read_time: 50,
            bytes_written: 32,
            bytes_deleted: 0,
            zkir_instructions: Some(640),
            halo2_k: Some(10),
            succeeded: true,
        });
        profiler.record_sample(CallSample {
            contract: "Vault".to_owned(),
            circuit: "withdraw".to_owned(),
            duration_us: 1_500,
            public_transcript_ops: 18,
            popeq_reads: 5,
            private_transcript_outputs: 3,
            emitted_events: 2,
            compute_time: 9_000,
            read_time: 3_000,
            bytes_written: 256,
            bytes_deleted: 64,
            zkir_instructions: None,
            halo2_k: None,
            succeeded: true,
        });

        let table = profiler.pretty_table();
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 4, "header + separator + 2 data rows:\n{table}");

        // Every line must have identical character display width and aligned `|` pipes.
        let expected_len = lines[0].chars().count();
        let expected_pipes: Vec<usize> = lines[0]
            .chars()
            .enumerate()
            .filter_map(|(idx, ch)| (ch == '|').then_some(idx))
            .collect();
        for line in &lines {
            assert_eq!(
                line.chars().count(),
                expected_len,
                "misaligned line width in:\n{table}"
            );
            let pipes: Vec<usize> = line
                .chars()
                .enumerate()
                .filter_map(|(idx, ch)| (ch == '|').then_some(idx))
                .collect();
            assert_eq!(
                pipes, expected_pipes,
                "misaligned pipe columns in:\n{table}"
            );
        }

        assert!(lines[0].contains("Contract"));
        assert!(lines[0].contains("Circuit"));
        assert!(lines[0].contains("Calls"));
        assert!(lines[0].contains("Avg µs"));
        assert!(lines[0].contains("p95 µs"));
        assert!(lines[0].contains("Pub Ops"));
        assert!(lines[0].contains("Popeqs"));
        assert!(lines[0].contains("Priv"));
        assert!(lines[0].contains("ZKIR Instrs"));
        assert!(lines[0].contains("Halo2 k"));

        assert!(lines[2].contains("Counter"));
        assert!(lines[2].contains("640"));
        assert!(lines[2].contains("10"));
        assert!(lines[3].contains("Vault"));
        assert!(lines[3].contains(" - |"));
    }

    #[test]
    fn to_json_and_clear_roundtrip() {
        let mut profiler = SimProfiler::new();
        profiler.record_sample(CallSample {
            contract: "Token".to_owned(),
            circuit: "mint".to_owned(),
            duration_us: 250,
            public_transcript_ops: 9,
            popeq_reads: 3,
            private_transcript_outputs: 1,
            emitted_events: 2,
            compute_time: u128::from(u64::MAX) + 7,
            read_time: 750,
            bytes_written: 512,
            bytes_deleted: 128,
            zkir_instructions: Some(1_024),
            halo2_k: Some(11),
            succeeded: true,
        });

        let json = profiler.to_json();
        assert_eq!(json["total_calls"], 1);
        assert_eq!(json["total_failures"], 0);
        let row = &json["circuits"][0];
        assert_eq!(row["contract"], "Token");
        assert_eq!(row["circuit"], "mint");
        assert_eq!(row["avg_public_ops"], 9);
        assert_eq!(row["avg_read_time"], 750);
        assert_eq!(row["avg_bytes_written"], 512);
        assert_eq!(row["avg_bytes_deleted"], 128);
        // Oversized u128 gracefully serializes as a decimal string without panicking.
        assert_eq!(
            row["avg_compute_time"],
            (u128::from(u64::MAX) + 7).to_string()
        );
        assert_eq!(row["zkir_instructions"], 1_024);
        assert_eq!(row["halo2_k"], 11);

        profiler.clear();
        assert!(profiler.is_empty());
        assert_eq!(profiler.total_calls(), 0);
        assert_eq!(profiler.summary(), Vec::new());
    }
}
