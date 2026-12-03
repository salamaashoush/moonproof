---
title: Privacy Auditing
description: Catch witness disclosure leaks, implicit control-flow leaks, weak commitment openings, and unconstrained witnesses with static MoonIr taint analysis (MP001–MP005) and dynamic transcript inspection.
---

# Privacy Auditing

Midnight contracts combine **private off-chain witnesses** with **public on-chain ledger state**. A single misplaced `disclose(...)`, arithmetic derivation, secret-dependent branch, or constant commitment salt can expose user secrets on-chain permanently.

Moonproof runs **two complementary privacy layers** backed by the standalone zero-ledger `moonproof-privacy-audit` crate: static `MoonIr` taint analysis (checking every path, including untested branches) and dynamic runtime transcript inspection (verifying concrete witness bytes never appear in public outputs during simulation).

## Layer 1: Static `MoonIr` Taint Analysis (`moonproof audit`)

`moonproof audit` runs an inter-procedural fixed-point taint analyzer directly over `MoonIr` (from either `contract.mpir` or stock `contract/index.js` lifted in memory). Because `moonproof-privacy-audit` has zero ledger dependencies, the exact same analyzer powers the CLI, `moonproof lsp`, the browser playground (`playground-wasm`), and programmatic simulator checks across all 9 languages.

```bash title="Shell"
# Audit all contracts declared in moonproof.toml
moonproof audit

# Audit specific contracts or a standalone compiled directory / direct .mpir file
moonproof audit -c vault -c identity_registry
moonproof audit --dir managed/vault
moonproof audit --dir managed/vault/contract.mpir

# Force IR acquisition mode (`auto` | `fork` | `lift`)
moonproof audit --ir-source lift

# Also treat exported circuit arguments as taint sources (`arg:<name>`)
moonproof audit --taint-args

# Suppress a reviewed disclosure via repeatable --allow flags
moonproof audit --allow "MP005::identity_registry.registerIdentity::ownerSecretKey"

# Fail on medium severity or higher (default: high)
moonproof audit --fail-on medium

# Emit human (default), json, or SARIF 2.1.0 output
moonproof audit --format human
moonproof audit --format json
moonproof audit --format sarif --out audit.sarif
```

### Static audit rules (`MP001` – `MP005`)

| Rule | Severity | What it detects | How to fix |
| --- | --- | --- | --- |
| **`MP001`** | **HIGH** | **Direct witness disclosure:** A raw witness or private input flows directly into `disclose(...)`, a public ledger write, an emitted event, a cross-contract argument, or a public circuit return without cryptographic sanitization. | Hash (`persistentHash`) or commit (`persistentCommit`) with non-constant randomness before disclosing, or keep the value private. |
| **`MP002`** | **HIGH** | **Derived witness disclosure:** A value computed from a witness via non-sanitizing operations (arithmetic, casts, slices, field access, tuple/vector packing, curve operations, helper calls) flows into a public sink. | Wrap the derived value in a domain-separated one-way sanitizer or commitment before disclosing. |
| **`MP003`** | **MEDIUM** | **Implicit control-flow leak:** A conditional branch (`if` / `switch`) depends on a tainted witness value and performs an observable public ledger write, event emission, or cross-contract call. | Remove secret-dependent public side effects, or use oblivious constant-shape updates that hide which branch executed. |
| **`MP004`** | **HIGH** | **Constant commitment opening:** `persistentCommit(secret, opening)` or `transientCommit(secret, opening)` commits a tainted value with a compile-time constant or default opening (`opening.is_constant == true`), enabling dictionary or brute-force reversal. | Supply a non-constant private witness (for example `claimSalt(): Bytes<32>`) as the commitment opening. |
| **`MP005`** | **LOW** | **Unconstrained witness:** A witness is read inside a circuit but never constrains any `assert(...)` in the circuit or its callees, allowing a malicious prover to supply arbitrary values. | Constrain the witness (or its hash/Merkle commitment) with `assert(...)`, or suppress intentionally free witnesses in `[audit] allow`. |

### Sanitizer clearance rules

Static analysis clears confidentiality taint when a value passes through any of the **14 built-in one-way cryptographic sanitizers** (canonicalized across Compact stdlib names, `__compactRuntime.*` symbols, and `mp:*` URIs).

