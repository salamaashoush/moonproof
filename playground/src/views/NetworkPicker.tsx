import {
  Button,
  type ContextGroup,
  type ContextOption,
  ContextPicker,
  type DescriptionItem,
  DescriptionList,
  InlineAlert,
  Inline,
  Stack,
  type Tone,
} from "@barqjs/arc";
import { Show } from "@barqjs/core";
import { Clock } from "@barqjs/lucide/icons/clock";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Plus } from "@barqjs/lucide/icons/plus";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";

import type { NetworkStateInfo } from "../compact/protocol.ts";
import {
  NETWORK_PRESETS,
  type NetworkTarget,
  type RemoteNetworkStatus,
} from "../compact/remote.ts";

export interface NetworkChoices {
  readonly target: NetworkTarget;
  readonly localInfo: NetworkStateInfo | undefined;
  readonly remoteStatus: RemoteNetworkStatus | undefined;
}

/** The presets, and a custom indexer while it is the one chosen. */
function networks(target: NetworkTarget): readonly NetworkTarget[] {
  return target.id === "custom" ? [...NETWORK_PRESETS, target] : NETWORK_PRESETS;
}

/** The simulator is green, a test network amber, the main one blue. */
function presetTone(network: NetworkTarget): Tone {
  if (network.kind === "local") return "success";
  return network.id === "mainnet" ? "info" : "warning";
}

/** How the chosen network is doing: the simulator booted, the indexer answering. */
export function networkTone(choices: NetworkChoices): Tone {
  if (choices.target.kind === "local") return choices.localInfo ? "success" : "warning";
  const state = choices.remoteStatus?.state;
  if (state === undefined || state === "connecting" || state === "needs-key") return "warning";
  return state === "connected" ? "success" : "danger";
}

/** What the chosen network is at: a block, its latency, or why there is none. */
export function networkMeta(choices: NetworkChoices): string {
  if (choices.target.kind === "local") {
    return choices.localInfo
      ? `#${String(choices.localInfo.blockHeight)} · ${choices.localInfo.ledgerEra}`
      : "starting";
  }
  const status = choices.remoteStatus;
  if (status === undefined || status.state === "connecting") return "connecting";
  if (status.state === "needs-key") return "API key needed";
  if (status.state === "connected") {
    return `#${(status.blockHeight ?? 0).toLocaleString()} · ${String(status.latencyMs ?? 0)}ms`;
  }
  return "unreachable";
}

/** The networks to deploy and call on, grouped where they run. */
export function networkGroups(target: NetworkTarget): ContextGroup[] {
  const option = (network: NetworkTarget): ContextOption => ({
    id: network.id,
    label: network.label,
    description:
      network.kind === "local" ? "In the browser, MoonVM over WebAssembly" : network.indexerUrl,
    tone: presetTone(network),
    tags: network.kind === "local" ? ["WASM"] : network.requiresProjectId ? ["Blockfrost"] : [],
    keywords: [network.networkId],
  });
  const all = networks(target);
  return [
    {
      id: "browser",
      label: "In the browser",
      options: all.filter((n) => n.kind === "local").map(option),
    },
    {
      id: "remote",
      label: "Midnight networks",
      options: all.filter((n) => n.kind === "remote").map(option),
    },
  ];
}

/** The network an option id chooses. */
export function networkOf(id: string, target: NetworkTarget): NetworkTarget | undefined {
  return networks(target).find((n) => n.id === id);
}

function facts(choices: NetworkChoices): DescriptionItem[] {
  if (choices.target.kind === "local") {
    const info = choices.localInfo;
    if (info === undefined) return [];
    return [
      { id: "block", term: "Block", details: `#${String(info.blockHeight)}` },
      {
        id: "time",
        term: "Block time",
        details: new Date(info.blockTimeSecs * 1000).toISOString().slice(0, 16).replace("T", " "),
      },
      { id: "ledger", term: "Ledger", details: info.ledgerEra },
      {
        id: "contracts",
        term: "Contracts",
        details: `${String(info.deployedCount)} deployed, ${String(info.compiledContracts.length)} compiled`,
      },
    ];
  }
  const status = choices.remoteStatus;
  if (status === undefined || status.state !== "connected") return [];
  return [
    { id: "block", term: "Block", details: `#${(status.blockHeight ?? 0).toLocaleString()}` },
    ...(status.blockHash === undefined
      ? []
      : [{ id: "hash", term: "Hash", details: `${status.blockHash.slice(0, 20)}…` }]),
    { id: "latency", term: "Latency", details: `${String(status.latencyMs ?? 0)} ms` },
  ];
}

export interface NetworkPickerProps extends NetworkChoices {
  readonly onSelect: (target: NetworkTarget) => void;
  readonly onProbe: () => void;
  readonly onCustomIndexer: () => void;
  readonly onBlockfrostKey: () => void;
  readonly onWarp: (seconds: number) => void;
  readonly onReset: () => void;
}

/** The title bar's network: the simulator in the browser or a Midnight network. */
export function NetworkPicker(props: NetworkPickerProps) {
  const remote = () => (props.target.kind === "remote" ? props.target : undefined);
  const problem = () => (remote() === undefined ? undefined : props.remoteStatus?.error);
  return (
    <ContextPicker
      label="Network"
      value={props.target.id}
      groups={networkGroups(props.target)}
      trigger={{ label: props.target.label, tone: networkTone(props), meta: networkMeta(props) }}
      onSelect={(id) => {
        const next = networkOf(id, props.target);
        if (next !== undefined) props.onSelect(next);
      }}
      header={
        facts(props).length === 0 && problem() === undefined ? undefined : (
          <Stack gap={1}>
            <DescriptionList
              aria-label={`${props.target.label} status`}
              density="compact"
              layout="stacked"
              columns={2}
              divided={false}
              items={facts(props)}
            />
            <Show when={problem()}>
              {(error) => (
                <InlineAlert tone={props.remoteStatus?.state === "needs-key" ? "warning" : "danger"}>
                  {error()}
                </InlineAlert>
              )}
            </Show>
          </Stack>
        )
      }
      footer={
        <Inline gap={1} wrap>
          <Show
            when={remote()}
            fallback={
              <>
                <Button size="xs" variant="ghost" onPress={() => props.onWarp(3600)}>
                  <Clock aria-hidden="true" />
                  +1 hour
                </Button>
                <Button size="xs" variant="ghost" onPress={() => props.onWarp(86_400)}>
                  <Clock aria-hidden="true" />
                  +1 day
                </Button>
                <Button size="xs" variant="ghost" onPress={props.onReset}>
                  <RotateCw aria-hidden="true" />
                  Reset simulator
                </Button>
              </>
            }
          >
            {(network) => (
              <>
                <Button size="xs" variant="ghost" onPress={props.onProbe}>
                  <RefreshCw aria-hidden="true" />
                  Probe again
                </Button>
                <Show when={network().requiresProjectId}>
                  <Button size="xs" variant="ghost" onPress={props.onBlockfrostKey}>
                    <KeyRound aria-hidden="true" />
                    Blockfrost key…
                  </Button>
                </Show>
              </>
            )}
          </Show>
          <Button size="xs" variant="ghost" onPress={props.onCustomIndexer}>
            <Plus aria-hidden="true" />
            An indexer by its URL…
          </Button>
        </Inline>
      }
    />
  );
}
