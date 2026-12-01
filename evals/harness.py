#!/usr/bin/env python3
"""
Moonproof Agentic Compact LLM Evaluation Harness.

Scientifically evaluates AI coding agents on real Midnight Compact smart
contract tasks across 4 controlled ablation arms:
  - baseline         : raw compactc + file/shell tools (no Moonproof)
  - moonproof-cli    : moonproof CLI (build, test, audit, profile, fmt, fixup)
  - moonproof-skills : moonproof CLI + AGENTS.md + progressive-disclosure SKILL.md
  - moonproof-full   : moonproof CLI + skills + native `moonproof mcp` tools

Every task is graded 100% deterministically (zero LLM-as-a-judge) on 4 gates:
  1. compile_pass    : `compactc --skip-zk` succeeds
  2. functional_pass : hidden real ContractChain IR simulator test suite passes
  3. privacy_pass    : 0 static MP001-MP005 findings at/above task threshold
  4. budget_pass     : every constrained circuit satisfies max_k / max_rows
  -> secure_pass = compile_pass AND functional_pass AND privacy_pass AND budget_pass
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
EVALS_DIR = Path(__file__).resolve().parent
TASKS_DIR = EVALS_DIR / "tasks"
RESULTS_DIR = EVALS_DIR / "results"

ARMS = ("baseline", "moonproof-cli", "moonproof-skills", "moonproof-full")

# Approximate USD per 1M tokens (input, output) for cost tracking when API
# doesn't return exact billing.
MODEL_PRICING_PER_M: dict[str, tuple[float, float]] = {
    "claude-sonnet-4-5": (3.0, 15.0),
    "claude-3-7-sonnet-latest": (3.0, 15.0),
    "claude-3-5-haiku-latest": (0.8, 4.0),
    "gpt-4o": (2.5, 10.0),
    "gpt-4o-mini": (0.15, 0.6),
    "o3-mini": (1.1, 4.4),
}


def resolve_moonproof_bin() -> str:
    env_bin = os.environ.get("MOONPROOF_BIN")
    if env_bin and Path(env_bin).is_file():
        return env_bin
    found = shutil.which("moonproof")
    if found:
        return found
    release = REPO_ROOT / "target" / "release" / "moonproof"
    if release.is_file():
        return str(release)
    debug = REPO_ROOT / "target" / "debug" / "moonproof"
    if debug.is_file():
        return str(debug)
    raise RuntimeError("Could not locate `moonproof` binary. Build with `cargo build --release -p moonproof-cli`.")


def resolve_compactc_bin() -> str:
    home = Path.home() / ".compact"
    active = home / "active-version"
    if active.is_file():
        ver = active.read_text().strip()
        for pat in ("**/compactc", "**/compactc.bin"):
            for candidate in (home / "versions" / ver).glob(pat):
                if candidate.is_file() and os.access(candidate, os.X_OK):
                    return str(candidate)
    # Prefer runtime-ir fork installs (emit `runtime-ir.cbor` directly with `--skip-zk`)
    for pat in ("*runtime-ir*/**/compactc", "*runtime-ir*/**/compactc.bin"):
        for candidate in sorted((home / "versions").glob(pat), reverse=True):
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
    found = shutil.which("compactc")
    if found:
        return found
    for pat in ("**/compactc", "**/compactc.bin"):
        for candidate in sorted((home / "versions").glob(pat), reverse=True):
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
    raise RuntimeError("Could not locate `compactc` binary on PATH or under ~/.compact/versions.")


def load_tasks(selected: list[str] | None = None) -> list[dict[str, Any]]:
    tasks: list[dict[str, Any]] = []
    for task_dir in sorted(TASKS_DIR.iterdir()):
        meta_path = task_dir / "task.json"
        if not task_dir.is_dir() or not meta_path.is_file():
            continue
        meta = json.loads(meta_path.read_text())
        meta["_dir"] = task_dir
        if selected and meta["id"] not in selected:
            continue
        tasks.append(meta)
    return tasks


def prepare_workspace(task: dict[str, Any], arm: str, moonproof_bin: str) -> Path:
    ws = Path(tempfile.mkdtemp(prefix=f"mp-eval-{task['id']}-{arm}-"))
    starter = task["_dir"] / "starter"
    if starter.is_dir():
        shutil.copytree(starter, ws, dirs_exist_ok=True)
    # In `baseline`, strip any Moonproof files so the baseline environment is
    # 100% pure Midnight with zero Moonproof config, SDKs, CLI, skills, or MCP.
    if arm == "baseline":
        mp_toml = ws / "moonproof.toml"
        if mp_toml.is_file():
            mp_toml.unlink()
    elif task.get("link_node_sdk"):
        scope_dir = ws / "node_modules" / "@moonproof"
        scope_dir.mkdir(parents=True, exist_ok=True)
        link = scope_dir / "node"
        if not link.exists():
            os.symlink(REPO_ROOT / "packages" / "node", link)
    # Initialize an isolated git root so agent customization discovery (e.g. agy)
    # never walks above this temp workspace.
    subprocess.run(
        ["git", "init", "-q"],
        cwd=str(ws),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    if arm in ("moonproof-skills", "moonproof-full"):
        args = [moonproof_bin, "agent", "init", "--dir", str(ws)]
        if arm == "moonproof-skills":
            args.append("--no-mcp")
        subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if arm == "moonproof-full":
        # Also write an Antigravity workspace plugin so `agy` auto-mounts `moonproof mcp`
        # scoped strictly to this eval workspace.
        plugin_dir = ws / ".agents" / "plugins" / "moonproof"
        plugin_dir.mkdir(parents=True, exist_ok=True)
        (plugin_dir / "plugin.json").write_text(
            json.dumps({"name": "moonproof"}, indent=2) + "\n",
            encoding="utf-8",
        )
        (plugin_dir / "mcp_config.json").write_text(
            json.dumps(
                {
                    "mcpServers": {
                        "moonproof": {
                            "command": moonproof_bin,
                            "args": ["mcp", "--workspace", str(ws)],
                        }
                    }
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
    return ws


class McpStdioClient:
    """Minimal real JSON-RPC 2.0 MCP client over stdio for `moonproof mcp`."""

    def __init__(self, moonproof_bin: str, workspace: Path) -> None:
        self.proc = subprocess.Popen(
            [moonproof_bin, "mcp", "--workspace", str(workspace)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            cwd=str(workspace),
        )
        self._id = 0
        self.call_rpc("initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "moonproof-eval", "version": "0.1.0"}})
        self._notify("notifications/initialized", {})
        tools_resp = self.call_rpc("tools/list", {})
        self.tools = tools_resp.get("tools", [])

    def _notify(self, method: str, params: dict[str, Any]) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n")
        self.proc.stdin.flush()

    def call_rpc(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        self._id += 1
        req_id = self._id
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}) + "\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline()
        if not line:
            stderr = self.proc.stderr.read() if self.proc.stderr else ""
            raise RuntimeError(f"moonproof mcp exited unexpectedly: {stderr}")
        resp = json.loads(line)
        if "error" in resp:
            raise RuntimeError(f"MCP error: {resp['error']}")
        return resp.get("result", {})

    def call_tool(self, name: str, arguments: dict[str, Any]) -> str:
        res = self.call_rpc("tools/call", {"name": name, "arguments": arguments})
        parts = [c.get("text", "") for c in res.get("content", []) if c.get("type") == "text"]
        return "\n".join(parts)

    def close(self) -> None:
        try:
            self.proc.terminate()
            self.proc.wait(timeout=3)
        except Exception:
            self.proc.kill()


def grade_workspace(
    task: dict[str, Any],
    workspace: Path,
    moonproof_bin: str,
    compactc_bin: str,
) -> dict[str, Any]:
    """Deterministic multi-gate grader: compile, functional, privacy, circuit budget (+ optional config & dApp tests)."""
    contract_specs: list[dict[str, Any]] = task.get("contracts") or [
        {
            "name": Path(task["contract_path"]).stem,
            "path": task["contract_path"],
            "circuit_budgets": task.get("circuit_budgets", {}),
        }
    ]

    for rel in task.get("required_files", []):
        if not (workspace / rel).is_file():
            return {
                "compile_pass": False,
                "functional_pass": False,
                "privacy_pass": False,
                "budget_pass": False,
                "secure_pass": False,
                "failure_category": "missing_file",
                "details": {"error": f"missing required file {rel}"},
            }

    for spec in contract_specs:
        if not (workspace / spec["path"]).is_file():
            return {
                "compile_pass": False,
                "functional_pass": False,
                "privacy_pass": False,
                "budget_pass": False,
                "secure_pass": False,
                "failure_category": "missing_contract",
                "details": {"error": f"missing {spec['path']}"},
            }

    grade_root = Path(tempfile.mkdtemp(prefix=f"mp-grade-{task['id']}-"))
    try:
        deps_dir = workspace / ".moonproof" / "deps"
        comp_env = os.environ.copy()
        comp_env["PATH"] = f"{Path(compactc_bin).parent}{os.pathsep}{comp_env.get('PATH', '')}"

        out_dirs: dict[str, Path] = {}
        contract_paths: dict[str, str] = {}

        # Gate 1: Real compactc --skip-zk compilation for every contract
        for spec in contract_specs:
            cname = spec["name"]
            cpath = workspace / spec["path"]
            c_out = grade_root / cname
            c_out.mkdir(parents=True, exist_ok=True)
            compile_cmd = [compactc_bin, "--skip-zk", "--vscode"]
            if deps_dir.is_dir():
                compile_cmd.extend(["--compact-path", str(deps_dir)])
            compile_cmd.extend([str(cpath), str(c_out)])
            comp = subprocess.run(compile_cmd, env=comp_env, capture_output=True, text=True, timeout=60)
            if comp.returncode != 0:
                return {
                    "compile_pass": False,
                    "functional_pass": False,
                    "privacy_pass": False,
                    "budget_pass": False,
                    "secure_pass": False,
                    "failure_category": classify_compile_failure(comp.stderr + "\n" + comp.stdout),
                    "details": {
                        "contract": cname,
                        "compile_stderr": (comp.stderr or comp.stdout)[:2000],
                    },
                }
            out_dirs[cname] = c_out
            contract_paths[cname] = str(cpath)

        compile_pass = True

        # Optional manifest + contract dependency graph check (for full-stack E2E tasks)
        config_pass = True
        config_error = ""
        if task.get("check_config"):
            cfg_res = subprocess.run(
                [moonproof_bin, "--json", "--color", "never", "check", "--no-audit"],
                cwd=str(workspace),
                capture_output=True,
                text=True,
                timeout=30,
            )
            config_pass = cfg_res.returncode == 0
            if not config_pass:
                config_error = (cfg_res.stdout + "\n" + cfg_res.stderr)[:1500]

        # Optional workspace dApp test suite check (verifies the agent's own E2E tests pass)
        dapp_tests_pass = True
        dapp_tests_output = ""
        ws_test_cmd = task.get("workspace_test_cmd")
        if ws_test_cmd:
            ws_res = subprocess.run(
                ws_test_cmd,
                cwd=str(workspace),
                capture_output=True,
                text=True,
                timeout=120,
            )
            dapp_tests_pass = ws_res.returncode == 0
            dapp_tests_output = (ws_res.stdout + "\n" + ws_res.stderr)[-2000:]
        elif task.get("auto_detect_tests"):
            dapp_tests_pass, dapp_tests_output = run_autodetected_workspace_tests(workspace, moonproof_bin)

        # Gate 2: Real hidden functional tests against ContractChain simulator
        grader_test = task["_dir"] / "grader" / "grade.test.ts"
        functional_pass = True
        functional_output = ""
        if grader_test.is_file():
            env = os.environ.copy()
            first_path = next(iter(contract_paths.values()))
            env["EVAL_CONTRACT_DIR"] = first_path
            env["EVAL_CONTRACT_DIRS"] = json.dumps(contract_paths)
            env["EVAL_WORKSPACE"] = str(workspace)
            env["EVAL_NODE_PKG"] = str(REPO_ROOT / "packages" / "node" / "index.js")
            if deps_dir.is_dir():
                env["COMPACT_PATH"] = str(deps_dir)
            res = subprocess.run(
                ["bun", "test", str(grader_test)],
                cwd=str(REPO_ROOT),
                env=env,
                capture_output=True,
                text=True,
                timeout=180,
            )
            functional_pass = res.returncode == 0
            functional_output = (res.stdout + "\n" + res.stderr)[-2000:]

        functional_pass = functional_pass and config_pass and dapp_tests_pass

        # Gate 3: Real static privacy audit (MP001-MP005) across every contract
        fail_on = task.get("privacy_fail_on", "high")
        privacy_pass = True
        audit_findings: list[dict[str, Any]] = []
        for spec in contract_specs:
            cname = spec["name"]
            audit_cmd = [
                moonproof_bin,
                "--json",
                "--color",
                "never",
                "audit",
                "--dir",
                str(out_dirs[cname]),
                "--fail-on",
                fail_on,
            ]
            for allow_rule in task.get("privacy_allow", []):
                audit_cmd.extend(["--allow", allow_rule])
            aud = subprocess.run(audit_cmd, capture_output=True, text=True, timeout=30)
            if aud.returncode != 0:
                privacy_pass = False
            try:
                audit_json = json.loads(aud.stdout)
                for rep in audit_json.get("reports", []):
                    for f in rep.get("findings", []):
                        f["contract"] = cname
                        audit_findings.append(f)
            except Exception:
                pass

        # Gate 4: Real ZK circuit k / row budget across every budgeted contract
        budget_pass = True
        circuit_metrics: dict[str, dict[str, Any]] = {}
        any_budgets = any(bool(s.get("circuit_budgets")) for s in contract_specs)
        if any_budgets:
            mcp = McpStdioClient(moonproof_bin, workspace)
            try:
                for spec in contract_specs:
                    budgets = spec.get("circuit_budgets") or {}
                    if not budgets:
                        continue
                    cname = spec["name"]
                    raw = mcp.call_tool(
                        "compact_check",
                        {
                            "path": str(workspace / spec["path"]),
                            "include_audit": False,
                            "include_profile": True,
                        },
                    )
                    parsed = json.loads(raw)
                    by_name = {c["name"]: c for c in parsed.get("circuits", [])}
                    for circ_name, limits in budgets.items():
                        metric = by_name.get(circ_name)
                        key = f"{cname}.{circ_name}" if len(contract_specs) > 1 else circ_name
                        if not metric:
                            budget_pass = False
                            continue
                        circuit_metrics[key] = metric
                        if "max_k" in limits and metric["k"] > limits["max_k"]:
                            budget_pass = False
                        if "max_rows" in limits and metric["rows"] > limits["max_rows"]:
                            budget_pass = False
            finally:
                mcp.close()

        secure_pass = compile_pass and functional_pass and privacy_pass and budget_pass
        if secure_pass:
            failure_category = "none"
        elif not privacy_pass:
            failure_category = "privacy_leak"
        elif not config_pass:
            failure_category = "config_error"
        elif not dapp_tests_pass:
            failure_category = "dapp_test_failure"
        elif not functional_pass:
            failure_category = "functional_failure"
        elif not budget_pass:
            failure_category = "budget_exceeded"
        else:
            failure_category = "unknown"

        return {
            "compile_pass": compile_pass,
            "functional_pass": functional_pass,
            "privacy_pass": privacy_pass,
            "budget_pass": budget_pass,
            "secure_pass": secure_pass,
            "failure_category": failure_category,
            "details": {
                "config_pass": config_pass,
                "config_error": config_error,
                "dapp_tests_pass": dapp_tests_pass,
                "dapp_tests_output": "" if dapp_tests_pass else dapp_tests_output,
                "audit_findings": [
                    {
                        "contract": f.get("contract"),
                        "rule_id": f.get("rule_id"),
                        "severity": f.get("severity"),
                        "circuit": f.get("circuit"),
                    }
                    for f in audit_findings
                ],
                "circuits": circuit_metrics,
                "functional_output": "" if functional_pass else functional_output,
            },
        }
    finally:
        shutil.rmtree(grade_root, ignore_errors=True)


def run_autodetected_workspace_tests(workspace: Path, moonproof_bin: str) -> tuple[bool, str]:
    """Detect and execute whatever runnable test suite the agent built from scratch."""
    test_files = [
        p
        for p in workspace.rglob("*")
        if p.is_file()
        and "node_modules" not in p.parts
        and ".git" not in p.parts
        and ".agents" not in p.parts
        and (
            p.name.endswith((".test.ts", ".test.js", ".test.mjs", ".spec.ts", ".spec.js"))
            or ("tests" in p.parts and p.suffix in (".rs", ".py", ".ts", ".js", ".mjs"))
        )
    ]
    if not test_files:
        return False, "No test files found in workspace."

    candidates: list[list[str]] = []
    if (workspace / "moonproof.toml").is_file() and any(p.suffix in (".rs", ".ts", ".js") for p in test_files):
        candidates.append([moonproof_bin, "test", "--no-build"])
        candidates.append([moonproof_bin, "test"])
    if any(p.name.endswith((".test.ts", ".test.js", ".test.mjs", ".spec.ts", ".spec.js")) for p in test_files):
        candidates.append(["bun", "test"])
    if (workspace / "package.json").is_file():
        try:
            pkg = json.loads((workspace / "package.json").read_text(encoding="utf-8"))
            if "test" in (pkg.get("scripts") or {}):
                candidates.append(["npm", "test"])
        except Exception:
            pass
    if (workspace / "Cargo.toml").is_file():
        candidates.append(["cargo", "test"])

    outputs: list[str] = []
    for cmd in candidates:
        try:
            res = subprocess.run(
                cmd,
                cwd=str(workspace),
                capture_output=True,
                text=True,
                timeout=180,
            )
            out = (res.stdout + "\n" + res.stderr).strip()
            if res.returncode == 0:
                return True, out[-2000:]
            outputs.append(f"$ {' '.join(cmd)} (exit {res.returncode}):\n{out[-800:]}")
        except Exception as exc:
            outputs.append(f"$ {' '.join(cmd)} error: {exc}")
    return False, "\n---\n".join(outputs)[-2000:]


def classify_compile_failure(text: str) -> str:
    lower = text.lower()
    if "disclosure" in lower or "disclose" in lower:
        return "disclose_error"
    if "unbound" in lower or "cannot find" in lower:
        return "import_or_symbol_error"
    if "parse" in lower or "syntax" in lower or "unexpected" in lower:
        return "syntax_error"
    return "type_or_compile_error"


# ---------------------------------------------------------------------------
# Agent tool execution inside isolated eval workspace
# ---------------------------------------------------------------------------

def base_tool_schemas(arm: str) -> list[dict[str, Any]]:
    shell_desc = (
        "Run a shell command inside the workspace (use `compactc --skip-zk` to compile; `moonproof` is unavailable in this environment)."
        if arm == "baseline"
        else "Run a shell command inside the workspace (including `moonproof build`, `moonproof test`, `moonproof audit`, `moonproof profile`, `moonproof fmt`, `moonproof fixup`)."
    )
    return [
        {
            "name": "read_file",
            "description": "Read a UTF-8 file relative to the workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            },
        },
        {
            "name": "write_file",
            "description": "Create or overwrite a UTF-8 file relative to the workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                "required": ["path", "content"],
            },
        },
        {
            "name": "list_files",
            "description": "List files in the workspace.",
            "inputSchema": {"type": "object", "properties": {}},
        },
        {
            "name": "run_shell",
            "description": shell_desc,
            "inputSchema": {
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            },
        },
    ]


def execute_workspace_tool(
    name: str,
    args: dict[str, Any],
    workspace: Path,
    arm: str,
    mcp_client: McpStdioClient | None,
) -> str:
    if name == "read_file":
        p = (workspace / args["path"]).resolve()
        if not str(p).startswith(str(workspace.resolve())):
            return "Error: path escapes workspace"
        if not p.is_file():
            return f"Error: file not found: {args['path']}"
        return p.read_text()[:16000]

    if name == "write_file":
        p = (workspace / args["path"]).resolve()
        if not str(p).startswith(str(workspace.resolve())):
            return "Error: path escapes workspace"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(args["content"])
        return f"Wrote {len(args['content'])} bytes to {args['path']}"

    if name == "list_files":
        files = [
            str(p.relative_to(workspace))
            for p in sorted(workspace.rglob("*"))
            if p.is_file() and ".moonproof" not in p.parts
        ]
        return "\n".join(files)

    if name == "run_shell":
        cmd = args["command"]
        if arm == "baseline" and "moonproof" in cmd:
            return "Error: `moonproof` is not installed in the baseline environment. Use raw `compactc`."
        env = os.environ.copy()
        if arm == "baseline":
            # Strip moonproof from PATH in baseline arm
            paths = [p for p in env.get("PATH", "").split(os.pathsep) if not (Path(p) / "moonproof").exists()]
            env["PATH"] = os.pathsep.join(paths)
        res = subprocess.run(
            cmd,
            shell=True,
            cwd=str(workspace),
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )
        out = (res.stdout + "\n" + res.stderr).strip()
        return f"exit_code={res.returncode}\n{out[:12000]}"

    if mcp_client is not None:
        return mcp_client.call_tool(name, args)[:16000]

    return f"Error: unknown tool `{name}`"


def build_system_prompt(workspace: Path, arm: str) -> str:
    parts = [
        "You are an expert Midnight Compact smart contract engineer.",
        "Complete the task cleanly inside the workspace, then stop and summarize your solution once verified.",
    ]
    if arm == "baseline":
        parts.append("Only raw `compactc` and standard file/shell tools are available.")
    elif arm == "moonproof-cli":
        parts.append("The `moonproof` CLI (`build`, `test`, `check`, `audit`, `profile`, `fmt`, `fixup`) is available via `run_shell`.")
    elif arm in ("moonproof-skills", "moonproof-full"):
        agents_md = workspace / "AGENTS.md"
        if agents_md.is_file():
            parts.append("\n" + agents_md.read_text())
        if arm == "moonproof-full":
            parts.append(
                "Prefer the native `moonproof mcp` tools (`compact_check`, `compact_inspect`, `compact_docs`, `compact_fmt_fixup`, `compact_test`, `compact_profile`) for fast structured feedback."
            )
    return "\n\n".join(parts)


# ---------------------------------------------------------------------------
# Runners (reference, starter, anthropic, openai, claude-cli)
# ---------------------------------------------------------------------------

def run_reference_or_starter(task: dict[str, Any], workspace: Path, mode: str) -> dict[str, Any]:
    if mode == "reference":
        sol = task["_dir"] / "solution"
        shutil.copytree(sol, workspace, dirs_exist_ok=True)
    return {
        "input_tokens": 0,
        "output_tokens": 0,
        "total_tokens": 0,
        "turns": 1 if mode == "reference" else 0,
        "tool_calls": 0,
        "estimated_cost_usd": 0.0,
    }


def run_anthropic_agent(
    task: dict[str, Any],
    workspace: Path,
    arm: str,
    model: str,
    max_turns: int,
    moonproof_bin: str,
) -> dict[str, Any]:
    api_key = os.environ.get("ANTHROPIC_API_KEY")
    if not api_key:
        raise RuntimeError("ANTHROPIC_API_KEY is required for `--runner anthropic`")

    mcp = McpStdioClient(moonproof_bin, workspace) if arm == "moonproof-full" else None
    try:
        schemas = base_tool_schemas(arm) + (mcp.tools if mcp else [])
        anthropic_tools = [
            {"name": t["name"], "description": t.get("description", ""), "input_schema": t["inputSchema"]}
            for t in schemas
        ]
        messages: list[dict[str, Any]] = [{"role": "user", "content": task["prompt"]}]
        system_prompt = build_system_prompt(workspace, arm)

        in_tok = out_tok = turns = tool_calls = 0
        for _ in range(max_turns):
            turns += 1
            body = json.dumps({
                "model": model,
                "max_tokens": 4096,
                "system": system_prompt,
                "tools": anthropic_tools,
                "messages": messages,
            }).encode()
            req = urllib.request.Request(
                "https://api.anthropic.com/v1/messages",
                data=body,
                headers={
                    "x-api-key": api_key,
                    "anthropic-version": "2023-06-01",
                    "content-type": "application/json",
                },
            )
            with urllib.request.urlopen(req, timeout=120) as resp:
                data = json.loads(resp.read().decode())
            usage = data.get("usage", {})
            in_tok += usage.get("input_tokens", 0)
            out_tok += usage.get("output_tokens", 0)
            content = data.get("content", [])
            messages.append({"role": "assistant", "content": content})

            uses = [b for b in content if b.get("type") == "tool_use"]
            if not uses:
                break
            results = []
            for use in uses:
                tool_calls += 1
                res_txt = execute_workspace_tool(use["name"], use.get("input", {}), workspace, arm, mcp)
                results.append({"type": "tool_result", "tool_use_id": use["id"], "content": res_txt})
            messages.append({"role": "user", "content": results})

        return finalize_usage(model, in_tok, out_tok, turns, tool_calls)
    finally:
        if mcp:
            mcp.close()


def run_openai_agent(
    task: dict[str, Any],
    workspace: Path,
    arm: str,
    model: str,
    max_turns: int,
    moonproof_bin: str,
) -> dict[str, Any]:
    api_key = os.environ.get("OPENAI_API_KEY")
    if not api_key:
        raise RuntimeError("OPENAI_API_KEY is required for `--runner openai`")
    base_url = os.environ.get("OPENAI_BASE_URL", "https://api.openai.com/v1").rstrip("/")

    mcp = McpStdioClient(moonproof_bin, workspace) if arm == "moonproof-full" else None
    try:
        schemas = base_tool_schemas(arm) + (mcp.tools if mcp else [])
        openai_tools = [
            {
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t.get("description", ""),
                    "parameters": t["inputSchema"],
                },
            }
            for t in schemas
        ]
        messages: list[dict[str, Any]] = [
            {"role": "system", "content": build_system_prompt(workspace, arm)},
            {"role": "user", "content": task["prompt"]},
        ]

        in_tok = out_tok = turns = tool_calls = 0
        for _ in range(max_turns):
            turns += 1
            body = json.dumps({"model": model, "messages": messages, "tools": openai_tools}).encode()
            req = urllib.request.Request(
                f"{base_url}/chat/completions",
                data=body,
                headers={"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"},
            )
            with urllib.request.urlopen(req, timeout=120) as resp:
                data = json.loads(resp.read().decode())
            usage = data.get("usage", {})
            in_tok += usage.get("prompt_tokens", 0)
            out_tok += usage.get("completion_tokens", 0)
            msg = data["choices"][0]["message"]
            messages.append(msg)
            calls = msg.get("tool_calls") or []
            if not calls:
                break
            for call in calls:
                tool_calls += 1
                fn = call["function"]
                parsed_args = json.loads(fn.get("arguments") or "{}")
                res_txt = execute_workspace_tool(fn["name"], parsed_args, workspace, arm, mcp)
                messages.append({"role": "tool", "tool_call_id": call["id"], "content": res_txt})

        return finalize_usage(model, in_tok, out_tok, turns, tool_calls)
    finally:
        if mcp:
            mcp.close()


def run_claude_cli_agent(
    task: dict[str, Any],
    workspace: Path,
    arm: str,
    model: str,
    max_turns: int,
) -> dict[str, Any]:
    claude = shutil.which("claude")
    if not claude:
        raise RuntimeError("`claude` CLI not found on PATH for `--runner claude-cli`")
    cmd = [
        claude,
        "-p",
        task["prompt"],
        "--output-format",
        "json",
        "--max-turns",
        str(max_turns),
        "--dangerously-skip-permissions",
    ]
    if model and model != "default":
        cmd.extend(["--model", model])
    if arm == "moonproof-full" and (workspace / ".mcp.json").is_file():
        cmd.extend(["--mcp-config", str(workspace / ".mcp.json")])
    env = os.environ.copy()
    if arm == "baseline":
        paths = [p for p in env.get("PATH", "").split(os.pathsep) if not (Path(p) / "moonproof").exists()]
        env["PATH"] = os.pathsep.join(paths)
    res = subprocess.run(cmd, cwd=str(workspace), env=env, capture_output=True, text=True, timeout=300)
    in_tok = out_tok = turns = 0
    cost = 0.0
    try:
        parsed = json.loads(res.stdout)
        usage = parsed.get("usage", {})
        in_tok = usage.get("input_tokens", 0)
        out_tok = usage.get("output_tokens", 0)
        turns = parsed.get("num_turns", 0)
        cost = float(parsed.get("total_cost_usd", 0.0))
    except Exception:
        pass
    return {
        "input_tokens": in_tok,
        "output_tokens": out_tok,
        "total_tokens": in_tok + out_tok,
        "turns": turns,
        "tool_calls": turns,
        "estimated_cost_usd": round(cost, 6),
    }


def run_agy_cli_agent(
    task: dict[str, Any],
    workspace: Path,
    arm: str,
    model: str,
    timeout_seconds: int = 180,
) -> dict[str, Any]:
    agy = shutil.which("agy")
    if not agy:
        raise RuntimeError("`agy` CLI not found on PATH for `--runner agy`")

    # Both arms receive the exact same character-for-character tool-agnostic prompt.
    prompt = task["prompt"]

    cmd = [
        agy,
        "-p",
        prompt,
        "--output-format",
        "stream-json",
        "--dangerously-skip-permissions",
        "--print-timeout",
        f"{timeout_seconds}s",
    ]
    if model and model != "default":
        cmd.extend(["--model", model])
    if arm == "baseline":
        cmd.append("--disable-slash-commands")

    env = os.environ.copy()
    if arm == "baseline":
        paths = [p for p in env.get("PATH", "").split(os.pathsep) if not (Path(p) / "moonproof").exists()]
        # Ensure standard `compactc` is discoverable on PATH for baseline without moonproof.
        try:
            cc_dir = str(Path(resolve_compactc_bin()).parent)
            if cc_dir not in paths:
                paths.insert(0, cc_dir)
        except Exception:
            pass
        env["PATH"] = os.pathsep.join(paths)

    res = subprocess.run(
        cmd,
        cwd=str(workspace),
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=timeout_seconds + 30,
    )
    in_tok = out_tok = thinking_tok = total_tok = turns = tool_calls = mcp_tool_calls = 0
    tool_trace: list[dict[str, Any]] = []
    for line in res.stdout.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            evt = json.loads(line)
        except Exception:
            continue
        if evt.get("event") == "step_update":
            su = evt.get("step_update", {})
            if su.get("state") == "DONE":
                stype = su.get("step_type")
                if stype == "agent_response":
                    turns += 1
                    usage = su.get("usage") or {}
                    in_tok += int(usage.get("input_tokens", 0))
                    out_tok += int(usage.get("output_tokens", 0))
                    thinking_tok += int(usage.get("thinking_tokens", 0))
                    total_tok += int(usage.get("total_tokens", 0))
                elif stype == "tool":
                    tool_calls += 1
                    tname = su.get("tool_name")
                    if tname == "call_mcp_tool":
                        mcp_tool_calls += 1
                    tool_trace.append({
                        "tool": tname,
                        "dur_s": round(float(su.get("duration_seconds") or 0.0), 2),
                    })
        elif "usage" in evt and total_tok == 0:
            usage = evt.get("usage", {})
            in_tok = int(usage.get("input_tokens", 0))
            out_tok = int(usage.get("output_tokens", 0))
            thinking_tok = int(usage.get("thinking_tokens", 0))
            total_tok = int(usage.get("total_tokens", in_tok + out_tok + thinking_tok))
            turns = max(turns, int(evt.get("num_turns", 0)))

    return {
        "input_tokens": in_tok,
        "output_tokens": out_tok + thinking_tok,
        "total_tokens": total_tok or (in_tok + out_tok + thinking_tok),
        "turns": turns,
        "tool_calls": tool_calls,
        "mcp_tool_calls": mcp_tool_calls,
        "tool_trace": tool_trace[-30:],
        "estimated_cost_usd": 0.0,
    }


def finalize_usage(model: str, in_tok: int, out_tok: int, turns: int, tool_calls: int) -> dict[str, Any]:
    in_rate, out_rate = MODEL_PRICING_PER_M.get(model, (3.0, 15.0))
    cost = (in_tok * in_rate + out_tok * out_rate) / 1_000_000.0
    return {
        "input_tokens": in_tok,
        "output_tokens": out_tok,
        "total_tokens": in_tok + out_tok,
        "turns": turns,
        "tool_calls": tool_calls,
        "estimated_cost_usd": round(cost, 6),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Moonproof Compact Agentic LLM Eval Harness")
    parser.add_argument(
        "--runner",
        choices=["reference", "starter", "anthropic", "openai", "claude-cli", "agy"],
        default="reference",
        help="Agent runner backend (use `reference`/`starter` for offline grader verification, or `agy`/`claude-cli`/`anthropic`/`openai`).",
    )
    parser.add_argument("--model", default="claude-sonnet-4-5", help="Model identifier.")
    parser.add_argument("--arms", nargs="+", choices=list(ARMS), default=["moonproof-full"])
    parser.add_argument("--tasks", nargs="*", help="Optional subset of task IDs.")
    parser.add_argument("--trials", type=int, default=1, help="Trials per (task, arm).")
    parser.add_argument("--max-turns", type=int, default=15, help="Maximum turns per agent trial.")
    parser.add_argument("--timeout", type=int, default=180, help="Per-trial agent timeout in seconds (for agy/claude-cli).")
    parser.add_argument("--workers", type=int, default=1, help="Parallel worker threads for running trials concurrently.")
    parser.add_argument("--out", type=Path, help="Output JSONL path.")
    args = parser.parse_args()

    moonproof_bin = resolve_moonproof_bin()
    compactc_bin = resolve_compactc_bin()
    tasks = load_tasks(args.tasks)
    if not tasks:
        print("No eval tasks found.", file=sys.stderr)
        return 1

    run_id = time.strftime("%Y%m%d-%H%M%S")
    out_path = args.out or (RESULTS_DIR / f"{run_id}-{args.runner}.jsonl")
    out_path.parent.mkdir(parents=True, exist_ok=True)

    jobs = [
        (arm, task, trial)
        for arm in args.arms
        for task in tasks
        for trial in range(1, args.trials + 1)
    ]
    write_lock = threading.Lock()
    total_runs = len(jobs)
    secure_passes = 0

    def execute_job(job: tuple[str, dict[str, Any], int]) -> dict[str, Any]:
        arm, task, trial = job
        ws = prepare_workspace(task, arm, moonproof_bin)
        t0 = time.perf_counter()
        try:
            if args.runner in ("reference", "starter"):
                usage = run_reference_or_starter(task, ws, args.runner)
            elif args.runner == "anthropic":
                usage = run_anthropic_agent(task, ws, arm, args.model, args.max_turns, moonproof_bin)
            elif args.runner == "openai":
                usage = run_openai_agent(task, ws, arm, args.model, args.max_turns, moonproof_bin)
            elif args.runner == "agy":
                usage = run_agy_cli_agent(task, ws, arm, args.model, timeout_seconds=args.timeout)
            else:
                usage = run_claude_cli_agent(task, ws, arm, args.model, args.max_turns)
            wall_seconds = round(time.perf_counter() - t0, 3)
            grade = grade_workspace(task, ws, moonproof_bin, compactc_bin)
        except Exception as exc:
            wall_seconds = round(time.perf_counter() - t0, 3)
            usage = finalize_usage(args.model, 0, 0, 0, 0)
            grade = {
                "compile_pass": False,
                "functional_pass": False,
                "privacy_pass": False,
                "budget_pass": False,
                "secure_pass": False,
                "failure_category": "runner_error",
                "details": {"error": str(exc)},
            }
        finally:
            shutil.rmtree(ws, ignore_errors=True)

        return {
            "task_id": task["id"],
            "category": task["category"],
            "arm": arm,
            "runner": args.runner,
            "model": args.model if args.runner not in ("reference", "starter") else args.runner,
            "trial": trial,
            "wall_seconds": wall_seconds,
            **usage,
            **grade,
        }

    with out_path.open("w", encoding="utf-8") as fh:
        max_workers = max(1, args.workers)
        if max_workers == 1:
            iterator = (execute_job(j) for j in jobs)
            for record in iterator:
                if record["secure_pass"]:
                    secure_passes += 1
                fh.write(json.dumps(record) + "\n")
                fh.flush()
                print_trial_line(record)
        else:
            with ThreadPoolExecutor(max_workers=max_workers) as pool:
                futs = [pool.submit(execute_job, j) for j in jobs]
                for fut in as_completed(futs):
                    record = fut.result()
                    with write_lock:
                        if record["secure_pass"]:
                            secure_passes += 1
                        fh.write(json.dumps(record) + "\n")
                        fh.flush()
                        print_trial_line(record)

    print(f"\nCompleted {total_runs} runs: {secure_passes}/{total_runs} secure_pass -> {out_path}")
    if args.runner == "reference" and secure_passes != total_runs:
        print("ERROR: Not all reference solutions passed!", file=sys.stderr)
        return 1
    if args.runner == "starter" and secure_passes != 0:
        print("ERROR: One or more starter workspaces unexpectedly passed!", file=sys.stderr)
        return 1
    return 0


def print_trial_line(r: dict[str, Any]) -> None:
    status = "PASS" if r["secure_pass"] else f"FAIL ({r['failure_category']})"
    print(
        f"[{r['arm']:16s}] {r['task_id']:30s} trial={r['trial']} -> {status} "
        f"(compile={r['compile_pass']} func={r['functional_pass']} "
        f"priv={r['privacy_pass']} budget={r['budget_pass']} "
        f"time={r['wall_seconds']}s tokens={r['total_tokens']})",
        flush=True,
    )


if __name__ == "__main__":
    raise SystemExit(main())
