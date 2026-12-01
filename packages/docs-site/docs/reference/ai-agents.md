# AI Agents, MCP & LLM Evals

Moonproof ships a native Model Context Protocol server (`moonproof mcp`), progressive-disclosure Agent Skills scaffolding (`moonproof agent init`), deterministic error remediation, machine-readable `--json` output everywhere, and a reproducible LLM evaluation harness (`evals/`).

## Native MCP Server (`moonproof mcp`)

`moonproof mcp` exposes the Moonproof toolchain over stdio JSON-RPC 2.0 (MCP `2025-03-26` / `2024-11-05`) with zero Node.js dependencies — compatible with Claude Code, Cursor, Codex, Zed, Windsurf, and Antigravity.

```json
{
  "mcpServers": {
    "moonproof": {
      "command": "moonproof",
      "args": ["mcp"]
    }
  }
}
```

### Atomic MCP Tools

| Tool | What it does in one call |
| --- | --- |
| `compact_check` | Compiles with `compactc --skip-zk --vscode` (auto-wiring `COMPACT_PATH`), attaches deterministic remediation hints, runs `MP001`–`MP005` static privacy auditing, and computes per-circuit `k` / rows / cliff profiles. |
| `compact_inspect` | Tree-sitter CST + workspace inspection returning circuits, witnesses, ledger ADTs, structs, enums, external contracts, prefixed imports, and installed `moonproof pkg` modules. |
| `compact_docs` | Offline version-matched lookup for Compact syntax, stdlib builtins, ledger ADTs, and `MP001`–`MP005` privacy fixes. |
| `compact_fmt_fixup` | Deterministic formatting (`format-compact`) or syntax migration (`fixup-compact --update-Uint-ranges`). |
| `compact_test` | Fast in-memory simulation via `moonproof test` with optional `--filter`, `--trace` (`-vv`), `--coverage`, and `--privacy-audit`. |
| `compact_profile` | Returns cached `.moonproof-profile` or fresh `moonproof profile --json` circuit constraint metrics. |

### MCP Resources
- `moonproof://compact/cheatsheet` — modern Compact >= 0.28 syntax & LLM pitfall reference
- `moonproof://compact/privacy-rules` — `MP001`–`MP005` ZK privacy remediation patterns
- `moonproof://project/manifest` — workspace `moonproof.toml`
- `moonproof://project/profile` — cached `.moonproof-profile`

## Project Scaffolding (`moonproof agent init`)

Scaffold `AGENTS.md`, `.mcp.json` (safely merging with existing MCP servers), and progressive-disclosure Compact Agent Skills (`.agents/skills/*/SKILL.md`) into any Midnight repository:

```bash
# Default: AGENTS.md + .mcp.json + 3 Compact SKILL.md bundles
moonproof agent init

# Also emit CLAUDE.md and Cursor rules (.cursor/rules/compact.mdc)
moonproof agent init --claude --cursor
```

## Reproducible LLM Evaluation Harness (`evals/`)

`evals/` benchmarks AI coding agents across 4 controlled ablation arms (`baseline` vs `moonproof-cli` vs `moonproof-skills` vs `moonproof-full`) using 100% tool-agnostic prompts, zero Moonproof in `baseline`, and 100% deterministic 4-gate grading (`compile_pass`, real `ContractChain` simulator `functional_pass`, `MP001`–`MP005` `privacy_pass`, and ZKIR `k`/rows `budget_pass` → **`secure_pass@1`**).

On `gemini-4-carbon-medium` via `agy` across all 8 tasks (including `08-greenfield-dapp-prompt-only`, a completely empty folder with zero starter files or dependencies):
- **`baseline`** (zero Moonproof): **4/8 (50.0% `secure_pass@1`)** — fails the empty-folder E2E dApp (`0%`), leaks privacy, and hits circuit `k` cliffs.
- **`moonproof-full`** (CLI + Skills + MCP): **8/8 (100.0% `secure_pass@1`)** — passes all 7 focused tasks **2.76× faster** with **63.6% fewer turns** and **47.8% fewer tokens**, and passes the empty-folder E2E dApp from scratch in **8 turns** (all 6 circuits at `k=13`, 0 privacy findings, 28/28 hidden adversarial assertions + agent's own `moonproof test --no-build` suite green).

```bash
# Offline grader self-check (zero API cost: 0/8 starter fail, 8/8 reference pass, including empty-folder E2E dApp)
python3 evals/harness.py --runner starter --arms baseline
python3 evals/harness.py --runner reference --arms moonproof-full

# Run real A/B/C/D evals with Antigravity (`agy`), Anthropic, OpenAI, or Claude Code CLI
python3 evals/harness.py \
  --runner agy --model gemini-4-carbon-low \
  --arms baseline moonproof-skills moonproof-full --trials 1

ANTHROPIC_API_KEY=... python3 evals/harness.py \
  --runner anthropic --model claude-sonnet-4-5 \
  --arms baseline moonproof-cli moonproof-skills moonproof-full --trials 3

# Generate Markdown comparison report
python3 evals/report.py evals/results/*.jsonl -o evals/results/report.md
```

## Machine-readable `--json` everywhere

Pass global `--json` (or set `MOONPROOF_OUTPUT=json`) on **any** command. Moonproof guarantees:
- **Strictly valid JSON on `stdout`** — single document per invocation, safe to pipe into `jq` or parse directly
- **Diagnostic logs strictly on `stderr`** — never interleaved with structured output
- **Non-interactive execution** via `--yes` / `MOONPROOF_ASSUME_YES=1` and `MOONPROOF_WALLET_PASSWORD`

```bash
# Single-command offline verification gate for agents
moonproof check --json

# Machine-readable circuit cost & block-budget profile
moonproof profile --json

# Static privacy findings as JSON or SARIF 2.1.0
moonproof audit --json
moonproof audit --format sarif

# Inspect exact typed circuit signatures before constructing CLI calls
moonproof contract call my_contract my_circuit --show-signature --json

# Unified project + deployment + network + wallet dashboard
moonproof status --json
```

## Built-in `AGENTS.md` in every scaffolded project

Running `moonproof init my-app --language <lang>` emits a tailored `AGENTS.md` alongside `README.md` and `moonproof.toml` for all 8 languages (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`). Each `AGENTS.md` gives coding agents:
- Exact repository map (contracts, generated bindings, tests, config)
- Canonical verification loop (`moonproof pkg verify` → `moonproof build` → `moonproof test --coverage --privacy-audit=fail` → `moonproof check --json` → `moonproof profile --check`)
- Compact privacy rules (`MP001`–`MP005`) and sanitizer guidance (`persistentHash`, `persistentCommit`)
- Hard safety constraints (never commit `.moonproof/`, never hardcode mnemonics, never hand-edit generated bindings)

## `llms.txt` & `llms-full.txt`

This documentation site publishes standard [llmstxt.org](https://llmstxt.org) endpoints automatically regenerated by `bun run docs:generate`:

- **Index:** <a href="../llms.txt" target="_blank"><code>/llms.txt</code></a> — structured table of contents with page descriptions and links
- **Full context:** <a href="../llms-full.txt" target="_blank"><code>/llms-full.txt</code></a> — complete concatenated Moonproof developer documentation in a single Markdown file ready for LLM ingestion
