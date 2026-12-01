//! Deterministic remediation hints for common Compact compiler errors and
//! static ZK privacy audit rules (`MP001`–`MP005`).
//!
//! Shared across `moonproof mcp`, `moonproof lsp`, and CLI diagnostics so
//! coding agents and humans receive actionable, version-accurate fixes
//! without trial-and-error loops.

use serde::{Deserialize, Serialize};

/// Structured remediation hint attached to a compiler or privacy diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemediationHint {
    /// Stable short identifier for the remediation category.
    pub code: &'static str,
    /// Concise one-line summary of the fix.
    pub title: &'static str,
    /// Brief explanation of why Compact / ZK rules require this change.
    pub explanation: &'static str,
    /// Concrete step to fix the code.
    pub suggested_fix: &'static str,
    /// Minimal valid Compact snippet demonstrating the fix.
    pub example: &'static str,
}

/// Match a `compactc` diagnostic message to a deterministic remediation hint.
#[must_use]
pub fn remediate_compiler_diagnostic(message: &str) -> Option<RemediationHint> {
    let lower = message.to_ascii_lowercase();

    if lower.contains("witness-value disclosure")
        || lower.contains("must be declared")
        || lower.contains("implicit disclosure")
    {
        return Some(RemediationHint {
            code: "COMPACT_DISCLOSE",
            title: "Explicitly hash/commit or disclose witness-derived value",
            explanation: "Compact tracks values originating from `witness` calls as private. Writing them to public ledger state, returning them, or branching on them requires explicit `disclose(...)` — but prefer hashing or committing with a private salt before `disclose(...)` to avoid leaking the raw secret (MP001/MP002).",
            suggested_fix: "Commit or hash the private value first (`disclose(persistentHash<Bytes<32>>(secret))` or `disclose(persistentCommit<T>(val, salt))`), or wrap intentionally public values in `disclose(...)`.",
            example: "const commitment = persistentHash<Vector<2, Bytes<32>>>([secret, salt]);\ncommitments.insert(disclose(commitment));",
        });
    }

    if lower.contains("unbound identifier") || lower.contains("not in scope") {
        if mentions_stdlib_symbol(&lower) {
            return Some(RemediationHint {
                code: "COMPACT_STDLIB_IMPORT",
                title: "Import `CompactStandardLibrary`",
                explanation: "Ledger ADTs (`Counter`, `Map`, `Set`, `MerkleTree`, `HistoricMerkleTree`), standard types (`Either`, `Maybe`, `ZswapCoinPublicKey`, `ContractAddress`, `ShieldedCoinInfo`), and crypto builtins (`persistentHash`, `persistentCommit`, `ownPublicKey`, `sendShielded`) come from `CompactStandardLibrary`.",
                suggested_fix: "Add `import CompactStandardLibrary;` near the top of the file right after `pragma language_version`.",
                example: "pragma language_version >= 0.28;\nimport CompactStandardLibrary;",
            });
        }
        return Some(RemediationHint {
            code: "COMPACT_UNBOUND_IDENT",
            title: "Check identifier spelling, import prefix, or stdlib import",
            explanation: "The identifier is not declared in scope. Imported modules with `prefix Foo_;` require the prefix on every exported symbol (`Foo_myCircuit`).",
            suggested_fix: "Verify the declaration name, add `import CompactStandardLibrary;` for stdlib symbols, or add the module's `prefix`.",
            example: "import \"openzeppelin/access/Ownable\" prefix Ownable_;\n// Call as: Ownable_assertOnlyOwner();",
        });
    }

    if (lower.contains("cannot find")
        || lower.contains("unable to locate")
        || lower.contains("no such file"))
        && (lower.contains("module") || lower.contains("import") || lower.contains("compact"))
    {
        return Some(RemediationHint {
            code: "COMPACT_IMPORT_PATH",
            title: "Install dependency via `moonproof pkg` or fix relative import path",
            explanation: "Package imports resolve via `COMPACT_PATH` (`<project>/.moonproof/deps`), managed by `[dependencies]` in `moonproof.toml`.",
            suggested_fix: "Run `moonproof pkg install` or add the dependency under `[dependencies]` in `moonproof.toml` and check the module path without `.compact`.",
            example: "import \"openzeppelin/security/Pausable\" prefix Pausable_;",
        });
    }

    if lower.contains("pragma") || lower.contains("language_version") {
        return Some(RemediationHint {
            code: "COMPACT_PRAGMA",
            title: "Declare a valid `pragma language_version`",
            explanation: "Compact contracts should declare a language version pragma compatible with the active toolchain.",
            suggested_fix: "Put `pragma language_version >= 0.28;` on line 1 (or check `moonproof toolchain list`).",
            example: "pragma language_version >= 0.28;",
        });
    }

    if lower.contains("uint")
        && (lower.contains("range") || lower.contains("bound") || lower.contains("0.."))
    {
        return Some(RemediationHint {
            code: "COMPACT_UINT_SYNTAX",
            title: "Update `Uint` bit-width / range syntax",
            explanation: "Compact uses `Uint<N>` for bit widths (e.g. `Uint<16>`, `Uint<64>`) or `Uint<0..MAX>` for inclusive bounds; older compiler versions used different upper-bound conventions.",
            suggested_fix: "Run `moonproof fixup --update-uint-ranges` or use explicit bit-width types like `Uint<16>`, `Uint<32>`, `Uint<64>`, `Uint<128>`.",
            example: "export circuit add(a: Uint<64>, b: Uint<64>): Uint<64> {\n  return (a + b) as Uint<64>;\n}",
        });
    }

    if lower.contains("ledger")
        && (lower.contains("parse") || lower.contains("unexpected") || lower.contains('{'))
    {
        return Some(RemediationHint {
            code: "COMPACT_LEDGER_SYNTAX",
            title: "Use top-level `export ledger` declarations",
            explanation: "Modern Compact declares each ledger field as a top-level `export ledger name: Type;` statement rather than a grouped `ledger { ... }` block.",
            suggested_fix: "Replace `ledger { x: Counter; }` with individual top-level `export ledger x: Counter;` statements (or run `moonproof fixup`).",
            example: "export ledger round: Counter;\nexport ledger owners: Map<Bytes<32>, Boolean>;",
        });
    }

    if lower.contains("type")
        && (lower.contains("mismatch")
            || lower.contains("incompatible")
            || lower.contains("expected"))
    {
        return Some(RemediationHint {
            code: "COMPACT_TYPE_CAST",
            title: "Add explicit width/type conversion",
            explanation: "Compact arithmetic widens integer types (e.g. `Uint<64> + Uint<64>` yields `Uint<65>`) and does not implicitly coerce between `Field`, `Uint<N>`, and `Bytes<N>`.",
            suggested_fix: "Cast arithmetic results explicitly with `as Uint<N>` or `as Field`, and use `pad(32, \"...\")` for fixed-length `Bytes<N>` literals.",
            example: "const next = (a + 1) as Uint<64>;\nconst tag = pad(32, \"my-domain\");",
        });
    }

    None
}

