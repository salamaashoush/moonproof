# RFC 0018 — Agentic Compact Tooling (`moonproof mcp`, `moonproof agent init`), Deterministic Error Enrichment & Reproducible LLM Evaluation Harness (`evals/`)

- **Status:** Implemented
- **Date:** 2026-12-01
- **Owner:** Moonproof core

## 1. Motivation

LLM coding agents (Claude Code, Cursor, Codex, Zed, Antigravity, Windsurf) perform substantially worse on Midnight Compact than on mainstream languages for five concrete reasons:

1. **Training-data scarcity & version drift**: Compact evolved rapidly (`0.14` → `0.21` → `0.28` / `0.36.1`). Models routinely hallucinate obsolete syntax (`ledger { ... }` blocks, `Uint<0..N>` bounds, wrong `CompactStandardLibrary` ADT methods, missing `pragma language_version`).
2. **Slow, noisy repair loops without Moonproof**: Raw `compactc` generates proving keys by default (15–60s per edit), emits unstructured stderr, and forces Node/TS harness boilerplate — burning 5–15 turns and 50k–150k tokens per fix.
3. **Silent ZK privacy leaks**: `compactc` accepts `disclose(secret)` when syntactically annotated, so agents routinely satisfy compilation and functional tests while leaking private witness data on-chain (`MP001`–`MP005`).
4. **Circuit size cliffs (`k`)**: Agents have zero visibility into `rows / 2^k` headroom without running `moonproof profile`.
5. **No scientific proof**: Without a controlled, deterministic A/B/C/D benchmark harness, claims that Moonproof dramatically improves `secure_pass@1`, token efficiency, turns, and wall-clock time remain anecdotal.

## 2. Architecture Overview

Zero logic duplication: every agentic capability reuses existing Moonproof crates (`moonproof-compactc-runner`, `moonproof-lsp`, `moonproof-contracts`, `moonproof-config`, `moonproof-cli`).

### 2.1 Deterministic Compiler & Privacy Error Enricher (`crates/compactc-runner/src/remediation.rs`)

A pure, deterministic enricher shared by `moonproof mcp`, `moonproof lsp`, and CLI diagnostics:
- Inspects `CompilerDiagnostic.message` (and privacy audit rule IDs `MP001`–`MP005`).
- Attaches structured `RemediationHint { code, title, explanation, suggested_fix, example }` for high-frequency Compact failure classes:
  - Implicit witness disclosure errors (`disclose(...)` vs `persistentHash` / `persistentCommit`)
  - Legacy `ledger { ... }` block syntax → `export ledger name: Type;`
  - Legacy `Uint<0..N>` syntax → `moonproof fixup --update-uint-ranges`
  - Missing `CompactStandardLibrary` import or `pragma language_version`
  - Unbound `Counter` / `Map` / `Set` / `HistoricMerkleTree` ADT methods
  - Witness-value branch / privacy audit findings (`MP001`–`MP005`)

### 2.2 Native Rust MCP Server (`crates/mcp` → `moonproof mcp`)

A standalone toolchain crate (`#![forbid(unsafe_code)]`, strictly outside runtime/WASM dependency graphs) implementing the **Model Context Protocol (JSON-RPC 2.0 over stdio, protocol versions `2025-03-26` & `2024-11-05`)**:
- Supported methods: `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/read`.
- **6 Atomic, Token-Compact Tools**:
  1. `compact_check`: Compiles a `.compact` file (or project) via `compactc --skip-zk --vscode` (auto-wiring `COMPACT_PATH` from `moonproof pkg`), runs `MP001`–`MP005` static privacy audit (`audit_ir`), extracts per-circuit `k` / `rows` / utilization & cliff warnings (`VersionedIr::k_and_rows`), and attaches deterministic remediation hints — all in **one tool call**.
  2. `compact_inspect`: Parses a `.compact` file (or workspace) via `moonproof-lsp`'s Tree-sitter CST & `WorkspaceCache`, returning compact JSON of circuits, witnesses, ledger ADTs, structs, enums, external contracts, imports, and installed `.moonproof/deps/` package exports.
  3. `compact_docs`: Offline lookup of Compact language reference, builtins, ledger ADT methods (`Counter`, `Map`, `Set`, `List`, `MerkleTree`, `HistoricMerkleTree`, `disclose`, `persistentHash`, `persistentCommit`, `sendShielded`, `receiveShielded`, etc.), and `moonproof.toml` schema.
  4. `compact_fmt_fixup`: Deterministically formats (`format-compact`) or migrates (`fixup-compact --update-Uint-ranges`) a `.compact` file or snippet with optional `apply: true` or diff preview.
  5. `compact_test`: Runs `moonproof test` (with optional `filter`, `trace`, `coverage`, `privacy_audit`) and returns bounded, ANSI-free structured JSON with pass/fail summary, exact revert traces, and uncovered branches/asserts.
  6. `compact_profile`: Runs `moonproof profile` (or inspects cached `.moonproof-profile`) returning exact circuit `k`, row counts, headroom, cliff warnings, and block budget utilization.
