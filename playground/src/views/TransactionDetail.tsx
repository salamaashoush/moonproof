import {
  Button,
  Code,
  type DescriptionItem,
  DescriptionList,
  InlineAlert,
  Stack,
  ValueInspector,
  toast,
} from "@barqjs/arc";
import { type TraceKind, type TraceStep, TraceView } from "@barqjs/arc-workbench";
import { Show } from "@barqjs/core";
import { Copy } from "@barqjs/lucide/icons/copy";

import type { TraceNode } from "../compact/protocol.ts";
import type { Transaction } from "../compact/transactions.ts";
import { inspectCompact, returnsNothing } from "../compact/values.ts";

const TRACE_KINDS: Readonly<Record<TraceNode["kind"], TraceKind>> = {
  call: { tone: "info" },
  return: { tone: "neutral" },
  witness: { tone: "warning" },
  ledger: { tone: "success" },
  emit: { tone: "info" },
  revert: { tone: "danger" },
};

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

function facts(t: Transaction): DescriptionItem[] {
  const out: DescriptionItem[] = [
    { id: "sender", term: "Sender", details: t.sender },
    { id: "block", term: "Block", details: `#${t.blockHeight.toLocaleString()}` },
  ];
  if (t.durationMs > 0) {
    out.push({ id: "duration", term: "Duration", details: `${String(t.durationMs)} ms` });
  }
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
      details: `k=${String(profile.k)} · ${profile.rows.toLocaleString()} of ${profile.capacity.toLocaleString()} rows (${profile.utilizationPct.toFixed(1)}%)`,
    });
  }
  return out;
}

function returned(t: Transaction): boolean {
  return t.status === "passed" && t.kind !== "deploy" && !returnsNothing(t.result);
}

export interface TransactionDetailProps {
  readonly transaction: Transaction;
}

/** A run's Compact detail in the run log: what was sent, what it returned, the ledger it changed, its trace. */
export function TransactionDetail(props: TransactionDetailProps) {
  return (
    <Stack gap={2}>
      <Show when={props.transaction.error}>
        {(error) => <InlineAlert tone="danger">{error()}</InlineAlert>}
      </Show>
      <Show when={(props.transaction.dynamicLeaks?.length ?? 0) > 0}>
        <InlineAlert tone="danger" title="A witness reached the public ledger">
          {(props.transaction.dynamicLeaks ?? []).map((leak) => leak.message).join(" ")}
        </InlineAlert>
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
      <Show when={(props.transaction.trace?.length ?? 0) > 0}>
        <TraceView
          aria-label="Trace"
          steps={traceSteps(props.transaction.trace ?? [])}
          kinds={TRACE_KINDS}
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
