---
title: Circuit & DUST Profiling
description: Measure exact Halo2 k domains, 85% k-cliff headroom, per-opcode ZKIR histograms, 5D per-transaction block budgets, DUST fees, CI .moonproof-profile regressions, and live in-simulator SimProfiler telemetry.
---

# Circuit & DUST Profiling

On Midnight, ZK circuits scale in power-of-two Halo2 domains (`2^k`). Every deployment transaction must also fit inside **five independent per-transaction block budget dimensions** (`compute_time`, `read_time`, `block_usage`, `bytes_written`, and `bytes_churned`) plus the serialized `tx_bytes` cap. Crossing a `k` cliff by one row doubles proving time and proving key size. Exceeding `bytes_written` by one byte forces a multi-transaction deployment.

Moonproof ships both offline static profiling (`moonproof profile`) and live in-simulator telemetry (`SimProfiler`), backed directly by compiled ZKIR and Midnight `LedgerParameters`. Neither requires Docker.

## Running the CLI profiler

```bash title="Shell"
# Profile every contract in moonproof.toml and write `.moonproof-profile`
moonproof profile

# Profile specific contract(s) or a standalone compiled output directory
moonproof profile -c predicate_registry -c trust_registry
moonproof profile --dir managed/vault

# Include per-opcode ZKIR instruction histograms from .zkir files
moonproof profile --opcodes

# Price deploy budgets & DUST fees against live on-chain LedgerParameters
moonproof profile --network preprod

# Enforce a tighter per-transaction byte cap for incremental-deploy planning
moonproof profile --max-tx-bytes 28000

# Compare against a baseline without overwriting it (--diff) or use a custom baseline path (--file)
moonproof profile --diff
moonproof profile --file ci/baseline.profile --check

# Machine-readable JSON output
moonproof profile --json

# CI regression gate: diff current build against committed `.moonproof-profile`
moonproof profile --check
```

## Reading the profile report

```text title="moonproof profile output"
Contract: predicate_registry (ledger9, params: initial-parameters)

Circuits (14):
  circuit                 zkir   k           rows / 2^k     util   headroom         pk         vk
  attestAgeGte            v3    14      16,356 / 16,384   99.8%!         28   21.51 MB     2.1 KB
  attestAgeRange          v3    15      16,551 / 32,768   50.5%      16,217   43.01 MB     2.1 KB
  attestUniquePersonhood  v3    15      21,751 / 32,768   66.4%      11,017   43.01 MB     2.1 KB
  setTrustRegistry        v3     8            226 / 256   88.3%!         30   219.3 KB     1.3 KB
  (! = >=85% of 2^k domain; close to next k cliff)

Deploy Budget (single-shot vs incremental):
  Fits single tx : NO -> requires 2 transactions (1 deploy + 1 maintenance pass(es))
  Bottleneck     : bytes_written (101.4% of per-tx node cap)
  tx_bytes       :     26,102 /    786,421 B  (  3.3%)
  compute_time   :     1.98 ms /   639.9 ms (  0.3%)
  read_time      :     1.78 ms /   639.9 ms (  0.3%)
  block_usage    :     26,029 /    127,989 B  ( 20.3%)
  bytes_written  :     32,459 /     31,997 B  (101.4% EXCEEDED)
  bytes_churned  :      6,144 /    639,945 B  (  1.0%)
  Deploy DUST    : 7.842490000000002 DUST (7,842,490,000,000,002 Specks, 0-block margin, total across planned passes)
  With 5-blk mgn : 9.817729972896267 DUST (9,817,729,972,896,267 Specks)
Wrote profile to .moonproof-profile
```

### Key metrics explained