- **Hashing & commitments:** `persistentHash`, `transientHash`, `keccak256`, `sha512`, `hashToCurve`, `coinCommitment`, `mp:hash/blake2b`, `mp:hash/sha256`.
- **Merkle tree roots:** `merkleTreePathRoot`, `merkleTreePathRootNoLeafHash`.
- **Generator scalar multiplications:** `ecMulGenerator`, `secp256k1MulGenerator`, `secp256r1MulGenerator`, `curve25519MulGenerator`.
- **Blinded commitments:** `persistentCommit(value, opening)` and `transientCommit(value, opening)` clear taint when `opening` is not a compile-time constant (`opening.is_constant == false`). When `opening.is_constant == true`, `MP004` fires instead.
- **Inter-procedural propagation:** Taint and constancy propagate across internal helper circuits, `fold`/`map` lambdas, struct fields, and ledger ADT calls until a fixed point is reached.

## Layer 2: Dynamic Runtime Transcript Auditing

Enable dynamic auditing during `moonproof test` (or via `MOONPROOF_PRIVACY_AUDIT=fail|report|off` and programmatic `PrivacyAuditMode`) to inspect every concrete witness value returned during simulation and assert those bytes never appear in emitted public ledger operations, public transcript payloads, or public circuit return values:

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
- **Skips `MerkleTreePath` objects and short trivial values:** Ignores entire `MerkleTreePath` `{ leaf, path }` objects (which legitimately reference on-chain Merkle proofs) and values shorter than 4 significant non-trailing-zero bytes (preventing false positives on small counters, booleans, or zero padding).
- **Aggregates across worker processes:** Merges findings across parallel test binaries into `test-results/privacy-audit.json`.
- **Honors manifest and env allowlists:** Applies `[audit] allow` entries from `moonproof.toml` plus `MOONPROOF_AUDIT_ALLOW`.

## Programmatic auditing inside simulator tests

`moonproof-privacy-audit` is wired directly into `SimWorld`, `Chain`, `ContractChain`, and all 9 language bridges. Configure `StaticAuditOptions` (`taint_args`, `allow`) for static checks or `PrivacyAuditMode` (`Off`, `Report`, `Fail`) for dynamic simulator enforcement:

```rust title="tests/vault_privacy.rs"
use moonproof_privacy_audit::StaticAuditOptions;

// Inspect the structured ContractAuditReport directly
let report = chain.static_audit(vault_id).await?;
assert!(report.findings.is_empty());

// Or fail the test with formatted diagnostics on any Medium/High finding
chain.assert_privacy_clean(vault_id).await?;

// Customize taint_args and allowlists via StaticAuditOptions
let opts = StaticAuditOptions {
    taint_args: true,
    allow: vec!["MP005::vault.register::ownerSecretKey".to_owned()],
};
```

See the [Circuit Simulator & Invariants guide](/guides/simulator) for multi-language examples across Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart/Flutter.

## Configuring `[audit]` & namespace-strict allowlists

When a finding is intentional and reviewed (such as a witness bound as a fresh owner key during registration), suppress it explicitly in `moonproof.toml` or via `MOONPROOF_AUDIT_ALLOW`:

```toml title="moonproof.toml"
[audit]
fail_on = "high"   # high | medium | med | low | none | off
taint_args = true  # also treat exported circuit arguments as taint sources (`arg:<name>`)
allow = [
  "MP005::identity_registry.registerIdentity::ownerSecretKey",
  "vault.withdraw::witness:secret",
  "vault.withdraw::arg:publicNote",
  "vault.withdraw::field:ProofInput.nonce",
]

[test]
privacy_audit = "fail" # off | report | fail
```

Allowlist matching is **exact and namespace-strict** (not arbitrary prefix matching): namespaces `witness:`, `arg:`, and `field:` never collapse across each other, and `field:<Struct>.<field>` never strips down to the bare struct name. Accepted pattern forms:

- `<RULE>::<contract>.<circuit>::witness:<name>` (or shorthand `<RULE>::<contract>.<circuit>::<name>`, witnesses only)
- `<contract>.<circuit>::witness:<name>` (or `<contract>.<circuit>::<name>`, witnesses only)
- `witness:<name>` or `<name>` (witnesses only)
- `<contract>.<circuit>::arg:<name>` or `arg:<name>`
- `<contract>.<circuit>::field:<Struct>.<field>` or `field:<Struct>.<field>`

## Single-command CI gate & GitHub Code Scanning

Combine configuration validation, contract dependency DAG checks, and static privacy auditing in one offline command:

```bash title="Shell"
moonproof check
moonproof check --fail-on medium --taint-args
moonproof check --no-audit   # validate config and contract DAG only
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
