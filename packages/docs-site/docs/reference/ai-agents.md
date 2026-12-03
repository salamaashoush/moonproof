---
title: AI Agents & MCP
description: Native stdio JSON-RPC 2.0 MCP server (moonproof mcp), Compact Agent Skills (moonproof agent init), strict --json output across all 32 CLI commands, and /llms.txt endpoints.
---

# AI Agents & MCP

Moonproof builds AI coding-agent tooling directly into its native binary. Zero Node.js runtime is required. The CLI bundles a stdio JSON-RPC 2.0 Model Context Protocol server (`moonproof mcp`), progressive-disclosure Compact Agent Skills (`moonproof agent init`), strict `--json` output across all 32 subcommands, and `/llms.txt` documentation endpoints.

## Native MCP server (`moonproof mcp`)

`moonproof mcp` speaks MCP `2025-03-26` and `2024-11-05` over stdio. It works out of the box with Claude Code, Cursor, Codex, Zed, Windsurf, and Antigravity. Pass `--workspace <dir>` when launching from outside the project root:

```json title=".mcp.json"
{
  "mcpServers": {
    "moonproof": {
      "command": "moonproof",
      "args": ["mcp", "--workspace", "."]
    }
  }
}
```

### Atomic MCP tools

| Tool | What it does in one call |
| --- | --- |
| `compact_check` | Compiles with `compactc --skip-zk --vscode` (auto-wiring `COMPACT_PATH`), attaches deterministic remediation hints, runs `MP001`–`MP005` static privacy auditing over `MoonIr`, and computes per-circuit `k`, rows, and cliff headroom. |
| `compact_inspect` | Tree-sitter CST and workspace inspection returning circuits, witnesses, ledger ADTs, structs, enums, external contracts, prefixed imports, and installed `moonproof pkg` modules. |
| `compact_docs` | Offline version-matched lookup for Compact syntax, stdlib builtins, ledger ADTs, and `MP001`–`MP005` privacy remediation patterns. |
| `compact_fmt_fixup` | Deterministic formatting (`format-compact`) or syntax migration (`fixup-compact`). Accepts `path` or inline `source`, `mode` (`"fmt"` default or `"fixup"`), `update_uint_ranges` (boolean; forwards `--update-Uint-ranges` when `mode` is `"fixup"`), and `apply` (boolean; writes changes back to `path` in place, default `false`). Equivalent CLI flag: `moonproof fixup --update-uint-ranges`. |
| `compact_test` | Fast in-process MoonVM simulation via `moonproof test` with optional `filter`, `--trace` (`-vv`), `--coverage`, `--no-build` (auto-enabled for zero-install TS projects), and `--privacy-audit`. |
| `compact_profile` | Returns cached `.moonproof-profile` or fresh `moonproof profile --json` circuit constraint and 5D block-budget metrics. |

### MCP resources

- **`moonproof://compact/cheatsheet`:** Modern Compact >= 0.28 syntax and common pitfall reference.
- **`moonproof://compact/privacy-rules`:** `MP001`–`MP005` zero-knowledge privacy remediation guide.
- **`moonproof://project/manifest`:** Active workspace `moonproof.toml`.
- **`moonproof://project/profile`:** Cached `.moonproof-profile` snapshot.

## Project scaffolding (`moonproof agent init`)

Generate `AGENTS.md`, `.mcp.json` (merging safely with existing servers), and three progressive-disclosure Compact Agent Skill bundles in any Midnight repository:

- `.agents/skills/compact-authoring/SKILL.md`
- `.agents/skills/compact-privacy-audit/SKILL.md`
- `.agents/skills/compact-testing-and-profiling/SKILL.md`

```bash title="Shell"
# Default: AGENTS.md + .mcp.json + all 3 Compact SKILL.md bundles
moonproof agent init

# Also emit CLAUDE.md and Cursor rules (.cursor/rules/compact.mdc)
moonproof agent init --claude --cursor

# Target a specific directory, overwrite existing files, or skip optional outputs
moonproof agent init --dir ./my-dapp --force
moonproof agent init --no-mcp --no-skills
```

## Benchmark results

Across a 9-task Compact engineering benchmark (spanning privacy fixes, circuit-budget optimization, greenfield multi-contract dApps, and schema-safe contract upgrades), pairing `moonproof mcp` with `moonproof agent init` lifts first-shot end-to-end pass rate (`secure_pass@1`: compilation, simulator behavior, `MP001`–`MP005` privacy checks, and ZKIR budgets) from **55.6% to 100.0%** while cutting median solve time by **43%** and turns by **33%**:

| Setup | `secure_pass@1` | Privacy | Time | Turns |
| --- | ---: | ---: | ---: | ---: |
| Baseline | **55.6%** (5/9) | 66.7% | 301.9s | 15 |
| CLI only | **77.8%** (7/9) | 77.8% | 301.8s | 19 |
| CLI + Skills | **77.8%** (7/9) | 88.9% | 234.2s | 15 |
| **MCP + Skills** | **100.0%** (9/9) | **100.0%** | **173.0s** | **10** |

See the full task suite and methodology in [`evals/` on GitHub](https://github.com/salamaashoush/moonproof/tree/main/evals).

## Machine-readable `--json` everywhere

Pass global `--json` (or set `MOONPROOF_OUTPUT=json`) on **any** CLI subcommand:
- **Valid JSON on `stdout`:** Single structured document per invocation, safe to pipe directly into `jq` or a parser.
- **Diagnostic logs on `stderr`:** Progress and warnings never interleave with JSON output.
- **Non-interactive execution:** Combine `--yes` (`MOONPROOF_ASSUME_YES=1`) and `MOONPROOF_WALLET_PASSWORD` for headless automation.

```bash title="Shell"
# Offline CI & agent verification gate
moonproof check --json

# Circuit cost and 5D block-budget profile
moonproof profile --json

# Static privacy findings in JSON or SARIF 2.1.0
moonproof audit --json
moonproof audit --format sarif

# Format or migrate legacy Compact syntax from the CLI
moonproof fmt --check
moonproof fixup --update-uint-ranges --diff

# Inspect exact typed circuit signatures before invoking calls
moonproof contract call my_contract my_circuit --show-signature --json

# Unified project, deployment, network, and wallet status
moonproof status --json
```

## Built-in `AGENTS.md` in every project

`moonproof init my-app --language <lang>` writes a language-tailored `AGENTS.md` alongside `README.md` and `moonproof.toml` for all 8 CLI-scaffolded languages (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`). Each file gives coding agents:
- **Repository map:** Contracts, generated bindings, tests, and config paths.
- **Canonical verification loop:** `moonproof pkg verify` -> `moonproof build` -> `moonproof test --coverage --privacy-audit=fail` -> `moonproof check --json` -> `moonproof profile --check`.
- **Privacy rules:** `MP001`–`MP005` constraints and `persistentHash` / `persistentCommit` sanitizer patterns.
- **Hard guardrails:** Never commit `.moonproof/`, never hardcode mnemonics, and never hand-edit generated bindings.

## `llms.txt` & `llms-full.txt`

This documentation site publishes standard [llmstxt.org](https://llmstxt.org) endpoints regenerated by `bun run docs:generate`:

- **Index:** <a href="../llms.txt" target="_blank"><code>/llms.txt</code></a> — structured table of contents with page descriptions and links.
- **Full context:** <a href="../llms-full.txt" target="_blank"><code>/llms-full.txt</code></a> — complete concatenated Moonproof developer documentation in one Markdown file for LLM context ingestion.
