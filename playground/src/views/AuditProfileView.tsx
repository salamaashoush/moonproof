import {
  Badge,
  DataTable,
  type DataTableColumn,
  EmptyState,
  Grid,
  IconButton,
  Meter,
  StatCard,
  toast,
} from "@barqjs/arc";
import { CheckResults, type CheckResult, Pane, PaneSection } from "@barqjs/arc-workbench";
import { For, Show, createMemo } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
import { FileJson } from "@barqjs/lucide/icons/file-json";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Shield } from "@barqjs/lucide/icons/shield";

import type {
  AuditResultBundle,
  CircuitProfile,
  ContractProfileReport,
  CoverageSummary,
  DynamicLeakFinding,
} from "../compact/protocol.ts";
import { downloadBlob } from "../compact/projects.ts";

function utilisationTone(c: CircuitProfile): "danger" | "warning" | "info" {
  if (c.nearCliff) return "danger";
  return c.utilizationPct > 65 ? "warning" : "info";
}

const PROFILE_COLUMNS: readonly DataTableColumn<CircuitProfile>[] = [
  { accessorKey: "circuit", header: "Circuit" },
  { id: "zkir", header: "ZKIR", cell: (ctx) => `v${String(ctx.row.original.zkirMajor)}`, width: "4rem" },
  { accessorKey: "k", header: "k", align: "end", width: "3rem" },
  {
    id: "rows",
    header: "Rows of 2^k",
    align: "end",
    cell: (ctx) =>
      `${ctx.row.original.rows.toLocaleString()} / ${ctx.row.original.capacity.toLocaleString()} (${ctx.row.original.utilizationPct.toFixed(1)}%)`,
  },
  {
    id: "utilisation",
    header: "Utilisation",
    width: "minmax(9rem, 1fr)",
    cell: (ctx) => (
      <Meter
        label={`${ctx.row.original.circuit} utilisation`}
        labelHidden
        size="sm"
        value={ctx.row.original.utilizationPct}
        maxValue={100}
        tone={utilisationTone(ctx.row.original)}
        valueLabel={`${ctx.row.original.utilizationPct.toFixed(1)}%${ctx.row.original.nearCliff ? ", near the cliff" : ""}`}
      />
    ),
  },
  {
    id: "dust",
    header: "Est. DUST",
    align: "end",
    cell: (ctx) => `${ctx.row.original.budget.estimatedDustSpecks.toLocaleString()} specks`,
  },
  {
    id: "opcodes",
    header: "Top opcodes",
    hideBelow: "lg",
    cell: (ctx) =>
      ctx.row.original.topOpcodes
        .slice(0, 3)
        .map((o) => `${o.opcode}(${String(o.count)})`)
        .join(", ") || "none",
  },
];

export interface AuditProfileViewProps {
  readonly contractName: string | undefined;
  readonly audit: AuditResultBundle | undefined;
  readonly profile: ContractProfileReport | undefined;
  readonly coverage: CoverageSummary | undefined;
  readonly dynamicLeaks: readonly DynamicLeakFinding[];
  readonly busy: boolean;
  readonly onRefresh: () => void;
}