/// Return a deterministic ZK privacy remediation hint for `MP001`–`MP005`.
#[must_use]
pub fn remediate_privacy_rule(rule_id: &str) -> Option<RemediationHint> {
    match rule_id {
        "MP001" => Some(RemediationHint {
            code: "MP001",
            title: "Do not disclose raw witness values directly",
            explanation: "Passing a private `witness` output directly into `disclose(...)`, a ledger write, or a circuit return publishes the secret in plaintext on-chain.",
            suggested_fix: "Hash or commit the secret with a private salt (`persistentHash` / `persistentCommit`) and disclose only the commitment or nullifier — or, if intentionally public, document why and add it to `[audit] allow` in `moonproof.toml`.",
            example: "const sk = secretKey();\nconst nullifier = persistentHash<Vector<2, Bytes<32>>>([pad(32, \"nullifier\"), sk]);\nnullifiers.insert(disclose(nullifier));",
        }),
        "MP002" => Some(RemediationHint {
            code: "MP002",
            title: "Break invertible/low-entropy witness derivation before disclosure",
            explanation: "A value derived from a private witness (such as arithmetic, field selection, or unsalted hash of a low-entropy secret) flows to a public sink, allowing an observer to recover or link the secret.",
            suggested_fix: "Mix a high-entropy private blinding factor / salt into `persistentCommit` or `persistentHash` before calling `disclose(...)`.",
            example: "const commitment = persistentCommit<Uint<64>>(secretBid, blindingSalt());\nbids.insert(disclose(commitment));",
        }),
        "MP003" => Some(RemediationHint {
            code: "MP003",
            title: "Avoid branching on private witness values around public ledger effects",
            explanation: "Conditioning a public ledger write or observable transcript step on a secret witness leaks the secret bit via control-flow side channels.",
            suggested_fix: "Enforce the invariant unconditionally with `assert(cond, \"...\")` or compute both branches uniformly and select with a pure conditional expression before a single uniform ledger update.",
            example: "assert(secretValid, \"invalid credential\");\nverifiedCount.increment(1);",
        }),
        "MP004" => Some(RemediationHint {
            code: "MP004",
            title: "Use a private high-entropy blinding salt in commitments",
            explanation: "Calling `persistentCommit(value, constant)` with a hardcoded or public randomness parameter allows dictionary / brute-force recovery of `value`.",
            suggested_fix: "Supply a unique 32-byte private witness salt (`witness secretSalt(): Bytes<32>;`) as the commitment randomness.",
            example: "witness secretSalt(): Bytes<32>;\nconst c = persistentCommit<Uint<64>>(amount, secretSalt());",
        }),
        "MP005" => Some(RemediationHint {
            code: "MP005",
            title: "Constrain every witness value with `assert` or a commitment check",
            explanation: "A witness value is read without being constrained against ledger state, a hash/commitment, or an `assert`, allowing a malicious prover to supply arbitrary forged values.",
            suggested_fix: "Verify the witness against a ledger commitment/Merkle root or add explicit `assert(...)` constraints before trusting it.",
            example: "const s = secretKey();\nconst expected = persistentHash<Bytes<32>>(s);\nassert(registeredCommitments.member(disclose(expected)), \"unknown secret\");",
        }),
        _ => None,
    }
}

