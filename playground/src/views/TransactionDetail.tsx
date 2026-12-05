import {
  Button,
  Code,
  type DescriptionItem,
  DescriptionList,
  HashDisplay,
  Inline,
  InlineAlert,
  Stack,
  Text,
  ValueInspector,
  toast,
} from "@barqjs/arc";
import { type } from "@barqjs/arc/style";
import { CodeText, type TraceStep, TraceView } from "@barqjs/arc-workbench";
import { For, Show } from "@barqjs/core";
import { Copy } from "@barqjs/lucide/icons/copy";

import type { TraceNode } from "../compact/protocol.ts";
import type { Transaction } from "../compact/transactions.ts";
import { inspectCompact, returnsNothing } from "../compact/values.ts";

function traceSteps(nodes: readonly TraceNode[], parent = "trace"): TraceStep[] {
  return nodes.map((node, at) => {
    const id = `${parent}.${String(at)}`;
    return {
      id,
      kind: node.kind,
      text: node.text,
      detail: node.detail,
      value: node.value === undefined ? undefined : inspectCompact(node.value),
      failed: node.failed,
      children: node.children === undefined ? undefined : traceSteps(node.children, id),
    };
  });
}

/** The run in one line: "Succeeded in block 3 · 74 rows · 1 ms". */
function statusLine(t: Transaction): string {
  const outcome = t.status === "passed" ? (t.kind === "simulate" ? "Simulated" : "Succeeded") : "Failed";
  return [
    `${outcome} in block ${t.blockHeight.toLocaleString()}`,
    ...(t.circuitProfile === undefined ? [] : [`${t.circuitProfile.rows.toLocaleString()} rows`]),
    ...(t.durationMs > 0 ? [`${String(t.durationMs)} ms`] : []),
  ].join(" · ");
}

function facts(t: Transaction): DescriptionItem[] {
  const out: DescriptionItem[] = [
    { id: "contract", term: "Contract", details: <HashDisplay value={`0x${t.address}`} /> },
    { id: "sender", term: "Sender", details: t.sender },
  ];
  if (t.args.length > 0) {
    out.push({ id: "args", term: "Arguments", details: <Code>{JSON.stringify(t.args)}</Code> });
  }
  if (t.witnesses !== undefined && Object.keys(t.witnesses).length > 0) {
    out.push({
      id: "witnesses",
      term: "Witnesses",
      details: <Code>{JSON.stringify(t.witnesses)}</Code>,
    });
  }
  const profile = t.circuitProfile;
  if (profile !== undefined) {
    out.push({
      id: "profile",
      term: "Circuit",
      details: `k=${String(profile.k)}, ${profile.rows.toLocaleString()} of ${profile.capacity.toLocaleString()} rows`,
    });
  }
  return out;
}

function returned(t: Transaction): boolean {
  return t.status === "passed" && t.kind !== "deploy" && !returnsNothing(t.result);
}

export interface TransactionDetailProps {
  readonly transaction: Transaction;
  /** Shows the leaks the run observed in the Analysis panel. */
  readonly onShowFindings: () => void;
}

/** A run's Compact detail in the run log: what was sent, what it returned, the ledger it changed, its trace. */
export function TransactionDetail(props: TransactionDetailProps) {
  return (
    <Stack gap={2}>
      <Text size="sm" weight="strong">
        {statusLine(props.transaction)}
      </Text>
      <Show when={props.transaction.error}>
        {(error) => <InlineAlert tone="danger">{error()}</InlineAlert>}
      </Show>
      <DescriptionList
        aria-label="Transaction"
        density="compact"
        items={facts(props.transaction)}
      />
      <Show when={returned(props.transaction)}>
        <ValueInspector
          aria-label="Return value"
          name="return"
          value={inspectCompact(props.transaction.result ?? null)}
        />
      </Show>
      <Show when={props.transaction.ledgerAfter}>
        {(after) => (
          <ValueInspector
            aria-label="Ledger"
            name="ledger"
            value={inspectCompact(after())}
            compare={
              props.transaction.ledgerBefore === undefined
                ? undefined
                : inspectCompact(props.transaction.ledgerBefore)
            }
          />
        )}
      </Show>
      <Show when={(props.transaction.dynamicLeaks?.length ?? 0) > 0}>
        <Stack gap={1}>
          <span class={type.overline}>Findings</span>
          <For each={props.transaction.dynamicLeaks ?? []}>
            {(leak) => (
              <Text size="sm">
                <CodeText text={leak.message} />
              </Text>
            )}
          </For>
          <Inline>
            <Button size="xs" variant="ghost" onPress={props.onShowFindings}>
              Show in Analysis
            </Button>
          </Inline>
        </Stack>
      </Show>
      <Show when={(props.transaction.trace?.length ?? 0) > 0}>
        <TraceView
          aria-label="Trace"
          steps={traceSteps(props.transaction.trace ?? [])}
        />
        <Show when={props.transaction.traceText}>
          {(text) => (
            <Button
              size="xs"
              variant="ghost"
              onPress={() => {
                void navigator.clipboard.writeText(text()).then(() => toast.success("Copied the trace"));
              }}
            >
              <Copy aria-hidden="true" />
              Copy trace
            </Button>
          )}
        </Show>
      </Show>
    </Stack>
  );
}
