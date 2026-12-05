/// <reference types="bun" />

import { describe, expect, test } from "bun:test";

import { projectZip, readProjectZip } from "@barqjs/arc-playground/projects";
import { treeOfPaths } from "@barqjs/arc-workbench";

import {
  allowKey,
  contractPath,
  countsText,
  coverageNode,
  declarationOf,
  editorCoverage,
  findingLocation,
  sarifOf,
  witnessOf,
  workspacePath,
} from "../src/compact/analysis.ts";
import type { AuditResultBundle, AuditedFinding, CoverageSummary } from "../src/compact/protocol.ts";
import { callTransaction } from "../src/compact/transactions.ts";
import { EXAMPLES } from "../src/examples/index.ts";

const FILES = ["moonproof.toml", "contracts/registry.compact", "tests/registry.test.ts"];

const LEAK: AuditedFinding = {
  rule: "direct-witness-disclosure",
  rule_id: "MP001",
  severity: "high",
  contract: "registry",
  circuit: "incrementBy",
  source: "witness:localCount",
  sink: { kind: "circuit_return" },
  message: "Witness `localCount` reaches the exported return",
  remediation: "Hash it with `persistentHash` first.",
  span: { file: "contracts/registry.compact", "start-line": 28, "start-col": 19, "end-line": 28, "end-col": 19 },
  source_file: "contracts/registry.compact",
  sinkText: "exported circuit return",
  allowed: false,
};

const LOW: AuditedFinding = {
  ...LEAK,
  rule: "unconstrained-witness",
  rule_id: "MP005",
  severity: "low",
  sink: { kind: "unconstrained_witness" },
  sinkText: "no assert constraint",
  allowed: true,
};

function bundle(findings: readonly AuditedFinding[]): AuditResultBundle {
  return {
    contract: "registry",
    circuitsAnalyzed: 1,
    witnessesFound: ["localCount"],
    findings,
    sarif: { version: "2.1.0", runs: [{ tool: {}, results: findings.map((f) => ({ ruleId: f.rule_id })) }] },
  };
}

describe("where a finding is", () => {
  test("the lift's file name is found by its end among the workspace's paths", () => {
    expect(workspacePath(FILES, "registry.compact")).toBe("contracts/registry.compact");
    expect(workspacePath(FILES, "./contracts/registry.compact")).toBe("contracts/registry.compact");
    expect(workspacePath(FILES, "other.compact")).toBeUndefined();
    expect(contractPath(FILES, "registry")).toBe("contracts/registry.compact");
  });

  test("a finding goes to its sink's point", () => {
    expect(findingLocation(FILES, LEAK)).toEqual({ uri: "contracts/registry.compact", line: 28, column: 19 });
    const { span: _span, ...circuitLevel } = LEAK;
    expect(findingLocation(FILES, circuitLevel)).toBeUndefined();
  });

  test("a witness's declaration comes from the server's symbols, nested or not", () => {
    const symbols = [
      { name: "round", detail: "ledger", selectionRange: { start: { line: 20, character: 14 } } },
      {
        name: "registry",
        detail: "contract",
        selectionRange: { start: { line: 0, character: 0 } },
        children: [{ name: "localCount", detail: "witness", selectionRange: { start: { line: 22, character: 8 } } }],
      },
    ];
    expect(declarationOf("contracts/registry.compact", symbols, "witness", "localCount")).toEqual({
      uri: "contracts/registry.compact",
      line: 23,
      column: 9,
    });
    expect(declarationOf("contracts/registry.compact", symbols, "circuit", "localCount")).toBeUndefined();
  });
});

describe("allowing a finding", () => {
  test("its key names the rule, the circuit and the source as [audit] allow matches them", () => {
    expect(allowKey(LEAK)).toBe("MP001::registry.incrementBy::witness:localCount");
    expect(witnessOf(LEAK)).toBe("localCount");
    expect(witnessOf({ ...LEAK, source: "witness:note.blinding" })).toBe("note");
    expect(witnessOf({ ...LEAK, source: "arg:amount" })).toBeUndefined();
  });

  test("allowed findings are counted apart from the open ones", () => {
    expect(countsText(bundle([LEAK, LOW]))).toBe("1 high");
    expect(countsText(bundle([{ ...LOW, allowed: false }, LEAK]))).toBe("1 high, 1 low");
    expect(countsText(bundle([]))).toBe("no findings");
  });

  test("a finding's SARIF is the audit's own log holding that result alone", () => {
    const log = sarifOf(bundle([LEAK, LOW]), 1) as { version: string; runs: { results: unknown[] }[] };
    expect(log.version).toBe("2.1.0");
    expect(log.runs[0]?.results).toEqual([{ ruleId: "MP005" }]);
  });
});

