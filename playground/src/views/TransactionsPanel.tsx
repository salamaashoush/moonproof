import { Badge, Button, EmptyState } from "@barqjs/arc";
import { For, Show } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";
import { Eraser } from "@barqjs/lucide/icons/eraser";
import { History } from "@barqjs/lucide/icons/history";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";

import type { TxRecord } from "../compact/protocol.ts";
import { shell } from "../shell.ts";

export interface TransactionsPanelProps {
  readonly transactions: readonly TxRecord[];
  readonly onSelectTrace: (tx: TxRecord) => void;
  readonly onRerun: (tx: TxRecord) => void;
  readonly onClear: () => void;
}

export function TransactionsPanel(props: TransactionsPanelProps) {
  return (
    <div style="display:flex;flex-direction:column;height:100%;min-height:0;">
      <div class={shell.panelToolbar}>
        <span style="font-size:12px;font-weight:600;">
          Transaction History ({props.transactions.length})
        </span>
        <Show when={props.transactions.length > 0}>
          <Button size="sm" variant="ghost" onPress={props.onClear}>
            <Eraser size={12} /> Clear
          </Button>
        </Show>
      </div>
      <div class={shell.scroll} style="padding:8px;display:flex;flex-direction:column;gap:6px;">
        <Show
          when={props.transactions.length > 0}
          fallback={
            <EmptyState
              placement="section"
              icon={<History />}
              heading="No transactions recorded"
              description="Deploy contracts or invoke circuits to track state diffs, ZKIR k/rows, and dynamic privacy checks."
            />
          }
        >
          <For each={props.transactions}>
            {(tx) => (
              <div class={shell.card} style="padding:8px 10px;">
                <div class={shell.rowBetween}>
                  <div class={shell.rowWrap}>
                    <Badge variant={tx.ok ? "secondary" : "destructive"}>
                      {tx.ok ? (tx.kind === "simulate" ? "SIM OK" : "OK") : "REVERT"}
                    </Badge>
                    <strong style="font-size:12px;font-family:var(--font-mono);">
                      {tx.contractName}.{tx.circuit}
                    </strong>
                    <span class={shell.optionTag}>by {tx.sender}</span>
                    <span class={shell.optionTag}>#{tx.blockHeight}</span>
                    <Show when={tx.circuitProfile}>
                      {(p) => (
                        <span class={shell.optionTag}>
                          k={p().k} ({p().rows} rows)
                        </span>
                      )}
                    </Show>
                    <Show when={(tx.dynamicLeaks?.length ?? 0) > 0}>
                      <Badge variant="destructive">
                        {tx.dynamicLeaks!.length} WITNESS LEAK
                      </Badge>
                    </Show>
                  </div>
                  <div class={shell.rowWrap}>
                    <Show when={tx.traceText}>
                      <Button size="sm" variant="ghost" onPress={() => props.onSelectTrace(tx)}>
                        <Activity size={11} /> Trace
                      </Button>
                    </Show>
                    <Show when={tx.kind === "call" || tx.kind === "simulate"}>
                      <Button size="sm" variant="ghost" onPress={() => props.onRerun(tx)}>
                        <RotateCw size={11} /> Re-run
                      </Button>
                    </Show>
                  </div>
                </div>
                <Show when={tx.error}>
                  {(err) => (
                    <div style="font-size:11px;font-family:var(--font-mono);color:var(--destructive);">
                      {err()}
                    </div>
                  )}
                </Show>
                <Show when={tx.ok && tx.result !== undefined && tx.result !== null}>
                  <div style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                    return: {JSON.stringify(tx.result)}
                  </div>
                </Show>
              </div>
            )}
          </For>
        </Show>
      </div>
    </div>
  );
}
