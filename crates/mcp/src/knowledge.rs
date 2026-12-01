//! Curated, token-compact Compact reference sheets, privacy patterns, and
//! progressive-disclosure Agent Skill templates (`AGENTS.md`, `SKILL.md`).
//!
//! Shared as the single source of truth between:
//! - `moonproof mcp` (`compact_docs` tool and `moonproof://compact/*` resources)
//! - `moonproof agent init` (scaffolding `AGENTS.md`, `.mcp.json`, and skills)

use moonproof_compactc_runner::remediate_privacy_rule;
use moonproof_lsp::syntax::builtin_hover;
use serde_json::{json, Value};

/// Concise, verified modern Compact cheatsheet & top LLM pitfall fixes.
pub const COMPACT_CHEATSHEET_MD: &str = r#"# Midnight Compact Quick Reference (Modern Compact >= 0.28)

## File Structure
```compact
pragma language_version >= 0.28;

import CompactStandardLibrary;
import "openzeppelin/access/Ownable" prefix Ownable_;

export ledger round: Counter;
export ledger commitments: Set<Bytes<32>>;
export ledger balances: Map<Bytes<32>, Uint<64>>;

witness secretKey(): Bytes<32>;
witness blindingSalt(): Bytes<32>;

constructor(initialOwner: ZswapCoinPublicKey) {
  Ownable_initialize(initialOwner);
}

export circuit commitSecret(value: Uint<64>): [] {
  const c = persistentCommit<Uint<64>>(value, blindingSalt());
  commitments.insert(disclose(c));
  round.increment(1);
}
```

## Critical Syntax Rules (Avoid Common LLM Hallucinations)
1. **Top-level `export ledger`**: Write `export ledger x: Counter;` — NEVER `ledger { x: Counter; }`.
2. **Always import stdlib**: Put `import CompactStandardLibrary;` right after `pragma language_version >= 0.28;`.
3. **Explicit `disclose(...)` — but never leak raw secrets**:
   - Compact tracks witness-derived values as private; writing to ledger or returning requires `disclose(...)`.
   - NEVER wrap a raw witness secret in `disclose(secret())` (triggers `MP001`). Hash or commit with a private salt first: `disclose(persistentCommit<T>(val, salt))` or `disclose(persistentHash<Vector<2, Bytes<32>>>([domain, secret]))`.
4. **Integer arithmetic widens widths**: `Uint<64> + Uint<64>` produces `Uint<65>`. Cast explicitly with `(a + b) as Uint<64>`.
5. **Fixed-size bytes literals**: Use `pad(32, "domain-tag")` for `Bytes<32>` constants.
6. **Void return type**: Use `[]` (empty tuple), e.g. `export circuit inc(): [] { ... }`.
7. **Ledger ADT methods**:
   - `Counter`: `increment(n: Uint<16>)`, `decrement(n: Uint<16>)`, `read(): Uint<64>`, `lessThan(n: Uint<64>): Boolean`, `resetToDefault()`
   - `Map<K, V>`: `insert(k, v)`, `lookup(k): V`, `member(k): Boolean`, `remove(k)`, `isEmpty(): Boolean`, `size(): Uint<64>`
   - `Set<T>`: `insert(v)`, `member(v): Boolean`, `remove(v)`, `isEmpty(): Boolean`, `size(): Uint<64>`
   - `MerkleTree<N, T>` / `HistoricMerkleTree<N, T>`: `insert(v)`, `checkRoot(r): Boolean`, `root(): MerkleTreeDigest`, `isFull(): Boolean`
8. **Prefixed package imports**: `import "pkg/Mod" prefix Mod_;` makes exported circuits callable as `Mod_circuitName(...)`.
"#;

/// Progressive-disclosure skill for Compact authoring.
pub const SKILL_COMPACT_AUTHORING: &str = r#"---
name: compact-authoring
description: Author, format, and migrate Midnight Compact smart contracts cleanly without syntax hallucinations or outdated idioms. Use whenever creating or editing `.compact` files.
---

# Compact Contract Authoring Workflow

