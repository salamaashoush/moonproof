import { Badge, Button, EmptyState, toast } from "@barqjs/arc";
import { For, Show } from "@barqjs/core";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Activity } from "@barqjs/lucide/icons/activity";

import type { TraceLine } from "../compact/protocol.ts";
import { shell } from "../shell.ts";

export interface TracePanelProps {
  readonly title: string | undefined;
  readonly traceText: string;
  readonly traceEvents: readonly TraceLine[];
}

function colorForKind(kind: TraceLine["kind"]): string {
  switch (kind) {
    case "witness":
      return "var(--warning-foreground)";
    case "ledger":
      return "var(--primary)";
    case "revert":
      return "var(--destructive)";
    case "assert":
      return "var(--success-foreground)";
    default:
      return "var(--foreground)";
  }
}

export function TracePanel(props: TracePanelProps) {
  return (
    <div style="display:flex;flex-direction:column;height:100%;min-height:0;">
      <div class={shell.panelToolbar}>
        <div class={shell.rowWrap}>
          <span style="font-size:12px;font-weight:600;">
            {props.title ? `Execution Trace (-vvv) — ${props.title}` : "Execution Trace (-vvv)"}
          </span>
          <Show when={props.traceEvents.length > 0}>
            <Badge variant="secondary">{props.traceEvents.length} events</Badge>
          </Show>
        </div>
        <Show when={props.traceText}>
          <Button
            size="sm"
            variant="ghost"
            onPress={() => {
              void navigator.clipboard?.writeText(props.traceText);
              toast.success("Copied execution trace");
            }}
          >
            <Copy size={12} /> Copy trace
          </Button>
        </Show>
      </div>
      <div class={shell.scroll} style="padding:8px;">
        <Show
          when={props.traceEvents.length > 0}
          fallback={
            <EmptyState
              placement="section"
              icon={<Activity />}
              heading="No circuit trace yet"
              description="Call or simulate any Compact circuit to inspect full -vvv witness calls, ledger ADT ops, and assertions."
            />
          }
        >
          <For each={props.traceEvents}>
            {(line) => (
              <div class={shell.traceLine}>
                <span style="color:var(--muted-foreground);min-width:24px;text-align:right;user-select:none;">
                  {line.index + 1}
                </span>
                <span
                  style={`color:${colorForKind(line.kind)};white-space:pre-wrap;word-break:break-word;`}
                >
                  {line.text}
                </span>
              </div>
            )}
          </For>
        </Show>
      </div>
    </div>
  );
}
