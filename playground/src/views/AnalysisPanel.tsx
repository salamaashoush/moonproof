import {
  Button,
  type DescriptionItem,
  DescriptionList,
  EmptyState,
  Meter,
  type SourceLocation,
  Stack,
  Text,
  toast,
} from "@barqjs/arc";
import { type } from "@barqjs/arc/style";
import {
  FindingDetail,
  type OpenFocus,
  type ResultAction,
  type ResultGrouping,
  type ResultItem,
  type ResultStatusLook,
  ResultTree,
  type ResultTreeControls,
  STATUS_GLYPHS,
} from "@barqjs/arc-workbench";
import { Show, createMemo } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Cpu } from "@barqjs/lucide/icons/cpu";
import { Crosshair } from "@barqjs/lucide/icons/crosshair";
import { History } from "@barqjs/lucide/icons/history";
import { Shield } from "@barqjs/lucide/icons/shield";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";

import {
  type ContractAnalysis,
  type ObservedLeak,
  SEVERITIES,
  SEVERITY_WORDS,
  circuitFindings,
  countsText,
  findingId,
  findingLocation,
  plural,
  sarifOf,
  severityCounts,
  sizeText,
  sourceOf,
  witnessOf,
} from "../compact/analysis.ts";
import type {
  AuditRuleInfo,
  AuditSeverity,
  AuditedFinding,
  CircuitProfile,
} from "../compact/protocol.ts";

/** The audit's severities as rows draw them: the editor's glyphs, the audit's words. */
export const SEVERITY_LOOKS: Readonly<Record<AuditSeverity, ResultStatusLook>> = {
  high: { label: SEVERITY_WORDS.high, ...STATUS_GLYPHS.error },
  medium: { label: SEVERITY_WORDS.medium, ...STATUS_GLYPHS.warning },
  low: { label: SEVERITY_WORDS.low, ...STATUS_GLYPHS.info },
};

function severityOf(value: string): AuditSeverity {
  return value === "high" || value === "medium" ? value : "low";
}

export const ANALYSIS_GROUPINGS: readonly ResultGrouping[] = [
  { id: "circuit", label: "Circuit" },
  { id: "rule", label: "Rule" },
  { id: "severity", label: "Severity" },
];

/** What the panel's rows stand for, by row id. */
type Row =
  | { readonly kind: "contract"; readonly analysis: ContractAnalysis }
  | { readonly kind: "circuit"; readonly analysis: ContractAnalysis; readonly circuit: CircuitProfile }
  | { readonly kind: "finding"; readonly analysis: ContractAnalysis; readonly finding: AuditedFinding; readonly index: number }
  | { readonly kind: "observed"; readonly analysis: ContractAnalysis; readonly observed: ObservedLeak };

export interface AnalysisPanelProps {
  readonly analysis: ContractAnalysis | undefined;
  readonly rules: readonly AuditRuleInfo[];
  /** The workspace's files, to place findings in them. */
  readonly files: readonly string[];
  readonly controls: ResultTreeControls;
  readonly selected: string | undefined;
  readonly onSelectedChange: (id: string | undefined) => void;
  readonly analysing: boolean;
  /** Why the audit failed. */
  readonly error: string | undefined;
  /** Whether the project has contracts that did not compile. */
  readonly hasSources: boolean;
  /** Where a witness of a contract is declared. */
  readonly witnessAt: (contract: string, witness: string) => SourceLocation | undefined;
  /** Where a circuit of a contract is declared. */
  readonly circuitAt: (contract: string, circuit: string) => SourceLocation | undefined;
  readonly onGoTo: (location: SourceLocation, how: OpenFocus) => void;
  readonly onAllow: (finding: AuditedFinding) => void;
  readonly onShowRun: (run: string) => void;
  readonly onAnalyse: () => void;
  readonly onBuild: () => void;
  readonly onShowProblems: () => void;
  readonly onShowOutput: () => void;
}

/** "analysed 03:27". */
function analysedAt(at: number): string {
  return `analysed ${new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`;
}

