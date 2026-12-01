# Moonproof Agentic Compact Evaluation Suite (`evals/`)

A deterministic, zero-mock LLM coding benchmark measuring how much **Moonproof** (`moonproof` CLI, progressive-disclosure Compact Agent Skills, deterministic error remediation, and `moonproof mcp`) improves AI-assisted Midnight Compact development over raw `compactc`.

## 4 Controlled Ablation Arms

| Arm | What the Agent Gets |
| --- | --- |
| `baseline` | Raw `compactc` + file/shell tools only (no Moonproof). |
| `moonproof-cli` | `moonproof` CLI (`build`, `test --trace --coverage`, `audit`, `profile`, `fmt`, `fixup`, `pkg`). |
| `moonproof-skills` | `moonproof-cli` + `AGENTS.md` + progressive-disclosure `.agents/skills/*/SKILL.md`. |
| `moonproof-full` | `moonproof-skills` + live `moonproof mcp` stdio server (6 atomic tools + resources). |

## Deterministic 4-Gate Grading (Zero LLM-as-a-Judge)

Every task is graded objectively against real compilers, real IR execution, and real ZK constraint profilers:

1. **`compile_pass`**: `compactc --skip-zk` compiles cleanly.
2. **`functional_pass`**: Hidden `ContractChain` IR simulator test suite (`bun test`) passes 100%.
3. **`privacy_pass`**: `moonproof audit --fail-on <threshold>` reports zero `MP001`–`MP005` violations.
4. **`budget_pass`**: Every budgeted circuit satisfies `k <= max_k` and `rows <= max_rows` via exact `VersionedIr::k_and_rows`.
5. **`secure_pass`**: All 4 gates pass simultaneously (the headline metric).

## Offline Grader Self-Check (Zero API Cost)

Verify every starter workspace fails (0% false positives) and every reference solution achieves 100% `secure_pass`:

```bash
python3 evals/harness.py --runner starter --arms baseline
python3 evals/harness.py --runner reference --arms moonproof-full
```

## Running Real A/B/C/D LLM Evals

```bash
# Anthropic Messages API
ANTHROPIC_API_KEY=... python3 evals/harness.py \
  --runner anthropic \
  --model claude-sonnet-4-5 \
  --arms baseline moonproof-cli moonproof-skills moonproof-full \
  --trials 3

# OpenAI / OpenRouter / vLLM / Ollama
OPENAI_API_KEY=... python3 evals/harness.py \
  --runner openai \
  --model gpt-4o \
  --arms baseline moonproof-full

# Google Antigravity CLI (`agy`) — auto-mounts `moonproof mcp` via workspace plugin
python3 evals/harness.py \
  --runner agy \
  --model gemini-4-carbon-low \
  --arms baseline moonproof-skills moonproof-full \
  --out evals/results/agy-ablation.jsonl

# Headless Claude Code CLI (wires --mcp-config automatically for moonproof-full)
python3 evals/harness.py \
  --runner claude-cli \
  --arms baseline moonproof-skills moonproof-full

# Render Markdown comparison report
python3 evals/report.py evals/results/*.jsonl -o evals/results/report.md
```

## Verified 4-Arm Live Ablation (`agy` / `gemini-4-carbon-medium`, All 9 Tasks, 36 Runs)

Every prompt across all 9 tasks is **100% tool-agnostic** (character-for-character identical across all 4 arms), and **`baseline` has zero Moonproof** (no `moonproof.toml`, no CLI on `PATH`, no `@moonproof/node`, no skills, no MCP). Tasks span greenfield Compact (`01`), `MP001`/`MP003`/`MP004` privacy leaks (`02`–`04`), revert debugging (`05`), `k`-cliff optimization (`06`), legacy syntax migration (`07`), an **empty-folder zero-setup 2-contract dApp from scratch** (`08-greenfield-dapp-prompt-only`), and a **schema-safe V1→V2 Confidential Vault upgrade with E2E tests** (`09-vault-v2-upgrade-e2e`):

```bash
python3 evals/harness.py \
  --runner agy --model gemini-4-carbon-medium \
  --arms baseline moonproof-cli moonproof-skills moonproof-full \
  --workers 6 --timeout 300 \
  --out evals/results/agy-ablation-9tasks.jsonl
```

| Arm | `secure_pass@1` | Compile | Functional + E2E | Privacy (`MP001`–`MP005`) | Budget (`k`/rows) | Median Time | Median Turns | Median Tokens | Failure Taxonomy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `baseline` (zero Moonproof) | **55.6%** (5/9) | 77.8% | 55.6% | 66.7% | 77.8% | 301.93s | 15.0 | 51,839 | `functional_failure`, `syntax_error`, `missing_contract`, `privacy_leak` |
| `moonproof-cli` (CLI only) | **77.8%** (7/9) | 88.9% | 77.8% | 77.8% | 88.9% | 301.84s | 19.0 | 75,512 | `missing_contract`, `privacy_leak` |
| `moonproof-skills` (+ `AGENTS.md` + Skills) | **77.8%** (7/9) | 88.9% | 77.8% | 88.9% | 88.9% | 234.17s | 15.0 | 54,353 | `syntax_error`, `dapp_test_failure` |
| **`moonproof-full`** (+ `moonproof mcp`) | **100.0%** (9/9) | **100.0%** | **100.0%** | **100.0%** | **100.0%** | **172.97s** | **10.0** | **45,390** | **0 failures** |

### Why Each Layer Matters
1. **CLI (`baseline` → `moonproof-cli`, +22.2 pp)**: Unlocks deterministic legacy migration (`07`) and revert debugging (`05`), but without guidance the agent burns turns exploring subcommands (`19` turns, `75.5k` tokens) and fails both full E2E tasks (`08`, `09`).
2. **Skills (`moonproof-cli` → `moonproof-skills`, −22.4% time, −28.0% tokens, +11.1 pp privacy)**: `AGENTS.md` + progressive-disclosure Compact Skills cut wasted exploration and eliminate the V2 upgrade privacy leak, yet shell-only runs still fail both E2E tasks (`08`, `09`).
3. **Native MCP (`moonproof-skills` → `moonproof-full`, +22.2 pp → 100.0%, −26.1% time, −33.3% turns)**: Atomic `compact_check` (cached compile + remediation + `MP001`–`MP005` audit + `k`/rows profile) plus zero-build `compact_test` is the **only** configuration that passes **9/9 (100.0%)** — including both the empty-folder greenfield dApp (`08`) and the V1→V2 Vault upgrade (`09`) — with **0 failures** and **1.75× lower median latency** than `baseline`.