- **`k` and `rows / 2^k`:** Exact Halo2 domain exponent and constraint row count extracted directly from ZKIR. Pass `--opcodes` to break each circuit down by ZKIR opcode frequency so you can spot expensive operations (hashing, range checks, or curve multiplications).
- **`util` and `headroom` (`!` marker):** Flags any circuit at **85% or higher utilization** of its `2^k` domain. Above, `attestAgeGte` sits at **99.8% (28 rows left)**, so adding a single extra assertion pushes it from `k=14` (21.5 MB proving key) to `k=15` (43.0 MB proving key, roughly 2x slower proving).
- **Deploy Budget (`Fits single tx`):** Evaluates the exact deploy transaction against offline `INITIAL_PARAMETERS` (or live on-chain `LedgerParameters` when `--network <name>` is passed) across all 5 dimensions and any `--max-tx-bytes` cap. When a contract exceeds `bytes_written` (or any other cap), the report identifies the bottleneck and exact maintenance pass count used by `moonproof deploy` when `incremental = true`.
- **Deploy DUST:** Exact Speck and DUST fees at 0-block margin and with a 5-block fee-escalation safety buffer.

## Snapshot regression gating in CI

Commit the generated `.moonproof-profile` baseline (or a custom path via `--file`) and enforce regression checks on every pull request:

```bash title="Shell"
# 1. Record and commit your baseline
moonproof profile
git add .moonproof-profile

# 2. Preview deltas locally without touching the baseline file
moonproof profile --diff

# 3. Enforce in CI
moonproof profile --check
```

`moonproof profile --check` prints per-circuit deltas (`k`, rows, deploy transaction count, serialized bytes, `bytes_written`, and DUST Specks) and exits non-zero when a circuit crosses a `k` cliff or breaches tolerances (`--max-row-growth-pct`, `--max-dust-growth-pct`, `--allow-k-increase`, `--allow-pass-increase`).

## In-simulator 5D profiling (`SimProfiler`)

During simulator and invariant test runs, `SimWorld` and `Chain` automatically collect per-call 5D telemetry inside `SimProfiler`. Every simulated circuit invocation records:

- **Execution latency:** Wall-clock duration in microseconds (`duration_us`).
- **Transcript & state pressure:** `public_transcript_ops`, `popeq_reads`, `private_transcript_outputs`, and `emitted_events`.
- **Ledger `RunningCost` dimensions:** Modeled `compute_time` (ps), `read_time` (ps), `bytes_written`, and `bytes_deleted`.
- **Live ZK metadata (when `zkir_check` is enabled):** Exact `zkir_instructions` count and Halo2 domain parameter `halo2_k` compiled directly from `MoonIr` via `moonproof-zkir-compiler`.

### Querying `SimProfiler` from tests

Use the four profiler methods on `Chain` / `ContractChain` (projected uniformly across all 9 language SDKs):

| Method | Return type | Purpose |
| --- | --- | --- |
| `profiler_summary()` | `Vec<CircuitProfile>` | Structured per-`(contract, circuit)` aggregates (call counts, min/avg/max timing, transcript ops, `RunningCost`, optional `zkir_instructions` and `halo2_k`). |
| `profiler_table()` | `String` | Aligned Markdown/ASCII table ready to print in test logs or CI job summaries. |
| `profiler_json()` | `String` | Deterministic JSON report for custom assertions or benchmark tracking. |
| `reset_profiler()` | `()` | Clears accumulated samples between test stages (for example, after setup/fixtures and before measuring hot paths). |

```rust title="tests/profile_hot_path.rs"
// Discard fixture setup calls before measuring the hot path
chain.reset_profiler().await;

for _ in 0..10 {
    vault.deposit(100).await?;
}

// Print an aligned 5D table (including Halo2 k & ZKIR ops when zkir_check is enabled)
println!("{}", chain.profiler_table().await);

// Assert on structured CircuitProfile metrics
let summary = chain.profiler_summary().await;
let deposit = summary.iter().find(|row| row.circuit == "deposit").unwrap();
assert!(deposit.avg_bytes_written <= 4_096);
if let Some(k) = deposit.halo2_k {
    assert!(k <= 14, "deposit crossed k=14 cliff: k={k}");
}
```

:::tip
Enable `zkir_check` on your simulator chain to populate `halo2_k` and `zkir_instructions` automatically alongside live constraint verification. See the [Circuit Simulator & Invariants guide](/guides/simulator) for details.
:::