const COVERAGE: CoverageSummary = {
  circuitsHit: 1,
  circuitsTotal: 2,
  branchesHit: 1,
  branchesTotal: 2,
  assertsPassed: 0,
  assertsReverted: 0,
  assertsTotal: 0,
  ledgerOpsHit: 1,
  ledgerOpsTotal: 1,
  emitsHit: 0,
  emitsTotal: 0,
  lcov: "",
  circuits: [
    {
      circuit: "incrementBy",
      exported: true,
      calls: 2,
      branchesHit: 1,
      branchesTotal: 2,
      assertsHit: 0,
      assertsTotal: 0,
      ledgerOpsHit: 1,
      ledgerOpsTotal: 1,
      emitsHit: 0,
      emitsTotal: 0,
      span: { file: "registry.compact", "start-line": 25, "start-col": 1, "end-line": 25, "end-col": 1 },
      returnSpan: { file: "registry.compact", "start-line": 28, "start-col": 3, "end-line": 28, "end-col": 3 },
    },
    {
      circuit: "reset",
      exported: true,
      calls: 0,
      branchesHit: 0,
      branchesTotal: 0,
      assertsHit: 0,
      assertsTotal: 0,
      ledgerOpsHit: 0,
      ledgerOpsTotal: 0,
      emitsHit: 0,
      emitsTotal: 0,
      span: { file: "registry.compact", "start-line": 31, "start-col": 1, "end-line": 31, "end-col": 1 },
    },
  ],
};

describe("coverage", () => {
  test("the gutter marks each circuit from its declaration to its return", () => {
    const { lines } = editorCoverage(COVERAGE);
    expect([...lines]).toEqual([
      [25, "partial"],
      [26, "partial"],
      [27, "partial"],
      [28, "partial"],
      [31, "uncovered"],
    ]);
  });

  test("the Tests view counts each measure per contract and per circuit", () => {
    const node = coverageNode(FILES, "registry", COVERAGE);
    expect(node.label).toBe("registry");
    expect(node.location).toEqual({ uri: "contracts/registry.compact", line: 1 });
    expect(node.measures.find((m) => m.id === "branches")).toMatchObject({ hit: 1, total: 2 });
    expect(node.children?.map((c) => c.label)).toEqual(["incrementBy", "reset"]);
    expect(node.children?.[1]?.measures.find((m) => m.id === "calls")).toMatchObject({ hit: 0, total: 1 });
    expect(node.children?.[0]?.location).toEqual({ uri: "contracts/registry.compact", line: 25, column: 1 });
  });
});

describe("the run log", () => {
  test("a call is named with its arguments", () => {
    const run = callTransaction(
      {
        ok: true,
        simulated: false,
        address: "ab",
        contractName: "registry",
        circuit: "incrementBy",
        sender: "alice",
        blockHeight: 3,
        blockTimeSecs: 0,
        durationMs: 1,
        ledgerBefore: {},
        ledgerAfter: {},
        privateStateAfter: null,
        traceText: "",
        trace: [],
        dynamicLeaks: [],
        coverage: COVERAGE,
      },
      [5, "a"],
      undefined,
      "Local Simulator",
    );
    expect(run.title).toBe('registry.incrementBy(5, "a")');
    expect(run.reference).toBeUndefined();
  });
});

describe("the Privacy Audit Lab", () => {
  test("keeps its manifest through a saved project's archive", async () => {
    const lab = EXAMPLES.find((one) => one.id === "privacy-audit");
    expect(lab).toBeDefined();
    const tree = treeOfPaths(Object.entries(lab?.files ?? {}));
    const back = await readProjectZip(await projectZip("privacy-audit", tree));
    expect(JSON.stringify(back)).toContain("[audit]");
  });
});
