import { Badge, Button, EmptyState, toast } from "@barqjs/arc";
import { CheckResults, type CheckResult } from "@barqjs/arc-workbench";
import { For, Show, createMemo } from "@barqjs/core";
import { Download } from "@barqjs/lucide/icons/download";
import { Flame } from "@barqjs/lucide/icons/flame";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Shield } from "@barqjs/lucide/icons/shield";

import type {
  AuditResultBundle,
  ContractProfileReport,
  CoverageSummary,
  DynamicLeakFinding,
} from "../compact/protocol.ts";
import { downloadBlob } from "../compact/projects.ts";
import { shell } from "../shell.ts";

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

  const pct = (hit: number, total: number) =>
    total === 0 ? 100 : Math.round((hit / total) * 100);

  return (
    <div style="display:flex;flex-direction:column;height:100%;min-height:0;">
      <div class={shell.panelToolbar}>
        <div class={shell.rowWrap}>
          <span style="font-size:12px;font-weight:600;">
            {props.contractName ? `Audit & ZKIR Profile — ${props.contractName}` : "Audit & ZKIR Profile"}
          </span>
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
              <Download size={12} /> SARIF
            </Button>
          </Show>
          <Show when={props.coverage}>
            <Button size="sm" variant="ghost" onPress={exportLcov}>
              <Download size={12} /> LCOV
            </Button>
          </Show>
          <Button size="sm" variant="outline" disabled={props.busy} onPress={props.onRefresh}>
            <RefreshCw size={12} /> Re-analyze
          </Button>
        </div>
      </div>

      <div class={shell.scroll} style="padding:12px;display:flex;flex-direction:column;gap:14px;">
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
          {/* Static + Dynamic Privacy Audit */}
          <div style="display:flex;flex-direction:column;gap:6px;">
            <span class={shell.sectionHeading}>
              Privacy Audit (MP001–MP005 Static Taint + Dynamic Witness Leaks)
            </span>
            <CheckResults checks={checkItems()} />
          </div>

          {/* Halo2 ZKIR Profiler */}
          <Show when={props.profile && props.profile.circuits.length > 0}>
            <div style="display:flex;flex-direction:column;gap:8px;">
              <div class={shell.rowBetween}>
                <span class={shell.sectionHeading}>
                  <Flame size={11} style={{ display: "inline", verticalAlign: "-1px", marginRight: "4px" }} />
                  Halo2 ZKIR Circuit Profile ({props.profile!.ledgerEra})
                </span>
                <span style="font-size:11px;color:var(--muted-foreground);">
                  85% utilization marks the Halo2 2^k proving cliff
                </span>
              </div>
              <div style="overflow-x:auto;border:1px solid var(--border);border-radius:var(--radius);">
                <table style="width:100%;border-collapse:collapse;font-size:12px;font-family:var(--font-mono);">
                  <thead>
                    <tr style="background:var(--sunken);border-bottom:1px solid var(--border);text-align:left;">
                      <th style="padding:7px 10px;">Circuit</th>
                      <th style="padding:7px 10px;">ZKIR</th>
                      <th style="padding:7px 10px;">k</th>
                      <th style="padding:7px 10px;">Rows / 2^k</th>
                      <th style="padding:7px 10px;min-width:130px;">Utilization</th>
                      <th style="padding:7px 10px;">Est. DUST</th>
                      <th style="padding:7px 10px;">Top Opcodes</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={props.profile!.circuits}>
                      {(c) => (
                        <tr style="border-bottom:1px solid var(--border);">
                          <td style="padding:7px 10px;font-weight:600;">{c.circuit}</td>
                          <td style="padding:7px 10px;">v{c.zkirMajor}</td>
                          <td style="padding:7px 10px;">k={c.k}</td>
                          <td style="padding:7px 10px;">
                            {c.rows.toLocaleString()} / {c.capacity.toLocaleString()}
                          </td>
                          <td style="padding:7px 10px;">
                            <div style="display:flex;align-items:center;gap:8px;">
                              <div class={shell.barTrack} style="max-width:84px;">
                                <div
                                  class={
                                    c.nearCliff
                                      ? shell.barFillDanger
                                      : c.utilizationPct > 65
                                        ? shell.barFillWarn
                                        : shell.barFillOk
                                  }
                                  style={`width:${Math.min(100, c.utilizationPct)}%;`}
                                />
                              </div>
                              <span>{c.utilizationPct.toFixed(1)}%</span>
                              <Show when={c.nearCliff}>
                                <Badge variant="destructive">CLIFF</Badge>
                              </Show>
                            </div>
                          </td>
                          <td style="padding:7px 10px;">
                            {c.budget.estimatedDustSpecks.toLocaleString()} specks
                          </td>
                          <td style="padding:7px 10px;color:var(--muted-foreground);">
                            {c.topOpcodes
                              .slice(0, 3)
                              .map((o) => `${o.opcode}(${o.count})`)
                              .join(", ") || "—"}
                          </td>
                        </tr>
                      )}
                    </For>
                  </tbody>
                </table>
              </div>
            </div>
          </Show>

          {/* IR Coverage */}
          <Show when={props.coverage}>
            {(cov) => (
              <div style="display:flex;flex-direction:column;gap:8px;">
                <span class={shell.sectionHeading}>Deep Runtime IR Coverage</span>
                <div class={shell.statGrid}>
                  <div class={shell.statBox}>
                    <span class={shell.statLabel}>Circuits</span>
                    <span class={shell.statValue}>
                      {cov().circuitsHit}/{cov().circuitsTotal} ({pct(cov().circuitsHit, cov().circuitsTotal)}%)
                    </span>
                    <div class={shell.barTrack}>
                      <div
                        class={shell.barFillOk}
                        style={`width:${pct(cov().circuitsHit, cov().circuitsTotal)}%;`}
                      />
                    </div>
                  </div>
                  <div class={shell.statBox}>
                    <span class={shell.statLabel}>Branches</span>
                    <span class={shell.statValue}>
                      {cov().branchesHit}/{cov().branchesTotal} ({pct(cov().branchesHit, cov().branchesTotal)}%)
                    </span>
                    <div class={shell.barTrack}>
                      <div
                        class={shell.barFillOk}
                        style={`width:${pct(cov().branchesHit, cov().branchesTotal)}%;`}
                      />
                    </div>
                  </div>
                  <div class={shell.statBox}>
                    <span class={shell.statLabel}>Asserts (Pass/Rev)</span>
                    <span class={shell.statValue}>
                      {cov().assertsPassed}✓ / {cov().assertsReverted}✗ ({cov().assertsTotal})
                    </span>
                  </div>
                  <div class={shell.statBox}>
                    <span class={shell.statLabel}>Ledger ADT Ops</span>
                    <span class={shell.statValue}>
                      {cov().ledgerOpsHit}/{cov().ledgerOpsTotal}
                    </span>
                  </div>
                </div>
              </div>
            )}
          </Show>
        </Show>
      </div>
    </div>
  );
}
