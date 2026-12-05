import type { SourceLocation } from "@barqjs/arc";
import type { EditorCoverage } from "@barqjs/arc-monaco";
import type { CoverageNode } from "@barqjs/arc-workbench";

import type {
  AuditResultBundle,
  AuditSeverity,
  CircuitCoverage,
  CircuitProfile,
  ContractProfileReport,
  CoverageSummary,
  DynamicLeakFinding,
  SourceSpan,
  StaticFinding,
} from "./protocol.ts";

/** A leak a call showed at run time, kept with the contract and circuit it ran. */
export interface ObservedLeak {
  readonly id: string;
  readonly circuit: string;
  readonly leak: DynamicLeakFinding;
  /** The Transactions entry of the call that showed it. */
  readonly run: string | undefined;
}

/** Everything the playground knows about one compiled contract's privacy, size and coverage. */
export interface ContractAnalysis {
  readonly contract: string;
  readonly audit: AuditResultBundle;
  readonly profile: ContractProfileReport;
  /** When it was analysed, ms since the epoch. */
  readonly at: number;
  readonly observed: readonly ObservedLeak[];
  /** What the calls of its deployed instance reached, once it has one. */
  readonly coverage: CoverageSummary | undefined;
}

export const SEVERITIES: readonly AuditSeverity[] = ["high", "medium", "low"];

export const SEVERITY_WORDS: Readonly<Record<AuditSeverity, string>> = {
  high: "High",
  medium: "Medium",
  low: "Low",
};

/** A finding's id, unique across contracts: its place in the audit's list. */
export function findingId(contract: string, index: number): string {
  return `${contract}:finding:${String(index)}`;
}

