# Privacy Auditing

Midnight contracts mix **private off-chain witnesses** with **public on-chain ledger state**. A single accidental `disclose(...)`, arithmetic transform, secret-dependent branch, or hardcoded commitment salt can silently leak user secrets on-chain forever.

Moonproof provides **two complementary privacy layers** — static IR taint analysis (which inspects every code path, even untested ones) and dynamic runtime transcript auditing (which verifies concrete witness bytes never appear in public transcripts during simulation).

## Layer 1: Static IR Taint Analysis (`moonproof audit`)

`moonproof audit` runs an inter-procedural fixed-point taint and information-flow analyzer over your compiled `RuntimeIr` (works on both fork `runtime-ir.cbor` and stock `contract/index.js` lifted in memory):

```bash
# Audit all contracts declared in moonproof.toml
moonproof audit

# Fail on medium severity or higher (default: high)
moonproof audit --fail-on medium

# Emit SARIF 2.1.0 for GitHub Code Scanning / IDE problem panels
moonproof audit --format sarif --output audit.sarif

# Machine-readable JSON
moonproof audit --json

# Audit a single compiled contract directory or runtime-ir.cbor directly
moonproof audit --path managed/vault
```

### Static audit rules (`MP001` – `MP005`)

| Rule | Severity | What it detects | How to fix |
| --- | --- | --- | --- |
| **`MP001`** | **HIGH** | **Direct witness disclosure** — a raw witness value flows directly into `disclose(...)`, a public ledger write, or a public circuit return without cryptographic sanitization. | Hash (`persistentHash`) or commit (`persistentCommit`) with witness randomness before disclosing, or keep the value private. |
| **`MP002`** | **HIGH** | **Derived witness disclosure** — a value computed from a witness via non-sanitizing operations (arithmetic, casts, field access, tuple/vector packing, helper calls) is disclosed publicly. | Wrap the derived value in a domain-separated `persistentHash` or `persistentCommit` before disclosing. |
| **`MP003`** | **MEDIUM** | **Implicit control-flow leak** — a conditional branch (`if` / `switch`) depends on a tainted witness value and performs an observable public ledger mutation or returns branch-dependent public data. | Avoid secret-dependent public side effects, or use oblivious constant-shape updates that do not reveal which branch executed. |
| **`MP004`** | **HIGH** | **Weak / constant commitment randomness** — `persistentCommit(secret, opening)` uses a constant or public opening instead of fresh private witness randomness, enabling brute-force reversal. | Supply a high-entropy private witness (e.g. `claimSalt(): Bytes<32>`) as the commitment opening. |
| **`MP005`** | **LOW** | **Unconstrained witness** — a witness is read inside a circuit but never constrained by an `assert(...)` against ledger state or public inputs, allowing a malicious prover to supply arbitrary values. | Constrain the witness (or its hash/Merkle root commitment) with an `assert(...)` or suppress intentionally free witnesses in `[audit] allow`. |

### Sanitizer clearance

The taint engine understands Compact cryptographic primitives:
- `persistentHash(...)` clears taint on its output (one-way preimage resistance).
- `persistentCommit(value, opening)` clears taint **only when `opening` is tainted (private witness randomness)**; if `opening` is constant or public, it raises **`MP004`** instead!
- Taint propagates **inter-procedurally** across internal helper circuits until a fixed point is reached.

## Layer 2: Dynamic Runtime Transcript Auditing

Enable dynamic auditing during `moonproof test` to inspect every concrete witness value returned during simulation and verify those bytes never appear in any emitted public ledger op, public transcript payload, or public circuit return value:

```bash
# Fail the test suite immediately if any witness leaks into public transcripts
moonproof test --privacy-audit=fail

# Report mode: collect and print findings to test-results/privacy-audit.json without failing
moonproof test --privacy-audit=report
```

> **Note:** `--privacy-audit` requires `=` when specifying a mode (`--privacy-audit=fail` or `--privacy-audit=report`) so bare `--privacy-audit my_filter` still treats `my_filter` as a test filter. Bare `--privacy-audit` defaults to `fail`.

Dynamic auditing automatically:
- Skips expected public `MerkleTreePath` root fields (which intentionally match the on-chain Merkle root)
- Aggregates results across multi-process test binaries into `test-results/privacy-audit.json`
- Respects `[audit] allow` entries from `moonproof.toml`

## Configuring `[audit]` & Allowlists

When a finding is intentional and reviewed (for example, a witness intentionally bound as a fresh owner key during registration), suppress it explicitly in `moonproof.toml`:

```toml
[audit]
fail_on = "high" # high | medium | low | none
allow = [
  # Format: "<RULE>:<contract>.<circuit>:<witness>" or prefix match
  "MP005:identity_registry.registerIdentity:ownerSecretKey",
]

[test]
privacy_audit = "fail"
```

## Single-command CI gate (`moonproof check`)

Combine config validation, contract dependency DAG verification, and static privacy auditing into one fast offline CI command:

```bash
moonproof check
moonproof check --json
```

### GitHub Code Scanning (SARIF)

Upload static privacy findings directly to GitHub's Security tab:

```yaml
- name: Run Moonproof privacy audit
  run: moonproof audit --format sarif --output moonproof-audit.sarif --fail-on none

- name: Upload SARIF to GitHub Code Scanning
  uses: github/codeql-action/upload-sarif@v3
  with:
    sarif_file: moonproof-audit.sarif
```
