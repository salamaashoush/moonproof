import {
  OptionGroup,
  type SchemaValue,
  SchemaValueField,
  Stack,
  schemaValueDefault,
} from "@barqjs/arc";
import { For, Show } from "@barqjs/core";

import { witnessParam } from "../compact/calls.ts";
import type { WitnessSpec } from "../compact/protocol.ts";

export interface CallExtrasProps {
  readonly witnesses: readonly WitnessSpec[];
  /** Each witness's answer, by name. */
  readonly answers: Readonly<Record<string, SchemaValue>>;
  readonly onAnswer: (name: string, value: SchemaValue) => void;
  /** A deploy's private state to start from, written as JSON. */
  readonly privateState?: string;
  readonly onPrivateState?: (text: string) => void;
}

/** The witnesses' answers as their defaults: what the engine answers when nothing is given. */
export function defaultAnswers(witnesses: readonly WitnessSpec[]): Record<string, SchemaValue> {
  return Object.fromEntries(
    witnesses.map((w) => [w.name, schemaValueDefault(witnessParam(w).schema)]),
  );
}

/** What a call or a deploy takes besides its arguments: witness answers and private state. */
export function CallExtras(props: CallExtrasProps) {
  const changed = () =>
    props.witnesses.filter(
      (w) => JSON.stringify(props.answers[w.name]) !== JSON.stringify(defaultAnswers([w])[w.name]),
    ).length;
  return (
    <>
      <Show when={props.witnesses.length > 0}>
        <OptionGroup
          title="Witnesses"
          summary={
            changed() === 0
              ? "Each answers with its type's default"
              : `${String(changed())} of ${String(props.witnesses.length)} answered`
          }
        >
          <Stack gap={2}>
            <For each={props.witnesses}>
              {(witness) => (
                <SchemaValueField
                  label={witness.name}
                  labelPlacement="start"
                  description={witness.returnType}
                  schema={witnessParam(witness).schema}
                  value={props.answers[witness.name] ?? null}
                  onChange={(next) => props.onAnswer(witness.name, next)}
                />
              )}
            </For>
          </Stack>
        </OptionGroup>
      </Show>
      <Show when={props.onPrivateState !== undefined}>
        <OptionGroup title="Private state" summary={props.privateState?.trim() || "null"}>
          <SchemaValueField
            label="Initial private state"
            description="JSON, kept on this device and handed to the witnesses."
            schema={{}}
            value={props.privateState ?? ""}
            onChange={(next) => props.onPrivateState?.(typeof next === "string" ? next : "")}
          />
        </OptionGroup>
      </Show>
    </>
  );
}