fn mentions_stdlib_symbol(lower: &str) -> bool {
    const SYMBOLS: &[&str] = &[
        "counter",
        "map",
        "set",
        "list",
        "merkletree",
        "historicmerkletree",
        "either",
        "maybe",
        "zswapcoinpublickey",
        "contractaddress",
        "shieldedcoininfo",
        "persistenthash",
        "persistentcommit",
        "transienthash",
        "ownpublickey",
        "sendshielded",
        "receiveshielded",
        "pad",
        "default",
        "none",
        "some",
        "left",
        "right",
    ];
    SYMBOLS.iter().any(|sym| lower.contains(sym))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_common_compactc_errors() {
        assert_eq!(
            remediate_compiler_diagnostic("potential witness-value disclosure must be declared")
                .unwrap()
                .code,
            "COMPACT_DISCLOSE"
        );
        assert_eq!(
            remediate_compiler_diagnostic("unbound identifier Counter")
                .unwrap()
                .code,
            "COMPACT_STDLIB_IMPORT"
        );
        assert_eq!(
            remediate_compiler_diagnostic("cannot find module openzeppelin/access/Ownable")
                .unwrap()
                .code,
            "COMPACT_IMPORT_PATH"
        );
        assert_eq!(
            remediate_compiler_diagnostic("parse error in ledger { x: Counter; }")
                .unwrap()
                .code,
            "COMPACT_LEDGER_SYNTAX"
        );
    }

    #[test]
    fn covers_all_five_privacy_rules() {
        for rule in ["MP001", "MP002", "MP003", "MP004", "MP005"] {
            let hint = remediate_privacy_rule(rule).unwrap();
            assert_eq!(hint.code, rule);
            assert_ne!(hint.suggested_fix, "");
            assert_ne!(hint.example, "");
        }
    }
}