/**
 * The Analysis panel: one contract's privacy findings, observed leaks and
 * circuit sizes as a result tree, grouped by circuit, rule or severity, with
 * the chosen row's detail beside it.
 */
export function AnalysisPanel(props: AnalysisPanelProps) {
  const ruleOf = (id: string) => props.rules.find((rule) => rule.id === id);

  const rows = createMemo((): ReadonlyMap<string, Row> => {
    const out = new Map<string, Row>();
    const analysis = props.analysis;
    if (analysis === undefined) return out;
    out.set(`contract:${analysis.contract}`, { kind: "contract", analysis });
    for (const circuit of analysis.profile.circuits) {
      out.set(`circuit:${analysis.contract}:${circuit.circuit}`, { kind: "circuit", analysis, circuit });
    }
    analysis.audit.findings.forEach((finding, index) => {
      out.set(findingId(analysis.contract, index), { kind: "finding", analysis, finding, index });
    });
    for (const observed of analysis.observed) out.set(observed.id, { kind: "observed", analysis, observed });
    return out;
  });

  function findingItem(analysis: ContractAnalysis, finding: AuditedFinding, index: number): ResultItem {
    const location = findingLocation(props.files, finding);
    return {
      id: findingId(analysis.contract, index),
      label: finding.message,
      status: finding.severity,
      code: { value: finding.rule_id },
      ...(location === undefined ? {} : { location }),
      ...(finding.allowed ? { muted: true, description: "allowed" } : {}),
      keys: { circuit: finding.circuit, rule: finding.rule_id, severity: finding.severity },
    };
  }

  function observedItem(observed: ObservedLeak): ResultItem {
    return {
      id: observed.id,
      label: observed.leak.message,
      status: severityOf(observed.leak.severity),
      code: { value: observed.leak.rule },
      description: "observed",
      keys: { circuit: observed.circuit, rule: observed.leak.rule, severity: severityOf(observed.leak.severity) },
    };
  }

  function circuitItem(analysis: ContractAnalysis, circuit: CircuitProfile, children: readonly ResultItem[]): ResultItem {
    const count = circuitFindings(analysis.audit, circuit.circuit);
    return {
      id: `circuit:${analysis.contract}:${circuit.circuit}`,
      label: circuit.circuit,
      icon: Cpu,
      description: sizeText(circuit),
      meter: {
        value: circuit.rows,
        max: circuit.capacity,
        label: `${circuit.circuit} rows used`,
        tone: circuit.nearCliff ? "warning" : "neutral",
      },
      ...(count === 0 ? {} : { count }),
      children,
    };
  }

  function contractDescription(analysis: ContractAnalysis): string {
    return [
      plural(analysis.audit.circuitsAnalyzed, "circuit"),
      plural(analysis.audit.witnessesFound.length, "witness", "witnesses"),
      plural(props.rules.length, "rule"),
      analysedAt(analysis.at),
    ].join(", ");
  }

  /** Every finding, the most severe first, so groups by rule or severity come in that order too. */
  function leaves(analysis: ContractAnalysis): ResultItem[] {
    const rank = (item: ResultItem) => SEVERITIES.indexOf(severityOf(item.keys?.severity ?? "low"));
    return [
      ...analysis.audit.findings.map((finding, index) => findingItem(analysis, finding, index)),
      ...analysis.observed.map(observedItem),
    ].sort((a, b) => rank(a) - rank(b));
  }

  const items = createMemo((): readonly ResultItem[] => {
    const analysis = props.analysis;
    if (analysis === undefined) return [];
    const all = leaves(analysis);
    const by = props.controls.groupBy();
    if (by !== undefined && by !== "circuit") return all;
    const clean = analysis.audit.findings.length === 0 && analysis.observed.length === 0;
    return [
      {
        id: `contract:${analysis.contract}`,
        label: analysis.contract,
        icon: Box,
        description: contractDescription(analysis),
        children: [
          ...analysis.profile.circuits.map((circuit) =>
            circuitItem(
              analysis,
              circuit,
              all.filter((item) => item.keys?.circuit === circuit.circuit),
            ),
          ),
          ...all.filter((item) => !analysis.profile.circuits.some((c) => c.circuit === item.keys?.circuit)),
          ...(clean
            ? [
                {
                  id: `clean:${analysis.contract}`,
                  label: `No privacy findings. ${plural(props.rules.length, "rule")} checked across ${plural(analysis.audit.circuitsAnalyzed, "circuit")}.`,
                  icon: ShieldCheck,
                },
              ]
            : []),
        ],
      },
    ];
  });

  const groupings = createMemo((): readonly ResultGrouping[] => {
    const analysis = props.analysis;
    return ANALYSIS_GROUPINGS.map((grouping): ResultGrouping => {
      if (grouping.id === "rule") {
        return {
          ...grouping,
          group: (item) => {
            const rule = item.keys?.rule ?? "";
            const circuit = item.keys?.circuit ?? "";
            const profile = analysis?.profile.circuits.find((c) => c.circuit === circuit);
            return [
              { id: `rule:${rule}`, label: ruleOf(rule)?.title ?? rule, code: { value: rule }, icon: Shield },
              analysis !== undefined && profile !== undefined
                ? { ...circuitItem(analysis, profile, []), id: `rule:${rule}:circuit:${circuit}` }
                : { id: `rule:${rule}:circuit:${circuit}`, label: circuit, icon: Cpu },
            ];
          },
        };
      }
      if (grouping.id === "severity") {
        return {
          ...grouping,
          group: (item) => {
            const severity = severityOf(item.keys?.severity ?? "low");
            return [{ id: `severity:${severity}`, label: SEVERITY_WORDS[severity], icon: SEVERITY_LOOKS[severity].icon }];
          },
        };
      }
      return grouping;
    });
  });

  function goToSink(finding: AuditedFinding): void {
    const location = findingLocation(props.files, finding);
    if (location !== undefined) props.onGoTo(location, { preserveFocus: false });
  }

  async function copySarif(analysis: ContractAnalysis, index: number): Promise<void> {
    await navigator.clipboard.writeText(JSON.stringify(sarifOf(analysis.audit, index), null, 2));
    toast.success("Copied the finding as SARIF");
  }

  function findingActions(row: Extract<Row, { kind: "finding" }>): ResultAction[] {
    const location = findingLocation(props.files, row.finding);
    return [
      {
        id: "go",
        label: "Go to sink",
        icon: Crosshair,
        isDisabled: location === undefined,
        onAction: () => goToSink(row.finding),
      },
      ...(row.finding.allowed
        ? []
        : [{ id: "allow", label: "Allow this disclosure", onAction: () => props.onAllow(row.finding) }]),
      { id: "sarif", label: "Copy as SARIF", icon: Copy, onAction: () => void copySarif(row.analysis, row.index) },
    ];
  }

  function actions(item: ResultItem): readonly ResultAction[] {
    const row = rows().get(item.id);
    if (row?.kind === "finding") return findingActions(row);
    if (row?.kind === "observed" && row.observed.run !== undefined) {
      const run = row.observed.run;
      return [{ id: "run", label: "Show the run", icon: History, onAction: () => props.onShowRun(run) }];
    }
    return [];
  }

  function findingDetail(row: Extract<Row, { kind: "finding" }>) {
    const { finding, analysis } = row;
    const source = sourceOf(finding.source);
    const witness = witnessOf(finding);
    const declared = witness === undefined ? undefined : props.witnessAt(analysis.contract, witness);
    const circuitAt = props.circuitAt(analysis.contract, finding.circuit);
    const sinkAt = findingLocation(props.files, finding);
    const rule = ruleOf(finding.rule_id);
    const facts: DescriptionItem[] = [
      { id: "severity", term: "Severity", details: SEVERITY_WORDS[finding.severity] },
      { id: "circuit", term: "Circuit", details: finding.circuit },
      { id: "source", term: "Source", details: finding.source },
      { id: "sink", term: "Sink", details: finding.sinkText },
      ...(finding.allowed
        ? [{ id: "allowed", term: "Allowed", details: "By [audit] allow in moonproof.toml" }]
        : []),
    ];
    return (
      <FindingDetail
        status={finding.severity}
        look={SEVERITY_LOOKS[finding.severity]}
        title={rule?.title ?? finding.rule}
        code={{ value: finding.rule_id }}
        message={finding.message}
        flow={[
          {
            id: "source",
            kind: "source",
            text: `${source.kind} ${source.name}`,
            ...(declared === undefined ? {} : { location: declared }),
          },
          {
            id: "circuit",
            kind: "circuit",
            text: finding.circuit,
            ...(circuitAt === undefined ? {} : { location: circuitAt }),
          },
          {
            id: "sink",
            kind: "sink",
            text: finding.sinkText,
            ...(sinkAt === undefined ? {} : { location: sinkAt }),
          },
        ]}
        onFlowSelect={(step) => {
          if (step.location !== undefined) props.onGoTo(step.location, { preserveFocus: false });
        }}
        fix={finding.remediation}
        actions={findingActions(row)}
      >
        <DescriptionList layout="inline" density="compact" divided={false} items={facts} />
      </FindingDetail>
    );
  }

  function observedDetail(row: Extract<Row, { kind: "observed" }>) {
    const { leak } = row.observed;
    const severity = severityOf(leak.severity);
    return (
      <FindingDetail
        status={severity}
        look={SEVERITY_LOOKS[severity]}
        title="Observed disclosure"
        code={{ value: leak.rule }}
        message={leak.message}
        actions={actions({ id: row.observed.id, label: leak.message })}
      >
        <DescriptionList
          layout="inline"
          density="compact"
          divided={false}
          items={[
            { id: "circuit", term: "Circuit", details: row.observed.circuit },
            { id: "witness", term: "Witness", details: leak.witness },
            { id: "sink", term: "Seen in", details: leak.sink },
          ]}
        />
      </FindingDetail>
    );
  }

  function circuitDetail(row: Extract<Row, { kind: "circuit" }>) {
    const { circuit } = row;
    const budget = circuit.budget;
    const percent = (value: number) => `${value.toFixed(2)}%`;
    return (
      <FindingDetail
        title={circuit.circuit}
        message={sizeText(circuit)}
      >
        <DescriptionList
          layout="inline"
          density="compact"
          divided={false}
          items={[
          { id: "k", term: "k", details: String(circuit.k) },
          {
            id: "rows",
            term: "Rows",
            details: (
              <Meter
                label={`${circuit.circuit} rows used`}
                labelHidden
                size="sm"
                value={circuit.rows}
                maxValue={circuit.capacity}
                tone={circuit.nearCliff ? "warning" : "info"}
                valueLabel={`${circuit.rows.toLocaleString()} of ${circuit.capacity.toLocaleString()}`}
              />
            ),
          },
          { id: "headroom", term: "Headroom", details: plural(circuit.headroomRows, "row") },
          { id: "inputs", term: "Public inputs", details: circuit.publicInputs.toLocaleString() },
          { id: "instructions", term: "Instructions", details: circuit.instructionCount.toLocaleString() },
          { id: "zkir", term: "ZKIR", details: `v${String(circuit.zkirMajor)}` },
          ]}
        />
        <Show when={circuit.nearCliff}>
          <Text size="sm" color="warning">
            {`Past 85% of 2^${String(circuit.k)} rows: a little more logic doubles the circuit to k=${String(circuit.k + 1)}.`}
          </Text>
        </Show>
        <Show when={circuit.topOpcodes.length > 0}>
          <Stack gap={1}>
            <span class={type.overline}>Top operations</span>
            <DescriptionList
              layout="inline"
              density="compact"
              divided={false}
              items={circuit.topOpcodes.slice(0, 5).map((op) => ({
                id: op.opcode,
                term: <code>{op.opcode}</code>,
                details: op.count.toLocaleString(),
              }))}
            />
          </Stack>
        </Show>
        <Stack gap={1}>
          <span class={type.overline}>Estimated cost</span>
          <DescriptionList
            layout="inline"
            density="compact"
            divided={false}
            items={[
              { id: "dust", term: "DUST", details: `${budget.estimatedDustSpecks.toLocaleString()} SPECKs` },
              { id: "read", term: "Read time", details: percent(budget.readTimePct) },
              { id: "compute", term: "Compute time", details: percent(budget.computeTimePct) },
              { id: "block", term: "Block usage", details: percent(budget.blockUsagePct) },
              { id: "written", term: "Bytes written", details: percent(budget.bytesWrittenPct) },
              { id: "churned", term: "Bytes churned", details: percent(budget.bytesChurnedPct) },
            ]}
          />
        </Stack>
      </FindingDetail>
    );
  }

  function contractDetail(row: Extract<Row, { kind: "contract" }>) {
    const { analysis } = row;
    const counts = severityCounts(analysis.audit);
    return (
      <FindingDetail
        title={analysis.contract}
        message={`Privacy audit: ${countsText(analysis.audit)}.`}
      >
        <DescriptionList
          layout="inline"
          density="compact"
          divided={false}
          items={[
          ...SEVERITIES.map((severity) => ({
            id: severity,
            term: SEVERITY_WORDS[severity],
            details: counts.bySeverity[severity].toLocaleString(),
          })),
          { id: "allowed", term: "Allowed", details: counts.allowed.toLocaleString() },
          { id: "observed", term: "Observed", details: analysis.observed.length.toLocaleString() },
          {
            id: "rules",
            term: "Rules checked",
            details: props.rules.map((rule) => rule.id).join(", "),
          },
          { id: "circuits", term: "Circuits", details: analysis.audit.circuitsAnalyzed.toLocaleString() },
          {
            id: "witnesses",
            term: "Witnesses",
            details: analysis.audit.witnessesFound.join(", ") || "None",
          },
          ]}
        />
      </FindingDetail>
    );
  }

  function detail(item: ResultItem) {
    const row = rows().get(item.id);
    if (row === undefined) return undefined;
    switch (row.kind) {
      case "finding":
        return findingDetail(row);
      case "observed":
        return observedDetail(row);
      case "circuit":
        return circuitDetail(row);
      case "contract":
        return contractDetail(row);
    }
  }

  function empty() {
    if (props.error !== undefined) {
      return (
        <EmptyState
          placement="section"
          icon={<Shield />}
          heading="The analysis failed"
          description={props.error}
          actions={
            <Button size="sm" variant="outline" onPress={props.onShowOutput}>
              Show output
            </Button>
          }
        />
      );
    }
    if (props.hasSources) {
      return (
        <EmptyState
          placement="section"
          icon={<Shield />}
          heading="Nothing compiled to analyse"
          description="The project's contracts have no compiled artifact yet."
          actions={
            <Button size="sm" variant="outline" onPress={props.onShowProblems}>
              Show problems
            </Button>
          }
        />
      );
    }
    return (
      <EmptyState
        placement="section"
        icon={<Shield />}
        heading="Nothing analysed yet"
        description="Build the project or open a .compact file to analyse it."
        actions={
            <Button size="sm" variant="outline" onPress={props.onBuild}>
              Build
            </Button>
          }
      />
    );
  }

  return (
    <ResultTree
      aria-label="Analysis"
      flush
      items={items()}
      statuses={SEVERITY_LOOKS}
      groupings={groupings()}
      controls={props.controls}
      mutedLabel="Allowed"
      selected={props.selected ?? null}
      onSelectedChange={(id) => props.onSelectedChange(id ?? undefined)}
      onOpen={(_item, how) => {
        if (how.location !== undefined) props.onGoTo(how.location, how);
      }}
      actions={actions}
      detail={detail}
      detailEmpty="Choose a finding or a circuit to see it here."
      storageKey="moonproof-playground:analysis"
      isLoading={props.analysing && props.analysis === undefined}
      busy={props.analysing}
      empty={empty()}
    />
  );
}

