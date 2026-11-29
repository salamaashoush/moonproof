# RFC 0011: Circuit Cost, Block-Budget & DUST Profiler (`moonproof snapshot`)

| Field | Value |
|---|---|
| Status | Implemented |
| Created | 2026-11-27 |
| Related | `crates/prover`, `crates/contracts/src/incremental_deploy.rs`, `crates/wallet/src/facade/transfer.rs`, `crates/cli` |

---

## 1. Motivation & Ecosystem Research

Building production Compact contracts on Midnight exposes three failure modes that do not exist in EVM/Solana toolchains — and that currently surface only **late** (at deploy time or in browser/mobile UX testing):

1. **Power-of-2 Halo2 `k` cliffs:** Every Compact circuit compiles to a ZKIR v2 or v3 constraint system whose proving domain size is $2^k$ rows. Crossing from $2^{14}$ to $2^{15}$ rows (even by a single constraint!) immediately **doubles** client-side proving latency, SRS download size, prover key size, and peak RAM on web/mobile wallets. Developers importing OpenZeppelin Compact modules (`Ownable`, `Pausable`, `FungibleToken`) have no visibility into how close each circuit is to a `k` cliff (`rows / 2^k`).
2. **Midnight's 5-dimensional per-transaction block-weight limit:** As documented in `crates/contracts/src/incremental_deploy.rs`, `midnight-node` does not price transactions by a single scalar "gas" number. Every transaction is priced by the ledger into a 5-dimensional `SyntheticCost` vector:
   - `read_time` (picoseconds)
   - `compute_time` (picoseconds)
   - `block_usage` (bytes)
   - `bytes_written` (bytes)
   - `bytes_churned` (bytes)
   
   A single normal transaction may consume at most `NORMAL_TRANSACTION_SHARE_PPM` (~63.99% of `LedgerParameters.limits.block_limits` after deducting 10% block initialization, 1% pallet size weight, and `ExtrinsicBaseWeight`), AND at most `min(transaction_byte_limit, NODE_TRANSACTION_BYTE_LIMIT)`. Large contracts (like OwlID's registries or multi-module OpenZeppelin contracts) exceed one of these dimensions long before approaching the 1 MiB byte cap, forcing incremental deploy (`1 deploy + N maintenance passes`).
3. **DUST fee regressions:** `Transaction::fees_with_margin(&params, FEE_BLOCKS_MARGIN)` prices a transaction's real DUST cost in atomic Specks against `LedgerParameters.fee_prices`. Today, teams cannot tell in CI whether a PR increased deploy or circuit-call DUST fees, grew verifier keys, pushed a contract from 1-tx deploy to 2-tx incremental deploy, or bumped a circuit's `k`.

### Why Existing Tools Do Not Solve This
- `compactc` emits `.zkir` / `.bzkir` and `keys/*.{prover,verifier}` silently with no summary table, no `k` headroom, no opcode hotspot breakdown, and no ledger cost analysis.
- `moonproof contract inspect` shows circuit/ledger/witness signatures and manifest file counts, not ZK constraints, block-budget utilization, or DUST pricing.
- Upstream Midnight has no `forge snapshot` equivalent.

---

## 2. Design Principles (Zero Fake Heuristics)

1. **Every number comes from the real Midnight stack — zero invented formulas:**
   - `k`, `rows`, and ZKIR version come from `moonproof_prover::VersionedIr::{k, rows, major}` (supporting both ZKIR v2 and v3).
   - Opcode histograms (`impact`, `persistent_hash`, `constrain_bits`, `ec_mul`, `private_input`, etc.) and public input/output counts come from parsing the actual `.zkir` JSON when present alongside `.bzkir`.
   - Deploy transaction byte size and 5D `SyntheticCost` come from `moonproof_contracts::measure_deploy_tx` (which calls `tx.cost(&params, true)`).
   - Per-tx block-budget percentages and incremental pass count come from `moonproof_contracts::{TransactionBudget, plan_deploy}`.
   - DUST fee in Specks comes from `tx.fees_with_margin(&params, margin)` (the exact same ledger method `moonproof_wallet::balance_dust_fee` calls).
2. **Deterministic offline CI baseline by default, live network pricing on demand:**
   - Default (offline): prices against `moonproof_ledger::ledger::structure::INITIAL_PARAMETERS` (zero network I/O, 100% deterministic across machines and CI runs).
   - Live pricing (`--network <name>`): fetches the latest block's `LedgerParameters` via `moonproof_indexer_client` so developers can check exact current mainnet/preprod/localdev DUST cost and live limits.
3. **Single-home library ownership:**
   - Pure profiling library lives in `crates/contracts/src/profile.rs` (reusing `incremental_deploy::{TransactionBudget, measure_deploy_tx, plan_deploy, TxMeasure}` and `moonproof_prover::{parse_zkir_tagged, parse_zkir_json, VersionedIr}` — no duplicate cost math in `crates/cli`!).
   - `crates/cli/src/commands/snapshot.rs` is a thin CLI presentation + `.moonproof-snapshot` I/O wrapper.

---

## 3. Data Model

### 3.1 Per-Circuit ZK Profile (`CircuitProfile`)

```rust
pub struct CircuitProfile {
    pub name: String,
    pub zkir_version: u8,                 // 2 or 3
    pub k: u8,                            // Halo2 log2 domain size
    pub domain_size: u64,                 // 2^k
    pub rows: usize,                      // VersionedIr::rows()
    pub headroom_rows: u64,               // 2^k - rows (distance to next k cliff)
    pub utilization_bps: u32,             // rows / 2^k in basis points (0..=10_000)
    pub near_cliff: bool,                 // true when utilization_bps >= 8_500 (85%)
    pub prover_key_bytes: u64,            // keys/<name>.prover
    pub verifier_key_bytes: u64,          // keys/<name>.verifier
    pub bzkir_bytes: u64,                 // zkir/<name>.bzkir
    pub public_inputs: Option<usize>,     // from <name>.zkir JSON if present
    pub public_outputs: Option<usize>,    // from <name>.zkir JSON if present
    pub instruction_count: Option<usize>, // total ZKIR instructions
    pub opcode_histogram: BTreeMap<String, usize>, // top opcodes (optional in --verbose / JSON)
    pub prove_time_ms: Option<u64>,       // populated only when `--prove` is passed
}
```

### 3.2 Deploy & Block-Budget Profile (`DeployProfile`)

Computed using `measure_deploy_tx` + `TransactionBudget::new(&params, max_tx_bytes)` + `tx.fees_with_margin(&params, 0)`:

```rust
pub struct CostDimension {
    pub used: u64,
    pub limit: u64,
    pub pct_bps: u32, // basis points of per-tx node cap
}

pub struct DeployProfile {
    pub params_source: String,            // "initial-parameters" or "network:<name>@height:<h>"
    pub single_shot_fits: bool,
    pub total_transactions: usize,        // 1 if single-shot fits, else 1 + maintenance_batches
    pub maintenance_passes: usize,
    pub tx_bytes: CostDimension,
    pub read_time_ps: CostDimension,
    pub compute_time_ps: CostDimension,
    pub block_usage: CostDimension,
    pub bytes_written: CostDimension,
    pub bytes_churned: CostDimension,
    pub bottleneck_dimension: String,     // highest pct_bps dimension
    pub estimated_dust_specks: u128,      // exact `tx.fees_with_margin(&params, 0)`
    pub estimated_dust_with_margin_specks: u128, // exact `tx.fees_with_margin(&params, 5)`
}
```

**Important edge case (contracts with required constructor args):**
- If a contract declares constructor arguments, `profile_contract` looks up `[contracts.<name>.constructor_args]` from `moonproof.toml` (using dummy deterministic 32-byte sentinels for `@wallet` / `@contract:*` so profiling works offline without unlocking a keystore!).
- If constructor args cannot be synthesized (e.g., standalone `--dir` with non-empty constructor and no `moonproof.toml`), `deploy_profile` is cleanly reported as `None` (with an explicit note) while per-circuit ZK profiling still succeeds 100%.

### 3.3 Snapshot File Format (`.moonproof-snapshot`)

Stored as deterministic, pretty-printed JSON (sorted `BTreeMap` keys so git diffs are minimal and reviewable):

```json
{
  "schema_version": 1,
  "ledger_era": "ledger9",
  "contracts": {
    "counter": {
      "circuits": {
        "increment": {
          "zkir_version": 3,
          "k": 10,
          "rows": 312,
          "utilization_bps": 3046,
          "prover_key_bytes": 58166,
          "verifier_key_bytes": 1353,
          "bzkir_bytes": 102
        }
      },
      "deploy": {
        "single_shot_fits": true,
        "total_transactions": 1,
        "tx_bytes": 4820,
        "read_time_ps": 12000000,
        "compute_time_ps": 84000000,
        "block_usage": 4820,
        "bytes_written": 1520,
        "bytes_churned": 0,
        "estimated_dust_specks": "184290100"
      }
    }
  }
}
```

---

## 4. CLI Surface

```bash
# Profile all contracts in moonproof.toml and write .moonproof-snapshot
moonproof snapshot

# Profile a single contract or raw compiled output directory
moonproof snapshot --contract vault
moonproof snapshot --dir managed/vault

# Include per-opcode ZKIR hotspot breakdown (e.g. persistent_hash vs constrain_bits)
moonproof snapshot --opcodes

# Price against live network LedgerParameters instead of offline INITIAL_PARAMETERS
moonproof snapshot --network preprod

# Compare current build against committed .moonproof-snapshot without overwriting
moonproof snapshot --diff

# CI regression gate: exit non-zero if ANY circuit:
#   - increased Halo2 `k`
#   - crossed from single-shot deploy into incremental passes (or increased pass count)
#   - exceeded `--max-row-growth-pct <N>` (default: 0)
#   - exceeded `--max-dust-growth-pct <N>` (default: unlimited unless specified)
moonproof snapshot --check
moonproof snapshot --check --max-row-growth-pct 5

# Machine-readable JSON for dashboards / PR comment bots
moonproof snapshot --json
```

### Example Human Output

```text
Contract: predicate_registry (ledger9, params: INITIAL_PARAMETERS)

Circuits (14):
  circuit               zkir   k    rows / 2^k       util    headroom    pk       vk
  attestAgeGte          v3    14   14,210 / 16,384   86.7% !  2,174    1.42 MB   2.8 KB
  attestAgeRange        v3    15   18,904 / 32,768   57.7%   13,864    2.81 MB   3.1 KB
  ...
  (! = >=85% of 2^k domain; close to next k cliff)

Deploy Budget (single-shot vs incremental):
  Fits single tx : NO -> requires 2 transactions (1 deploy + 1 maintenance pass)
  Bottleneck     : bytes_written (118.4% of per-tx node cap)
  tx_bytes       :  41,280 / 786,421 B   ( 5.2%)
  compute_time   :  241.2 ms / 1,279 ms  (18.8%)
  read_time      :   38.0 ms / 1,279 ms  ( 3.0%)
  bytes_written  :  44,120 /  37,260 B  (118.4% EXCEEDED)
  Deploy DUST    : 0.00412 DUST (4,120,000,000 Specks, 0-block margin)
```

---

## 5. Verification Plan

1. **Real fixture unit tests in `crates/contracts`:**
   - Profile `counter`, `registry`, `mint`, `vault`, and `predicate_registry` from `crates/test-fixtures/contracts/`.
   - Assert exact `k`, `rows`, `verifier_key_bytes`, `prover_key_bytes`, non-zero real `SyntheticCost` dimensions from `tx.cost(&INITIAL_PARAMETERS, true)`, and non-zero real `estimated_dust_specks` from `tx.fees_with_margin(&INITIAL_PARAMETERS, 0)`.
   - Assert `predicate_registry` (or a synthetic tight `--max-tx-bytes` budget) accurately reports `single_shot_fits = false` and `total_transactions > 1`, matching `plan_deploy`!
   - Assert `.zkir` opcode histogram parser matches actual instruction counts in `counter/zkir/increment.zkir`.
2. **Regression gate tests in `crates/contracts` + `crates/cli`:**
   - `diff_snapshots` catches `k` increase (`+1`), row growth past `max_row_growth_pct`, and deploy `total_transactions` increase.
   - `diff_snapshots` allows improvements (`-k`, `-rows`, `-dust`) and within-tolerance changes.
   - Snapshot JSON round-trip determinism (identical bytes across two runs).
3. **Real-world smoke test against OwlID** (`../OwlID` contracts: `identity_registry`, `predicate_registry`, `trust_registry`): verify `moonproof snapshot` reports real `k`, real cliff warnings, and real incremental-deploy pass counts matching what OwlID actually needs on preprod!

---

## 6. Explicit Non-Goals (For RFC 0011)

- Live per-circuit call execution profiling with user witnesses (follow-up extension hooking into `moonproof test --profile` so real test calls report per-call `SyntheticCost` + DUST).
- Invented/heuristic gas numbers — if a transaction cannot be constructed (e.g. missing constructor args on a raw `--dir`), report `deploy: null` rather than fabricating an estimate.
