import {
  ActionMenu,
  Button,
  DataTable,
  type DataTableColumn,
  type DescriptionItem,
  DescriptionList,
  Meter,
  type SourceLocation,
  Stack,
} from "@barqjs/arc";
import { place, type } from "@barqjs/arc/style";
import {
  type OpenFocus,
  ResultTree,
  type ResultItem,
  SymbolPage,
} from "@barqjs/arc-workbench";
import { createMemo } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Shield } from "@barqjs/lucide/icons/shield";

import {
  type ContractAnalysis,
  SEVERITIES,
  SEVERITY_WORDS,
  countsText,
  findingId,
  findingLocation,
  largestCircuit,
  plural,
  severityCounts,
  sizeText,
} from "../compact/analysis.ts";
import type { AuditRuleInfo, CircuitCoverage, CircuitProfile } from "../compact/protocol.ts";
import { SEVERITY_LOOKS } from "./AnalysisPanel.tsx";

export interface AnalysisReportProps {
  readonly contract: string;
  readonly analysis: ContractAnalysis | undefined;
  readonly rules: readonly AuditRuleInfo[];
  /** The entries of `[audit] allow`. */
  readonly allowlist: readonly string[];
  readonly files: readonly string[];
  readonly compilerVersion: string | undefined;
  readonly analysing: boolean;
  readonly section: string | undefined;
  readonly onSectionChange: (section: string) => void;
  readonly onGoTo: (location: SourceLocation, how: OpenFocus) => void;
  readonly onAnalyse: () => void;
  readonly onExportSarif: () => void;
  readonly onExportLcov: () => void;
  readonly onDisallow: (key: string) => void;
}

const CIRCUIT_COLUMNS: readonly DataTableColumn<CircuitProfile>[] = [
  { accessorKey: "circuit", header: "Circuit" },
  { accessorKey: "k", header: "k", align: "end", width: "3rem" },
  { accessorKey: "rows", header: "Rows", align: "end", cell: (ctx) => ctx.row.original.rows.toLocaleString() },
  {
    accessorKey: "capacity",
    header: "Capacity",
    align: "end",
    cell: (ctx) => ctx.row.original.capacity.toLocaleString(),
  },
  {
    accessorKey: "utilizationPct",
    header: "Utilisation",
    width: "minmax(8rem, 1fr)",
    cell: (ctx) => (
      <Meter
        label={`${ctx.row.original.circuit} utilisation`}
        labelHidden
        size="sm"
        value={ctx.row.original.utilizationPct}
        maxValue={100}
        tone={ctx.row.original.nearCliff ? "warning" : "info"}
        valueLabel={`${ctx.row.original.utilizationPct.toFixed(1)}%`}
      />
    ),
  },
  {
    accessorKey: "headroomRows",
    header: "Headroom",
    align: "end",
    cell: (ctx) => ctx.row.original.headroomRows.toLocaleString(),
  },
  { accessorKey: "publicInputs", header: "Public inputs", align: "end" },
  {
    id: "dust",
    header: "Est. DUST",
    align: "end",
    accessorFn: (row) => row.budget.estimatedDustSpecks,
    cell: (ctx) => `${ctx.row.original.budget.estimatedDustSpecks.toLocaleString()} SPECKs`,
  },
];

const RULE_COLUMNS: readonly DataTableColumn<AuditRuleInfo>[] = [
  { accessorKey: "id", header: "Rule", width: "5rem" },
  { accessorKey: "title", header: "Name" },
  {
    accessorKey: "severity",
    header: "Severity",
    width: "6rem",
    cell: (ctx) => SEVERITY_WORDS[ctx.row.original.severity],
  },
  { accessorKey: "description", header: "Description", hideBelow: "lg" },
];

/** "1 of 2", or "none" where there is nothing to reach. */
function reached(hit: number, total: number): string {
  return total === 0 ? "none" : `${hit.toLocaleString()} of ${total.toLocaleString()}`;
}

