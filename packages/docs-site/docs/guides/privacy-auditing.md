---
title: Privacy Auditing
description: Catch witness disclosure leaks, implicit control-flow leaks, weak commitment openings, and unconstrained witnesses with static MoonIr taint analysis (MP001–MP005) and dynamic transcript inspection.
---

# Privacy Auditing

Midnight contracts combine **private off-chain witnesses** with **public on-chain ledger state**. A single misplaced `disclose(...)`, arithmetic derivation, secret-dependent branch, or hardcoded commitment salt can expose user secrets on-chain permanently.

Moonproof runs **two complementary privacy layers** backed by the standalone zero-ledger `moonproof-privacy-audit` crate: static `MoonIr` taint analysis (checking every path, including untested branches) and dynamic runtime transcript inspection (verifying concrete witness bytes never appear in public outputs during simulation).

## Layer 1: Static `MoonIr` Taint Analysis (`moonproof audit`)

`moonproof audit` runs an inter-procedural fixed-point taint analyzer directly over `MoonIr` (from either `contract.mpir` or stock `contract/index.js` lifted in memory). Because `moonproof-privacy-audit` has zero ledger dependencies, the exact same analyzer powers the CLI, `moonproof lsp`, the browser playground (`playground-wasm`), and programmatic simulator checks across all 9 languages.

```bash title="Shell"
# Audit all contracts declared in moonproof.toml
moonproof audit

# Fail on medium severity or higher (default: high)
moonproof audit --fail-on medium

# Emit SARIF 2.1.0 for GitHub Code Scanning and IDE problem panels
moonproof audit --format sarif --out audit.sarif

# Machine-readable JSON output
moonproof audit --json

# Audit a single compiled contract directory or contract.mpir directly
moonproof audit --dir managed/vault
```

### Static audit rules (`MP001` – `MP005`)

| Rule | Severity | What it detects | How to fix |
| --- | --- | --- | --- |
| **`MP001`** | **HIGH** | **Direct witness disclosure:** A raw witness or private input flows directly into `disclose(...)`, a public ledger write, an emitted event, a cross-contract argument, or a public circuit return without cryptographic sanitization. | Hash (`persistentHash`) or commit (`persistentCommit`) with witness randomness before disclosing, or keep the value private. |
| **`MP002`** | **HIGH** | **Derived witness disclosure:** A value computed from a witness via non-sanitizing operations (arithmetic, casts, slices, field access, tuple/vector packing, curve operations, helper calls) flows into a public sink. | Wrap the derived value in a domain-separated `persistentHash` or `persistentCommit` before disclosing. |
| **`MP003`** | **MEDIUM** | **Implicit control-flow leak:** A conditional branch (`if` / `switch`) depends on a tainted witness value and performs an observable public ledger write, event emission, or cross-contract call. | Remove secret-dependent public side effects, or use oblivious constant-shape updates that hide which branch executed. |
| **`MP004`** | **HIGH** | **Weak / constant commitment randomness:** `persistentCommit(secret, opening)` or `transientCommit(secret, opening)` uses a constant or public opening instead of fresh private witness randomness, enabling brute-force reversal. | Supply a high-entropy private witness (for example `claimSalt(): Bytes<32>`) as the commitment opening. |
| **`MP005`** | **LOW** | **Unconstrained witness:** A witness is read inside a circuit but never constrains any `assert(...)` in the circuit or its callees, allowing a malicious prover to supply arbitrary values. | Constrain the witness (or its hash/Merkle commitment) with `assert(...)`, or suppress intentionally free witnesses in `[audit] allow`. |

### Sanitizer clearance rules

- **`persistentHash(...)`:** Clears taint on its output via one-way preimage resistance.
- **`persistentCommit(value, opening)` / `transientCommit(value, opening)`:** Clears taint **only when `opening` is tainted** (private witness randomness). Constant or public openings trigger **`MP004`** instead.
- **Inter-procedural propagation:** Taint flows across internal helper circuits, `fold`/`map` lambdas, struct fields, and ledger ADT calls until a fixed point is reached.

## Layer 2: Dynamic Runtime Transcript Auditing

Enable dynamic auditing during `moonproof test` to inspect every concrete witness value returned during simulation and assert those bytes never appear in emitted public ledger operations, public transcript payloads, or public circuit return values:

```bash title="Shell"
# Fail immediately if any concrete witness leaks into public transcripts
moonproof test --privacy-audit=fail

# Report mode: record findings in test-results/privacy-audit.json without failing
moonproof test --privacy-audit=report
```

:::info
Always use `=` when passing a mode (`--privacy-audit=fail` or `--privacy-audit=report`) so bare `--privacy-audit my_filter` still treats `my_filter` as a test filter. Passing `--privacy-audit` without a value defaults to `fail`.
:::

Dynamic auditing automatically:
- **Skips expected public Merkle roots:** Ignores public `MerkleTreePath` root fields that intentionally match on-chain state.
- **Aggregates across worker processes:** Merges findings across parallel test binaries into `test-results/privacy-audit.json`.
- **Honors manifest allowlists:** Applies `[audit] allow` entries from `moonproof.toml`.

## Programmatic auditing inside simulator tests

Because `moonproof-privacy-audit` is wired directly into `SimWorld`, `Chain`, `ContractChain`, and all 9 language bridges, you can assert privacy guarantees directly inside unit and invariant tests via `static_audit()` and `assert_privacy_clean()`:

```rust title="tests/vault_privacy.rs"
// Inspect the structured ContractAuditReport directly
let report = chain.static_audit(vault_id).await?;
assert!(report.findings.is_empty());

// Or fail the test with formatted diagnostics on any Medium/High finding
chain.assert_privacy_clean(vault_id).await?;
```

See the [Foundry-Grade Simulator guide](/guides/foundry-simulator) for multi-language examples across Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart/Flutter.

## Configuring `[audit]` & allowlists

When a finding is intentional and reviewed (such as a witness bound as a fresh owner key during registration), suppress it explicitly in `moonproof.toml`:

```toml title="moonproof.toml"
[audit]
fail_on = "high" # high | medium | low | none
allow = [
  # Format: "<RULE>::<contract>.<circuit>::<witness>" (or prefix match)
  "MP005::identity_registry.registerIdentity::ownerSecretKey",
]

[test]
privacy_audit = "fail"
```

## Single-command CI gate & GitHub Code Scanning

Combine configuration validation, contract dependency DAG checks, and static privacy auditing in one offline command:

```bash title="Shell"
moonproof check
moonproof check --json
```

Upload static SARIF 2.1.0 results directly to GitHub's Security tab:

```yaml title=".github/workflows/privacy-audit.yml"
- name: Run Moonproof privacy audit
  run: moonproof audit --format sarif --out moonproof-audit.sarif --fail-on none

- name: Upload SARIF to GitHub Code Scanning
  uses: github/codeql-action/upload-sarif@v3
  with:
    sarif_file: moonproof-audit.sarif
```
