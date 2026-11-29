# RFC 0015: Sans-I/O Deploy Engine, Atomic Journal & CLI Structural Cleanup

| Field | Value |
|---|---|
| Status | Implemented |
| Created | 2026-11-30 |
| Related | `crates/config/src/{paths.rs,resolver.rs}`, `crates/session/src/{deployments.rs,deploy.rs}`, `crates/cli/src/commands/{deploy.rs,contract/call.rs,codegen.rs,prove/warm.rs,profile.rs}`, `crates/contracts/src/profile.rs` |

---

## 1. Problem Statement (Audit Findings)

Auditing `crates/cli`, `crates/session`, and `crates/config` uncovered several real architectural issues and bugs:
1. **Non-atomic deployment cache writes (`crates/session/src/deployments.rs`)**: `write_cache` uses bare `std::fs::write`, risking corruption/truncation of `.moonproof/deployments/<network>.toml` on crash or `kill -9`.
2. **Missing dependency-failure gating (`crates/cli/src/commands/deploy.rs`)**: When contract `A` fails to deploy, `deploy_all_targets` continues attempting to deploy dependent contract `B` (`depends_on = ["A"]`), submitting doomed transactions or failing with opaque missing-address errors.
3. **Intertwined deploy state machine (`crates/cli/src/commands/deploy.rs`, 1,702 lines)**: Pure target resolution, transitive dependency closure, plan hashing, cache/journal reconciliation, dust-retry policy, and wallet-resync scheduling live inline inside the async CLI command instead of a reusable, unit-testable sans-I/O state machine in `crates/session`.
4. **Silently dropped `--wait` flags**: Both `commands/deploy.rs` (`let _ = args.wait;`) and `commands/contract/call.rs` ignore `--wait`, even though `NodeClientMidnightProvider::with_wait_stage(SubmissionStage)` already supports it.
5. **Widespread helper duplication**:
   - `project_root` resolution (`cfg.project_path.as_ref().and_then(...).unwrap_or_else(|| current_dir().expect(...))`) is copy-pasted 20+ times across `crates/cli` and `crates/session`.
   - `contract_output_dir` and `locate_runtime_ir` are duplicated across `commands/deploy.rs`, `commands/codegen.rs`, `commands/prove/warm.rs`, and `crates/contracts/src/profile.rs`.
   - `deploy.rs` retains a dead `trait IrExecutableExt { unreachable!() }` even though `IrExecutable` already implements `Clone`.

---

## 2. Design

### 2.1 Canonical Path & Project-Root Helpers (`crates/config`)

- `ResolvedConfig::project_root(&self) -> Result<PathBuf>` in `crates/config/src/resolver.rs`.
- `moonproof_config::paths::contract_output_dir(project_root, name, section)` and `moonproof_config::paths::locate_runtime_ir(contract_dir)` in `crates/config/src/paths.rs`.
- Replace all duplicate definitions across `crates/contracts`, `crates/session`, and `crates/cli`.

### 2.2 Crash-Safe Atomic Cache/Journal Persistence (`crates/session/src/deployments.rs`)

- Upgrade `write_cache` to write into a sibling temp file (`<file>.tmp.<pid>.<counter>`), `sync_all`, and atomically `std::fs::rename` onto `.moonproof/deployments/<network>.toml` — keeping the single existing TOML file format with crash safety.

### 2.3 Pure Sans-I/O Deploy State Machine (`crates/session/src/deploy.rs`)

- Move pure deploy orchestration into `moonproof_session::deploy`:
  - `resolve_targets(all, requested)` — validates explicit names and `depends_on` edges, computes transitive closure, topologically sorts.
  - `DeployPlan`, `PlanCacheState`, `build_deploy_plan`, `raw_constructor_args_json`, `toml_to_json`, `toml_to_runtime`.
  - `ReconcileDecision`, `reconcile_contract`.
  - `DeployMachine`:
    - Pure state machine driven by `next_action(&mut self) -> DeployAction` (`Skip`, `SkipBlockedByDependency`, `Deploy { needs_wallet_resync, attempt }`, `RetryAfterDustBackoff`, `Done(DeploySummary)`).
    - Records transitions via pure methods (`mark_step`, `mark_deployed`, `mark_failed`) returning atomic cache/journal updates.
    - Enforces **transitive dependency-failure gating**: if `token` fails, `market` and `router` are cleanly marked skipped-blocked without submitting doomed transactions.
    - Handles `--resume`, `--force`, preflight divergence detection, dust-accrual retries, and wallet resync tracking.

### 2.4 Thin CLI Adapter & Real `--wait` Plumbing (`crates/cli`)

- Refactor `crates/cli/src/commands/deploy.rs` to drive `moonproof_session::deploy::DeployMachine`.
- Plumb `WaitMode` → `SubmissionStage` into `build_providers_with_callees` (`NodeClientMidnightProvider::with_wait_stage`) for both `moonproof deploy` and `moonproof contract call`.
- Remove dead `IrExecutableExt` (`unreachable!()`) and update `cli.rs` `LONG_ABOUT` ("9 languages").

---

## 3. Verification Plan

1. Pure unit tests in `crates/session/src/deploy.rs` covering every `DeployMachine` path: topological ordering, transitive dependency-failure gating, cache-hit skipping, diverged hash preflight, `--force`, `--resume`, dust-accrual retries + exhaustion, wallet resync scheduling, and atomic cache writes.
2. Existing + new `crates/cli` unit tests and `cargo clippy --all-targets -- -D warnings`.
3. `cargo xtask check-ledger-boundary`, `check-runtime-boundary`, and `check-debug-secrets`.