1. **Inspect before editing**: Call `compact_inspect` (or read `moonproof.toml`) to check installed `moonproof pkg` dependencies and existing symbols.
2. **Follow modern Compact >= 0.28 syntax**:
   - Start every contract with `pragma language_version >= 0.28;` and `import CompactStandardLibrary;`.
   - Declare ledger state as top-level `export ledger name: Type;` (never `ledger { ... }`).
   - Use `[]` for void circuit return types.
   - Cast widened integer arithmetic explicitly (`(a + b) as Uint<64>`).
   - Use `pad(32, "...")` for fixed-length domain tags.
   - Use `default<T>` for zero-initialized values.
3. **Validate in one call**: Run `compact_check` (MCP) or `moonproof check` after every edit — it compiles with `compactc --skip-zk`, runs `MP001`–`MP005` privacy checks, and reports circuit `k`/rows headroom.
4. **Auto-fix legacy syntax & formatting**: Run `compact_fmt_fixup` (or `moonproof fixup --update-uint-ranges` / `moonproof fmt`) if migrating older Compact code.
"#;

/// Progressive-disclosure skill for ZK privacy auditing (`MP001`–`MP005`).
pub const SKILL_COMPACT_PRIVACY_AUDIT: &str = r#"---
name: compact-privacy-audit
description: Diagnose and fix Midnight Compact zero-knowledge privacy leaks (MP001, MP002, MP003, MP004, MP005) without breaking circuit soundness. Use whenever `compact_check`, `moonproof audit`, or `moonproof test --privacy-audit` reports a finding.
---

# Compact Privacy Audit Remediation (`MP001`–`MP005`)

Never silence a privacy leak by blindly wrapping a secret in `disclose(...)` — `compactc` accepts `disclose(secret)`, which publishes the secret in plaintext on-chain!

| Rule | Leak | Proper ZK Fix |
| --- | --- | --- |
| **MP001** | Direct witness disclosure (`disclose(secret())`) | Compute a domain-separated hash or salted commitment (`persistentHash` / `persistentCommit`) and disclose only the digest/nullifier. |
| **MP002** | Invertible or low-entropy derived witness disclosure | Mix a high-entropy private witness salt (`witness salt(): Bytes<32>;`) into `persistentCommit` or `persistentHash` before `disclose(...)`. |
| **MP003** | Public ledger side-effect inside `if (witness_cond)` | Replace branching side-effects with `assert(cond, "reason");` or compute both values purely and execute a single uniform ledger write. |
| **MP004** | Constant/public randomness in `persistentCommit(v, const)` | Replace the constant randomness argument with a private `witness` 32-byte salt. |
| **MP005** | Unconstrained witness value | Constrain the witness against a ledger commitment, Merkle root (`checkRoot`), or explicit `assert(...)` invariant. |

Only add an entry to `[audit] allow` in `moonproof.toml` when a value (e.g., an already-public Merkle proof path or public key) is intentionally public by protocol design.
"#;

/// Progressive-disclosure skill for testing, revert tracing, and `k`-cliff profiling.
pub const SKILL_COMPACT_TESTING_PROFILING: &str = r#"---
name: compact-testing-and-profiling
description: Debug Compact contract reverts with execution traces, write zero-install TypeScript E2E tests via `moonproof test`, measure IR branch/assert coverage, and optimize ZK circuit row counts below 2^k cliffs.
---

# Compact Testing, Tracing & Circuit Profiling

1. **Zero-install TypeScript E2E tests (`moonproof test`)**:
   - No `package.json` or `npm install` needed! Create `moonproof.toml` with `[project]\nname = "app"\nlanguage = "typescript"` and `tests/e2e.test.ts`:
     ```ts
     import { expect, test } from "bun:test";
     import { load, simulator } from "moonproof";

     test("e2e", async () => {
       const chain = simulator();
       const c = await chain.deploy(load("contracts/my_contract.compact"), {
         witnesses: { myWitness: () => ({ observed: value, next: undefined }) },
       });
       await c.myCircuit(arg);
       expect(await c.ledger.myCounter()).toBe(1n);
     });
     ```
   - Run `moonproof test --no-build` (or `compact_test` MCP tool) — `moonproof` automatically binds the `"moonproof"` module and executes compiled circuits in memory in milliseconds without Docker.