const COVERAGE_COLUMNS: readonly DataTableColumn<CircuitCoverage>[] = [
  { accessorKey: "circuit", header: "Circuit" },
  { accessorKey: "calls", header: "Calls", align: "end", width: "5rem" },
  {
    id: "branches",
    header: "Branches",
    align: "end",
    cell: (ctx) => reached(ctx.row.original.branchesHit, ctx.row.original.branchesTotal),
  },
  {
    id: "ledger",
    header: "Ledger operations",
    align: "end",
    cell: (ctx) => reached(ctx.row.original.ledgerOpsHit, ctx.row.original.ledgerOpsTotal),
  },
  {
    id: "asserts",
    header: "Asserts",
    align: "end",
    cell: (ctx) => reached(ctx.row.original.assertsHit, ctx.row.original.assertsTotal),
  },
  {
    id: "emits",
    header: "Events",
    align: "end",
    cell: (ctx) => reached(ctx.row.original.emitsHit, ctx.row.original.emitsTotal),
  },
];

interface AllowEntry {
  readonly key: string;
}

/**
 * A contract's analysis as an editor tab, laid out as a details editor:
 * its findings by rule with their fixes, its circuits' sizes, what its
 * calls covered, and the rules with the project's allowlist.
 */
export function AnalysisReport(props: AnalysisReportProps) {
  const findings = createMemo((): readonly ResultItem[] => {
    const analysis = props.analysis;
    if (analysis === undefined) return [];
    return analysis.audit.findings.map((finding, index) => {
      const location = findingLocation(props.files, finding);
      return {
        id: findingId(analysis.contract, index),
        label: `${finding.message} Fix: ${finding.remediation}`,
        status: finding.severity,
        code: { value: finding.rule_id },
        description: finding.circuit,
        ...(location === undefined ? {} : { location }),
        ...(finding.allowed ? { muted: true } : {}),
        keys: { rule: finding.rule_id },
      };
    });
  });

  function facts(): DescriptionItem[] {
    const analysis = props.analysis;
    if (analysis === undefined) return [];
    const counts = severityCounts(analysis.audit);
    const largest = largestCircuit(analysis.profile);
    return [
      ...SEVERITIES.map((severity) => ({
        id: severity,
        term: SEVERITY_WORDS[severity],
        details: counts.bySeverity[severity].toLocaleString(),
      })),
      { id: "allowed", term: "Allowed", details: counts.allowed.toLocaleString() },
      { id: "observed", term: "Observed", details: analysis.observed.length.toLocaleString() },
      ...(largest === undefined
        ? []
        : [{ id: "largest", term: "Largest circuit", details: `${largest.circuit}, ${sizeText(largest)}` }]),
    ];
  }

  function aside(section: string) {
    if (props.analysis === undefined || (section !== "findings" && section !== "overview")) return undefined;
    return (
      <Stack gap={1}>
        <span class={type.overline}>Summary</span>
        <DescriptionList layout="inline" density="compact" divided={false} items={facts()} />
      </Stack>
    );
  }

  function meta(): string[] {
    const analysis = props.analysis;
    if (analysis === undefined) return ["Not analysed"];
    return [
      ...(props.compilerVersion === undefined ? [] : [`Compact ${props.compilerVersion}`]),
      plural(analysis.audit.circuitsAnalyzed, "circuit"),
      plural(analysis.audit.witnessesFound.length, "witness", "witnesses"),
      plural(props.rules.length, "rule"),
      `analysed ${new Date(analysis.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`,
    ];
  }

  return (
    <SymbolPage
      title={`Analysis: ${props.contract}`}
      icon={<Shield />}
      meta={meta()}
      description={props.analysis === undefined ? undefined : `Privacy audit: ${countsText(props.analysis.audit)}.`}
      actions={
        <>
          <Button size="sm" variant="outline" isPending={props.analysing} onPress={props.onAnalyse}>
            <RefreshCw aria-hidden="true" />
            Analyse again
          </Button>
          <ActionMenu
            label="Export"
            actions={[
              { id: "sarif", label: "Export SARIF", icon: <Download />, onAction: props.onExportSarif },
              {
                id: "lcov",
                label: "Export LCOV",
                icon: <Download />,
                isDisabled: props.analysis?.coverage === undefined,
                onAction: props.onExportLcov,
              },
            ]}
          />
        </>
      }
      sections={[
        {
          id: "findings",
          label: "Findings",
          count: findings().length,
          content: () => (
            <ResultTree
              aria-label={`Findings of ${props.contract}`}
              flush
              toolbar={false}
              items={findings()}
              statuses={SEVERITY_LOOKS}
              mutedLabel="Allowed"
              groupings={[
                {
                  id: "rule",
                  label: "Rule",
                  group: (item) => {
                    const rule = props.rules.find((one) => one.id === item.keys?.rule);
                    return [
                      {
                        id: `rule:${item.keys?.rule ?? ""}`,
                        label: rule?.title ?? item.keys?.rule ?? "",
                        code: { value: item.keys?.rule ?? "" },
                        icon: Shield,
                      },
                    ];
                  },
                },
              ]}
              onOpen={(_item, how) => {
                if (how.location !== undefined) props.onGoTo(how.location, how);
              }}
              empty={`No privacy findings. ${plural(props.rules.length, "rule")} checked.`}
            />
          ),
        },
        {
          id: "circuits",
          label: "Circuits",
          count: props.analysis?.profile.circuits.length ?? 0,
          content: () => (
            <div class={place.padded}>
              <DataTable
                label={`Circuits of ${props.contract}`}
                columns={CIRCUIT_COLUMNS}
                data={props.analysis?.profile.circuits ?? []}
                getRowId={(row) => row.circuit}
                density="compact"
                empty="No circuits."
              />
            </div>
          ),
        },
        {
          id: "coverage",
          label: "Coverage",
          content: () => (
            <div class={place.padded}>
              <DataTable
                label={`Coverage of ${props.contract}`}
                columns={COVERAGE_COLUMNS}
                data={props.analysis?.coverage?.circuits.filter((one) => one.exported) ?? []}
                getRowId={(row) => row.circuit}
                density="compact"
                empty="Deploy and call the contract to measure what its calls reach."
              />
            </div>
          ),
        },
        {
          id: "rules",
          label: "Rules",
          count: props.rules.length,
          content: () => (
            <Stack gap={4} class={place.padded}>
              <DataTable
                label="Rules"
                columns={RULE_COLUMNS}
                data={props.rules}
                getRowId={(row) => row.id}
                density="compact"
              />
              <Stack gap={1}>
                <span class={type.overline}>Allowed in moonproof.toml</span>
                <DataTable<AllowEntry>
                  label="Allowed disclosures"
                  columns={[{ accessorKey: "key", header: "Entry of [audit] allow" }]}
                  data={props.allowlist.map((key) => ({ key }))}
                  getRowId={(row) => row.key}
                  density="compact"
                  empty="Nothing is allowed: every finding is reported."
                  rowActions={(row) => [
                    {
                      id: "remove",
                      label: "Remove",
                      tone: "danger",
                      confirm: {
                        title: "Report this disclosure again?",
                        description: `Removes "${row.key}" from [audit] allow in moonproof.toml.`,
                      },
                      onAction: () => props.onDisallow(row.key),
                    },
                  ]}
                />
              </Stack>
            </Stack>
          ),
        },
      ]}
      section={props.section}
      onSectionChange={props.onSectionChange}
      aside={aside}
      storageKey="moonproof-playground-report"
      empty={
        props.analysis === undefined
          ? {
              heading: props.analysing ? "Analysing" : "Not analysed",
              description: `${props.contract} has no analysis yet: build the project to analyse it.`,
            }
          : undefined
      }
    />
  );
}
