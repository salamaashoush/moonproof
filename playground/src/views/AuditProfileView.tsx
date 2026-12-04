import {
  Badge,
  Button,
  DataTable,
  type DataTableColumn,
  EmptyState,
  Grid,
  Meter,
  Stack,
  StatCard,
  Text,
  toast,
} from "@barqjs/arc";
import { layout, place } from "@barqjs/arc/style";
import { CheckResults, type CheckResult } from "@barqjs/arc-workbench";
import { For, Show, createMemo } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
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
import { shell } from "../shell.ts";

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
        class={layout.fill}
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
    <div class={shell.pane}>
      <div class={shell.panelToolbar}>
        <div class={shell.rowWrap}>
          <Text as="span" size="xs" weight="strong">
            {props.contractName ? `Audit and profile of ${props.contractName}` : "Audit and profile"}
          </Text>
          <Show when={props.audit}>
            {(a) => (
              <Badge variant={a().report.findings.length === 0 ? "secondary" : "destructive"}>
                {a().report.findings.length === 0
                  ? "MP001–MP005 PASS"
                  : `${a().report.findings.length} Privacy Finding(s)`}
              </Badge>
            )}
          </Show>
          <Show when={props.profile}>
            {(p) => (
              <Badge variant={p().cliffWarnings > 0 ? "destructive" : "outline"}>
                max k={p().maxK} · {p().totalRows.toLocaleString()} rows
              </Badge>
            )}
          </Show>
        </div>
        <div class={shell.rowWrap}>
          <Show when={props.audit}>
            <Button size="sm" variant="ghost" onPress={exportSarif}>
              <Download aria-hidden="true" /> SARIF
            </Button>
          </Show>
          <Show when={props.coverage}>
            <Button size="sm" variant="ghost" onPress={exportLcov}>
              <Download aria-hidden="true" /> LCOV
            </Button>
          </Show>
          <Button size="sm" variant="outline" isDisabled={props.busy} onPress={props.onRefresh}>
            <RefreshCw aria-hidden="true" /> Re-analyze
          </Button>
        </div>
      </div>

      <div class={shell.scroll}>
        <Show
          when={props.audit || props.profile}
          fallback={
            <EmptyState
              placement="section"
              icon={<Shield />}
              heading="No contract analyzed yet"
              description="Click Re-analyze to run MP001–MP005 static taint auditing and Halo2 ZKIR circuit profiling."
            />
          }
        >
          <Stack gap={4} class={place.padded}>
            <Stack gap={1.5}>
              <span class={shell.sectionHeading}>
                Privacy audit: MP001–MP005 static taint and witness leaks seen at run time
              </span>
              <CheckResults checks={checkItems()} />
            </Stack>

            <Show when={props.profile && props.profile.circuits.length > 0 ? props.profile : undefined}>
              {(profile) => (
                <Stack gap={1.5}>
                  <span class={shell.sectionHeading}>
                    Halo2 ZKIR circuit profile ({profile().ledgerEra}), 85% of 2^k rows is the cliff
                  </span>
                  <DataTable
                    label="Circuit profile"
                    density="compact"
                    columns={PROFILE_COLUMNS}
                    data={profile().circuits}
                    getRowId={(row) => row.circuit}
                  />
                </Stack>
              )}
            </Show>

            <Show when={props.coverage}>
              {(cov) => (
                <Stack gap={1.5}>
                  <span class={shell.sectionHeading}>MoonIr coverage</span>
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
                </Stack>
              )}
            </Show>
          </Stack>
        </Show>
      </div>
    </div>
  );
}