2. **Debug reverts immediately**: Re-run with `--trace` (`-vv` for circuit/witness/ledger calls, `-vvv` for full IR ops) to see the exact `assert` message, witness inputs, and ledger state before the revert.
3. **Verify test completeness & privacy**: Run `moonproof test --coverage --privacy-audit=fail` to inspect uncovered `if` branches / `assert` arms and verify zero runtime witness leaks.
4. **Fix ZK circuit `k`-cliffs**:
   - Run `compact_check` / `compact_profile` (or `moonproof profile`) to inspect `k`, `rows / 2^k`, and `!` near-cliff warnings (>= 90% utilization).
   - Prover time and key size double every time `rows` crosses `2^k`.
   - To drop `k` by 1: combine multiple `persistentHash` calls into a single vector hash, narrow unnecessarily wide `Uint` or `Bytes` sizes, remove redundant ledger reads/assertions, or split heavy checks across circuits.
"#;

/// Concise project-level `AGENTS.md` template generated by `moonproof agent init`.
pub const AGENTS_MD_TEMPLATE: &str = r#"# Midnight Compact Development Guide (Moonproof)

## Fast Verification Loop (Be Direct — Avoid Extra Exploration)

1. Read or create the target `.compact` file(s) directly (no need to read `.agents/skills/` unless you hit an unfamiliar error).
2. Verify in ONE fast call with the `compact_check` MCP tool (~0.3s, cached on repeat calls: runs `compactc --skip-zk`, `MP001`–`MP005` privacy audit, and exact circuit `k`/rows profiling).
   - **Never** run raw `compactc` without `--skip-zk` or slow full `moonproof build` during editing.
   - If `compact_check` returns `ok: true` and meets all requirements (and no tests are requested), stop immediately.
3. **Writing & running E2E tests from scratch (zero `npm install` needed, ~250ms)**:
   - Create `moonproof.toml` with `[project]\nname = "app"\nlanguage = "typescript"` (plus `[contracts.<name>]` entries).
   - Create `tests/e2e.test.ts` (no `package.json` or `node_modules` required):
     ```ts
     import { expect, test } from "bun:test";
     import { load, simulator } from "moonproof";
     test("e2e", async () => {
       const chain = simulator();
       const c = await chain.deploy(load("contracts/my_contract.compact"), {
         witnesses: { mySecret: () => ({ observed: secretBytes, next: undefined }) },
       });
       await c.myCircuit(arg);
       expect(await c.ledger.myCounter()).toBe(1n);
     });
     ```
   - Run `compact_test` (with `no_build: true`, auto-enabled for TS `load(...)` projects) or `moonproof test --no-build`.

## Modern Compact >= 0.28 Rules

- Header: `pragma language_version >= 0.28;` and `import CompactStandardLibrary;`.
- Top-level ledger fields: `export ledger x: Counter;` (never `ledger { ... }`).
- Void return type is `[]`. Cast widened arithmetic explicitly (`(a + b) as Uint<32>`).
- Never disclose raw secrets (`MP001`/`MP002`); hash/commit with a private witness salt (`witness salt(): Bytes<32>;`, avoids `MP004`) before `disclose(...)`.
- Enforce private witness conditions with `assert(cond, ...)` instead of branching around public ledger mutations (`MP003`).
"#;

/// `.cursor/rules/compact.mdc` template for Cursor users.
pub const CURSOR_RULE_TEMPLATE: &str = r#"---
description: Midnight Compact smart contract rules powered by Moonproof
globs: ["**/*.compact", "moonproof.toml"]
alwaysApply: false
---