export function plural(count: number, one: string, many = `${one}s`): string {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/**
 * The workspace file a name from the lift stands for: compactc is given a
 * path relative to the project, so the name is that path or its end.
 */
export function workspacePath(files: readonly string[], name: string | undefined): string | undefined {
  if (name === undefined || name === "") return undefined;
  const clean = name.replace(/^\.?\/+/, "");
  if (files.includes(clean)) return clean;
  return files.find((path) => path.endsWith(`/${clean}`) || clean.endsWith(`/${path}`));
}

/** The workspace file a contract's source is: the one its findings name, else `<contract>.compact`. */
export function contractPath(
  files: readonly string[],
  contract: string,
  named?: string,
): string | undefined {
  return (
    workspacePath(files, named) ??
    files.find((path) => path === `${contract}.compact` || path.endsWith(`/${contract}.compact`))
  );
}

function spanLocation(path: string, span: SourceSpan): SourceLocation {
  return { uri: path, line: span["start-line"], column: span["start-col"] };
}

/** Where a finding's sink is, at the point the lift recorded. */
export function findingLocation(
  files: readonly string[],
  finding: StaticFinding,
): SourceLocation | undefined {
  const span = finding.span;
  if (span === undefined) return undefined;
  const path = contractPath(files, finding.contract, span.file ?? finding.source_file);
  return path === undefined ? undefined : spanLocation(path, span);
}

/** A circuit's declaration, from its coverage's span. */
export function circuitLocation(
  files: readonly string[],
  contract: string,
  circuit: CircuitCoverage | undefined,
): SourceLocation | undefined {
  const span = circuit?.span;
  if (span === undefined) return undefined;
  const path = contractPath(files, contract, span.file);
  return path === undefined ? undefined : spanLocation(path, span);
}

/** What a finding's source is: the witness, argument or field the value came from. */
export function sourceOf(source: string): { kind: string; name: string } {
  const at = source.indexOf(":");
  return at < 0 ? { kind: "witness", name: source } : { kind: source.slice(0, at), name: source.slice(at + 1) };
}

/** The witness a finding's value came from, by its declared name. */
export function witnessOf(finding: StaticFinding): string | undefined {
  const source = sourceOf(finding.source);
  return source.kind === "witness" ? source.name.split(".")[0] : undefined;
}

/** What `[audit] allow` takes to let a finding through: its rule, contract and circuit, and its source. */
export function allowKey(finding: StaticFinding): string {
  return `${finding.rule_id}::${finding.contract}.${finding.circuit}::${finding.source}`;
}

/** A declaration as the language server lists a document's symbols. */
export interface DeclaredSymbol {
  readonly name: string;
  /** The server's word for its kind: `witness`, `circuit`. */
  readonly detail?: string;
  readonly selectionRange: { readonly start: { readonly line: number; readonly character: number } };
  readonly children?: readonly DeclaredSymbol[];
}

/** Where a document declares a witness or a circuit by that name, from its symbols. */
export function declarationOf(
  path: string,
  symbols: readonly DeclaredSymbol[] | undefined,
  kind: string,
  name: string,
): SourceLocation | undefined {
  for (const symbol of symbols ?? []) {
    if (symbol.name === name && symbol.detail === kind) {
      const start = symbol.selectionRange.start;
      return { uri: path, line: start.line + 1, column: start.character + 1 };
    }
    const inner = declarationOf(path, symbol.children, kind, name);
    if (inner !== undefined) return inner;
  }
  return undefined;
}

/** The SARIF log of one finding: the audit's own log with that result alone. */
export function sarifOf(bundle: AuditResultBundle, index: number): Record<string, unknown> {
  const [run, ...rest] = bundle.sarif.runs;
  if (run === undefined) return { ...bundle.sarif };
  const result = run.results[index];
  return {
    ...bundle.sarif,
    runs: [{ ...run, results: result === undefined ? [] : [result] }, ...rest.map((one) => ({ ...one, results: [] }))],
  };
}

/** The counts of a contract's findings by severity, allowed ones apart. */
export function severityCounts(bundle: AuditResultBundle): {
  readonly bySeverity: Readonly<Record<AuditSeverity, number>>;
  readonly allowed: number;
} {
  const bySeverity: Record<AuditSeverity, number> = { high: 0, medium: 0, low: 0 };
  let allowed = 0;
  for (const finding of bundle.findings) {
    if (finding.allowed) allowed += 1;
    else bySeverity[finding.severity] += 1;
  }
  return { bySeverity, allowed };
}

/** "1 high, 1 low", or "no findings". */
export function countsText(bundle: AuditResultBundle): string {
  const { bySeverity } = severityCounts(bundle);
  const parts = SEVERITIES.filter((one) => bySeverity[one] > 0).map(
    (one) => `${String(bySeverity[one])} ${one}`,
  );
  return parts.length === 0 ? "no findings" : parts.join(", ");
}

/** The circuit with the most rows, for a summary. */
export function largestCircuit(profile: ContractProfileReport): CircuitProfile | undefined {
  let largest: CircuitProfile | undefined;
  for (const circuit of profile.circuits) if (largest === undefined || circuit.rows > largest.rows) largest = circuit;
  return largest;
}

/** A circuit's size as one phrase: "k=7, 74 of 128 rows". */
export function sizeText(circuit: CircuitProfile): string {
  return `k=${String(circuit.k)}, ${circuit.rows.toLocaleString()} of ${circuit.capacity.toLocaleString()} rows`;
}

/** The findings of one circuit that the allowlist does not let through. */
export function circuitFindings(bundle: AuditResultBundle, circuit: string): number {
  return bundle.findings.filter((one) => one.circuit === circuit && !one.allowed).length;
}

/** A contract's coverage as the Tests view's Coverage section draws it. */
export function coverageNode(
  files: readonly string[],
  contract: string,
  summary: CoverageSummary,
): CoverageNode {
  const exported = summary.circuits.filter((one) => one.exported);
  const path = contractPath(files, contract, exported.find((one) => one.span?.file !== undefined)?.span?.file);
  return {
    id: `coverage:${contract}`,
    label: contract,
    ...(path === undefined ? {} : { location: { uri: path, line: 1 } }),
    measures: [
      { id: "circuits", label: "Circuits", hit: summary.circuitsHit, total: summary.circuitsTotal },
      { id: "branches", label: "Branches", hit: summary.branchesHit, total: summary.branchesTotal },
      { id: "ledger", label: "Ledger operations", hit: summary.ledgerOpsHit, total: summary.ledgerOpsTotal },
      {
        id: "asserts",
        label: "Asserts",
        hit: summary.circuits.reduce((sum, one) => sum + one.assertsHit, 0),
        total: summary.assertsTotal,
      },
    ],
    children: exported.map((circuit) => {
      const location = circuitLocation(files, contract, circuit);
      return {
        id: `coverage:${contract}:${circuit.circuit}`,
        label: circuit.circuit,
        ...(location === undefined ? {} : { location }),
        measures: [
          { id: "calls", label: "Called", hit: circuit.calls > 0 ? 1 : 0, total: 1 },
          { id: "branches", label: "Branches", hit: circuit.branchesHit, total: circuit.branchesTotal },
          { id: "ledger", label: "Ledger operations", hit: circuit.ledgerOpsHit, total: circuit.ledgerOpsTotal },
          { id: "asserts", label: "Asserts", hit: circuit.assertsHit, total: circuit.assertsTotal },
        ],
      };
    }),
  };
}

/**
 * The lines of a contract's source its calls reached, for the gutter: each
 * exported circuit from its declaration to its `return`, covered once it
 * ran, partly when a branch in it never did.
 */
export function editorCoverage(summary: CoverageSummary): EditorCoverage {
  const lines = new Map<number, "covered" | "uncovered" | "partial">();
  for (const circuit of summary.circuits) {
    const start = circuit.span?.["start-line"];
    if (start === undefined) continue;
    const end = Math.max(start, circuit.returnSpan?.["start-line"] ?? start);
    const mark =
      circuit.calls === 0
        ? "uncovered"
        : circuit.branchesHit < circuit.branchesTotal
          ? "partial"
          : "covered";
    for (let line = start; line <= end; line++) lines.set(line, mark);
  }
  return { lines };
}