export function AuditProfileView(props: AuditProfileViewProps) {
  const checkItems = createMemo<CheckResult[]>(() => {
    const items: CheckResult[] = [];
    const findings = props.audit?.report.findings ?? [];
    if (findings.length === 0 && props.audit) {
      items.push({
        id: "mp-clean",
        name: "MP001–MP005 Static Privacy Taint Analysis",
        verdict: "proved",
        message: `0 witness-to-public disclosure leaks across ${props.audit.report.contract}.`,
      });
    } else {
      for (let i = 0; i < findings.length; i++) {
        const f = findings[i]!;
        const code = f.rule_id ?? f.rule;
        items.push({
          id: `static-${i}-${code}`,
          name: `[${code}] ${f.circuit}: ${f.message}`,
          verdict: f.severity === "high" ? "falsified" : "unknown",
          message: f.remediation ? `Fix: ${f.remediation}` : undefined,
        });
      }
    }
    for (let i = 0; i < props.dynamicLeaks.length; i++) {
      const leak = props.dynamicLeaks[i]!;
      items.push({
        id: `dyn-${i}`,
        name: `[${leak.rule}] Dynamic leak (${leak.witness} → ${leak.sink})`,
        verdict: "falsified",
        message: leak.message,
      });
    }
    return items;
  });

  const exportSarif = () => {
    if (!props.audit) return;
    const blob = new Blob([JSON.stringify(props.audit.sarif, null, 2)], {
      type: "application/sarif+json",
    });
    downloadBlob(blob, `${props.audit.report.contract}.privacy-audit.sarif.json`);
    toast.success("Downloaded SARIF 2.1.0 privacy audit report");
  };

  const exportLcov = () => {
    if (!props.coverage?.lcov) return;
    const blob = new Blob([props.coverage.lcov], { type: "text/plain" });
    downloadBlob(blob, `${props.contractName ?? "contract"}.lcov`);
    toast.success("Downloaded LCOV IR coverage report");
  };

  const coverageCards = (cov: CoverageSummary) => [
    { id: "circuits", label: "Circuits", hit: cov.circuitsHit, total: cov.circuitsTotal },
    { id: "branches", label: "Branches", hit: cov.branchesHit, total: cov.branchesTotal },
    { id: "ledger", label: "Ledger operations", hit: cov.ledgerOpsHit, total: cov.ledgerOpsTotal },
  ];

  return (
    <Pane
      title={props.contractName ? `Audit of ${props.contractName}` : "Audit"}
      actions={
        <>
          <Show when={props.audit}>
            <IconButton label="Download the audit as SARIF" size="sm" onPress={exportSarif}>
              <FileJson />
            </IconButton>
          </Show>
          <Show when={props.coverage}>
            <IconButton label="Download the coverage as LCOV" size="sm" onPress={exportLcov}>
              <Download />
            </IconButton>
          </Show>
          <IconButton
            label="Analyse again"
            size="sm"
            isDisabled={props.busy}
            onPress={props.onRefresh}
          >
            <RefreshCw />
          </IconButton>
        </>
      }
    >
      <Show
        when={props.audit || props.profile}
        fallback={
          <EmptyState
            placement="section"
            icon={<Shield />}
            heading="No contract analysed yet"
            description="Analyse a contract for the MP001 to MP005 privacy rules and its Halo2 circuit sizes."
          />
        }
      >
        <PaneSection
          title="Privacy"
          count={checkItems().filter((item) => item.verdict !== "proved").length}
          hideZeroCount
          actions={
            <Show when={props.audit}>
              {(a) => (
                <Badge variant={a().report.findings.length === 0 ? "secondary" : "destructive"}>
                  {a().report.findings.length === 0
                    ? "MP001 to MP005 pass"
                    : `${String(a().report.findings.length)} findings`}
                </Badge>
              )}
            </Show>
          }
          bodyPadding="padded"
        >
          <CheckResults checks={checkItems()} />
        </PaneSection>

        <Show when={props.profile && props.profile.circuits.length > 0 ? props.profile : undefined}>
          {(profile) => (
            <PaneSection
              title={`Circuit profile, ${profile().ledgerEra}`}
              count={profile().circuits.length}
              actions={
                <Badge variant={profile().cliffWarnings > 0 ? "destructive" : "outline"}>
                  {`max k=${String(profile().maxK)}, ${profile().totalRows.toLocaleString()} rows`}
                </Badge>
              }
              bodyPadding="flush"
            >
              <DataTable
                label="Circuit profile: 85% of 2^k rows is the cliff"
                density="compact"
                columns={PROFILE_COLUMNS}
                data={profile().circuits}
                getRowId={(row) => row.circuit}
              />
            </PaneSection>
          )}
        </Show>

        <Show when={props.coverage}>
          {(cov) => (
            <PaneSection title="MoonIr coverage" bodyPadding="padded">
              <Grid minItemWidth="10rem" gap={2}>
                <For each={coverageCards(cov())}>
                  {(card) => (
                    <StatCard
                      label={card.label}
                      value={`${String(card.hit)} of ${String(card.total)}`}
                      meter={{ value: card.hit, max: Math.max(card.total, 1) }}
                    />
                  )}
                </For>
                <StatCard
                  label="Asserts"
                  value={`${String(cov().assertsPassed)} passed, ${String(cov().assertsReverted)} reverted`}
                  description={`${String(cov().assertsTotal)} in the contract`}
                />
              </Grid>
            </PaneSection>
          )}
        </Show>
      </Show>
    </Pane>
  );
}
