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

## Verified Live Benchmark (`agy` / `gemini-4-carbon-medium`, All 8 Tasks)

All prompts are **100% tool-agnostic** (character-for-character identical across `baseline` and `moonproof-full`), and **`baseline` has zero Moonproof** (no `moonproof.toml`, no CLI, no `@moonproof/node`, no skills, no MCP). Measured across tasks `01`–`07` (focused contract tasks) plus `08-greenfield-dapp-prompt-only` (a completely **empty folder** with zero starter files and zero pre-installed dependencies — building the 2-contract Private Grants DAO + automated E2E tests from scratch):

### Focused Contract Suite (`01`–`07`, `--workers 4 --timeout 210`)

| Arm | `secure_pass@1` | Compile | Functional | Privacy (`MP001`–`MP005`) | Budget (`k`/rows) | Median Time | Median Turns | Median Tokens |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline` (raw `compactc`) | **57.1%** (4/7) | 100.0% | 71.4% | 85.7% | 85.7% | 211.79s | 11.0 | 47,658 |
| `moonproof-full` (MCP + Skills) | **100.0%** (7/7) | **100.0%** | **100.0%** | **100.0%** | **100.0%** | **76.60s** | **4.0** | **24,862** |

### Pure Prompt-Only Empty-Folder E2E dApp (`08-greenfield-dapp-prompt-only`, `--timeout 360`)

| Arm | `secure_pass@1` | Contracts Compile | Auto-Detected E2E Tests + 28 Hidden Assertions | Privacy (`MP001`–`MP005`) | 6-Circuit `k`/rows Budget | Turns | MCP Calls |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline` (empty dir, zero Moonproof) | **0.0%** (FAIL) | 0.0% (`missing_contract`) | 0.0% | 0.0% | 0.0% | 14 | 0 |
| `moonproof-full` (empty dir, MCP + Skills + CLI) | **100.0%** (PASS) | **100.0%** | **100.0%** (`moonproof test --no-build` + 28/28 hidden assertions) | **100.0%** (0 findings) | **100.0%** (all 6 circuits `k=13`, 3,904–4,145 rows) | **8** | 7 |

### Combined Across All 8 Tasks (`01`–`08`)
- **`baseline`**: **4/8 = 50.0% `secure_pass@1`**
- **`moonproof-full`**: **8/8 = 100.0% `secure_pass@1`** (+50.0 pp, **0 failures**)