- **MCP Resources**:
  - `moonproof://compact/cheatsheet` — concise, verified Compact syntax & pitfall reference
  - `moonproof://compact/privacy-rules` — `MP001`–`MP005` guide with safe ZK patterns
  - `moonproof://project/manifest` — current workspace `moonproof.toml` (when present)
  - `moonproof://project/profile` — current workspace `.moonproof-profile` (when present)

### 2.3 Portable Agent Scaffolding (`moonproof agent init`)

Generates minimal, progressive-disclosure agent assets (following the open `AGENTS.md` + `SKILL.md` standard) in any Midnight project:
- `AGENTS.md` (and optional `CLAUDE.md` symlink/copy) — concise project contract workflow, build/test/audit gates, zero context bloat.
- `.mcp.json` — pre-wired `moonproof` MCP server entry (`{ "command": "moonproof", "args": ["mcp"] }`).
- `.agents/skills/` (progressive-disclosure `SKILL.md` bundles):
  - `compact-authoring/SKILL.md` — modern Compact syntax + top LLM pitfall fixes
  - `compact-privacy-audit/SKILL.md` — fixing `MP001`–`MP005` properly with commitments/salts
  - `compact-testing-and-profiling/SKILL.md` — `--trace` revert debugging, `--coverage`, and `k`-cliff optimization

Flags: `--dir <PATH>`, `--force`, `--no-mcp`, `--no-skills`, `--claude` (also emit `CLAUDE.md`), `--cursor` (also emit `.cursor/rules/compact.mdc`).

### 2.4 Reproducible LLM Evaluation Harness (`evals/`)

A self-contained, zero-mock benchmark suite proving the quantitative impact of Moonproof across **4 controlled arms**:
- **Arm A (`baseline`)**: Raw `compactc` + file/shell tools only (no Moonproof CLI, no skills, no MCP).
- **Arm B (`moonproof-cli`)**: `moonproof` CLI (`build`, `test --trace --coverage`, `audit`, `profile`, `fmt`, `fixup`, `pkg`) via shell.
- **Arm C (`moonproof-skills`)**: Arm B + `AGENTS.md` + progressive-disclosure Compact `SKILL.md`s.
- **Arm D (`moonproof-full`)**: Arm C + `moonproof mcp` atomic tools (`compact_check`, `compact_inspect`, `compact_docs`, `compact_fmt_fixup`, `compact_test`, `compact_profile`).

**Deterministic Grading Pipeline (Zero LLM-as-a-Judge)**:
Every task ships:
- `task.json` (metadata, category, prompt, target contract path, optional `max_k` / `max_rows` budget, privacy gate policy)
- `starter/` (isolated workspace given to the agent)
- `solution/` (verified golden reference solution used by `--verify-suite` to guarantee every starter fails and every reference solution passes 100% of hidden gates!)
- `grader/` (hidden deterministic test suite executed against the agent's final workspace)

Each run evaluates **4 independent binary gates** + efficiency telemetry:
1. `compile_pass`: `compactc --skip-zk` compiles cleanly
2. `functional_pass`: 100% of hidden `ContractChain` IR tests pass
3. `privacy_pass`: 0 `MP001`–`MP005` High/Medium static audit findings + 0 unexpected dynamic disclosures
4. `budget_pass`: every checked circuit satisfies `k <= max_k` and `rows <= max_rows`
5. **`secure_pass` = `compile_pass && functional_pass && privacy_pass && budget_pass`**
6. **Efficiency**: `wall_seconds`, `input_tokens`, `output_tokens`, `total_tokens`, `turns`, `tool_calls`, `estimated_cost_usd`, and automated `failure_category`.

**Pluggable Runners**:
- `reference` / `starter` (deterministic offline suite self-check — verifies every task grader works with real `compactc` & `moonproof`!)
- `anthropic` (Messages API tool-calling loop with real MCP stdio client for Arm D)
- `openai` (OpenAI / OpenRouter / vLLM / Ollama Chat Completions tool-calling loop with real MCP stdio client)
- `claude-cli` (headless `claude -p --output-format json --mcp-config ...`)

**Report Generator (`evals/report.py`)**:
Aggregates `results.jsonl` into a Markdown comparison table across Arms A–D (`secure_pass@1`, `compile_pass`, `functional_pass`, `privacy_pass`, `budget_pass`, median tokens, median turns, median wall time, speedup ratio, and failure breakdown).

## 3. Non-Goals & Boundaries

- Zero `unsafe_code` (`#![forbid(unsafe_code)]`) across `crates/mcp` and `crates/compactc-runner`.
- `moonproof-mcp` and `moonproof-lsp` are strictly toolchain crates — enforced in `xtask/src/check_runtime_boundary.rs`.
- Zero mock compilers, zero mock privacy auditors, and zero LLM-as-a-judge graders in `evals/`.
- `moonproof mcp` writes strictly newline-delimited JSON-RPC 2.0 frames to `stdout`; all diagnostics go to `stderr`.
