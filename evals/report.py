#!/usr/bin/env python3
"""Aggregate one or more `results.jsonl` files into an A/B/C/D comparison report."""

from __future__ import annotations

import argparse
import json
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any


def pct(num: int, den: int) -> str:
    return f"{(100.0 * num / den):.1f}%" if den else "0.0%"


def med(values: list[float]) -> float:
    return statistics.median(values) if values else 0.0


def load_records(paths: list[Path]) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    for p in paths:
        for line in p.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if line:
                records.append(json.loads(line))
    return records


def render_markdown(records: list[dict[str, Any]]) -> str:
    by_group: dict[tuple[str, str], list[dict[str, Any]]] = defaultdict(list)
    by_cat: dict[tuple[str, str], list[dict[str, Any]]] = defaultdict(list)
    for r in records:
        by_group[(r["model"], r["arm"])].append(r)
        by_cat[(r["category"], r["arm"])].append(r)

    lines = [
        "# Moonproof Agentic Compact Evaluation Report",
        "",
        "## Overall Results by Model & Arm",
        "",
        "| Model | Arm | Runs | `secure_pass@1` | Compile | Functional | Privacy (`MP001-MP005`) | Budget (`k`/rows) | Median Time | Median Turns | Median Tokens | Median Cost |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]

    arm_order = {"baseline": 0, "moonproof-cli": 1, "moonproof-skills": 2, "moonproof-full": 3}
    for (model, arm), rows in sorted(by_group.items(), key=lambda kv: (kv[0][0], arm_order.get(kv[0][1], 99))):
        n = len(rows)
        sec = sum(1 for r in rows if r["secure_pass"])
        comp = sum(1 for r in rows if r["compile_pass"])
        func = sum(1 for r in rows if r["functional_pass"])
        priv = sum(1 for r in rows if r["privacy_pass"])
        budg = sum(1 for r in rows if r["budget_pass"])
        m_time = med([float(r["wall_seconds"]) for r in rows])
        m_turns = med([float(r["turns"]) for r in rows])
        m_tok = med([float(r["total_tokens"]) for r in rows])
        m_cost = med([float(r.get("estimated_cost_usd", 0.0)) for r in rows])
        lines.append(
            f"| `{model}` | `{arm}` | {n} | **{pct(sec, n)}** | {pct(comp, n)} | {pct(func, n)} | "
            f"{pct(priv, n)} | {pct(budg, n)} | {m_time:.2f}s | {m_turns:.1f} | {m_tok:,.0f} | ${m_cost:.4f} |"
        )

    lines.extend([
        "",
        "## Breakdown by Category",
        "",
        "| Category | Arm | Runs | `secure_pass@1` | Privacy Pass | Budget Pass |",
        "| --- | --- | ---: | ---: | ---: | ---: |",
    ])
    for (cat, arm), rows in sorted(by_cat.items(), key=lambda kv: (kv[0][0], arm_order.get(kv[0][1], 99))):
        n = len(rows)
        sec = sum(1 for r in rows if r["secure_pass"])
        priv = sum(1 for r in rows if r["privacy_pass"])
        budg = sum(1 for r in rows if r["budget_pass"])
        lines.append(f"| `{cat}` | `{arm}` | {n} | {pct(sec, n)} | {pct(priv, n)} | {pct(budg, n)} |")

    lines.extend(["", "## Failure Taxonomy by Arm", ""])
    arms = sorted({r["arm"] for r in records}, key=lambda a: arm_order.get(a, 99))
    for arm in arms:
        fails = Counter(r["failure_category"] for r in records if r["arm"] == arm and not r["secure_pass"])
        if not fails:
            lines.append(f"- **`{arm}`**: 0 failures")
        else:
            summary = ", ".join(f"`{k}`={v}" for k, v in fails.most_common())
            lines.append(f"- **`{arm}`**: {summary}")

    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description="Render Markdown report from eval JSONL results")
    parser.add_argument("files", nargs="+", type=Path, help="JSONL result file(s)")
    parser.add_argument("-o", "--out", type=Path, help="Optional Markdown output file")
    args = parser.parse_args()

    records = load_records(args.files)
    if not records:
        print("No records found.", file=sys.stderr)
        return 1

    md = render_markdown(records)
    if args.out:
        args.out.write_text(md, encoding="utf-8")
        print(f"Wrote report to {args.out}")
    else:
        print(md)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