- Use modern Compact >= 0.28 syntax: `pragma language_version >= 0.28;`, `import CompactStandardLibrary;`, top-level `export ledger name: Type;`, and `[]` for void circuit return types.
- Prefer the `moonproof` MCP tools (`compact_check`, `compact_test`, `compact_inspect`, `compact_docs`, `compact_fmt_fixup`, `compact_profile`) over raw `compactc` shell commands.
- Never leak raw private `witness` values via `disclose(...)` (`MP001`/`MP002`); hash or commit with a private witness salt first.
- Verify with `moonproof test --coverage --privacy-audit=fail` and `moonproof fmt --check` before finishing.
"#;

const BUILTIN_NAMES: &[&str] = &[
    "disclose",
    "persistentHash",
    "persistentCommit",
    "transientHash",
    "transientCommit",
    "ownPublicKey",
    "default",
    "pad",
    "assert",
    "Counter",
    "Map",
    "Set",
    "List",
    "MerkleTree",
    "HistoricMerkleTree",
    "MerkleTreePath",
    "Either",
    "Maybe",
    "Opaque",
    "Bytes",
    "Uint",
    "Field",
    "Boolean",
    "ZswapCoinPublicKey",
    "ContractAddress",
    "ShieldedCoinInfo",
    "sendShielded",
    "receiveShielded",
    "mintShieldedToken",
    "ecAdd",
    "ecMul",
    "ecMulGenerator",
    "hashToCurve",
];

/// Offline lookup across Compact stdlib builtins, privacy rules (`MP001`–`MP005`),
/// and the Compact quick reference.
#[must_use]
pub fn lookup_compact_docs(query: &str) -> Value {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("cheatsheet")
        || trimmed.eq_ignore_ascii_case("overview")
    {
        return json!({
            "query": trimmed,
            "kind": "cheatsheet",
            "content": COMPACT_CHEATSHEET_MD,
        });
    }

    let upper = trimmed.to_ascii_uppercase();
    if let Some(hint) = remediate_privacy_rule(&upper) {
        return json!({
            "query": trimmed,
            "kind": "privacy_rule",
            "rule": hint,
        });
    }

    if let Some(exact) = builtin_hover(trimmed) {
        return json!({
            "query": trimmed,
            "kind": "builtin",
            "name": trimmed,
            "doc": exact,
        });
    }

    let lower = trimmed.to_ascii_lowercase();
    let mut matches = Vec::new();
    for &name in BUILTIN_NAMES {
        if name.to_ascii_lowercase().contains(&lower) {
            if let Some(doc) = builtin_hover(name) {
                matches.push(json!({ "name": name, "doc": doc }));
            }
        }
    }

    if lower.contains("privacy") || lower.contains("audit") || lower.contains("mp00") {
        return json!({
            "query": trimmed,
            "kind": "privacy_guide",
            "content": SKILL_COMPACT_PRIVACY_AUDIT,
            "matches": matches,
        });
    }

    if lower.contains("profile")
        || lower.contains("cliff")
        || lower.contains("test")
        || lower.contains("trace")
    {
        return json!({
            "query": trimmed,
            "kind": "testing_and_profiling",
            "content": SKILL_COMPACT_TESTING_PROFILING,
            "matches": matches,
        });
    }

    if !matches.is_empty() {
        return json!({
            "query": trimmed,
            "kind": "matches",
            "matches": matches,
        });
    }

    json!({
        "query": trimmed,
        "kind": "cheatsheet_fallback",
        "note": "No exact builtin matched; returning Compact cheatsheet.",
        "content": COMPACT_CHEATSHEET_MD,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docs_lookup_resolves_builtins_rules_and_cheatsheet() {
        let mp = lookup_compact_docs("MP001");
        assert_eq!(mp["kind"], "privacy_rule");
        assert_eq!(mp["rule"]["code"], "MP001");

        let disc = lookup_compact_docs("disclose");
        assert_eq!(disc["kind"], "builtin");
        assert!(disc["doc"].as_str().unwrap().contains("disclose"));

        let cs = lookup_compact_docs("cheatsheet");
        assert_eq!(cs["kind"], "cheatsheet");
        assert!(cs["content"].as_str().unwrap().contains("export ledger"));
    }
}
