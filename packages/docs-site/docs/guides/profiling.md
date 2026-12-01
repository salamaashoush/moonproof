# Circuit & DUST Profiling

On Midnight, ZK circuits scale in discrete power-of-two Halo2 domains (`2^k`), and deployment transactions must fit inside **five independent per-transaction block budget dimensions** (`tx_bytes`, `compute_time`, `read_time`, `block_usage`, `bytes_written`, `bytes_churned`). Crossing a `k` cliff by even 1 row doubles proving time and proving key size; exceeding `bytes_written` by 1 byte causes single-shot deployment to fail on-chain.

`moonproof profile` measures all of these accurately from real compiled ZKIR and ledger parameters — no invented heuristics, no Docker required.

## Running the profiler

```bash
# Profile every contract in moonproof.toml and write `.moonproof-profile`
moonproof profile

# Profile specific contract(s)
moonproof profile -c predicate_registry -c trust_registry

# Machine-readable JSON output
moonproof profile --json

# CI regression gate: diff current build against committed `.moonproof-profile`
moonproof profile --check
```

## Understanding the output

```text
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

- **`k` & `rows / 2^k`**: Exact Halo2 domain exponent and constraint row count extracted directly from ZKIR.
- **`util` & `headroom` (`!` marker)**: Flags any circuit at **≥ 85% utilization** of its `2^k` domain. In the example above, `attestAgeGte` sits at **99.8% (28 rows of headroom)** — adding one small check would push it from `k=14` (21.5 MB proving key) to `k=15` (43.0 MB proving key, ~2× slower proving).
- **Deploy Budget (`Fits single tx`)**: Simulates the exact deploy transaction against Midnight's `LedgerParameters` limits (`NORMAL_TRANSACTION_SHARE_PPM` across all 5 dimensions). When a contract exceeds `bytes_written` (or any other dimension), `moonproof profile` shows the exact bottleneck and how many incremental maintenance passes `moonproof deploy` will execute when `incremental = true` is set in `moonproof.toml`.
- **Deploy DUST**: Exact Speck/DUST cost at 0-block margin and with a 5-block fee-escalation safety margin.

## Snapshot regression gating in CI

1. Generate and commit your baseline:

```bash
moonproof profile
git add .moonproof-profile
```

2. Run `moonproof profile --check` in CI:

```bash
moonproof profile --check
```

`--check` prints a per-circuit delta (`k`, rows, deploy tx count, bytes, `bytes_written`, and DUST Specks) and fails non-zero if any circuit crosses a `k` cliff or violates configured regression tolerances (`--max-row-growth-pct`, `--max-dust-growth-pct`, `--allow-k-increase`, `--allow-pass-increase`).
