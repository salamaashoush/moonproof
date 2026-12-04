import { Button, Input } from "@barqjs/arc";
import { For, Show, createSignal, onCleanup } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Clock } from "@barqjs/lucide/icons/clock";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { RotateCw } from "@barqjs/lucide/icons/rotate-cw";

import type { NetworkStateInfo } from "../compact/protocol.ts";
import {
  NETWORK_PRESETS,
  type NetworkTarget,
  type RemoteNetworkStatus,
} from "../compact/remote.ts";
import { shell } from "../shell.ts";

export { NETWORK_PRESETS, type NetworkTarget };

export interface NetworkSwitcherProps {
  readonly target: NetworkTarget;
  readonly localInfo: NetworkStateInfo | undefined;
  readonly remoteStatus: RemoteNetworkStatus | undefined;
  readonly onSelect: (target: NetworkTarget) => void;
  readonly onRefreshRemote: () => void;
  /** The Blockfrost project id kept for a network, empty for none. */
  readonly blockfrostKey: (networkId: string) => string;
  readonly onApplyBlockfrostKey: (networkId: string, key: string) => void;
  readonly onWarp: (secs: number) => void;
  readonly onReset: () => void;
}

export function NetworkSwitcher(props: NetworkSwitcherProps) {
  const [open, setOpen] = createSignal(false);
  const [pos, setPos] = createSignal<{ top: number; right: number }>({ top: 44, right: 12 });
  const [customUrl, setCustomUrl] = createSignal("http://127.0.0.1:8088/api/v4/graphql");
  const [projectIdInput, setProjectIdInput] = createSignal("");
  let triggerRef: HTMLButtonElement | undefined;
  let popoverRef: HTMLDivElement | undefined;

  const onDocPointer = (ev: PointerEvent) => {
    if (!open()) return;
    const t = ev.target as Node | null;
    if (triggerRef?.contains(t) || popoverRef?.contains(t)) return;
    setOpen(false);
  };
  document.addEventListener("pointerdown", onDocPointer);
  onCleanup(() => document.removeEventListener("pointerdown", onDocPointer));

  const toggle = () => {
    if (!open() && triggerRef) {
      const r = triggerRef.getBoundingClientRect();
      setPos({ top: r.bottom + 6, right: Math.max(12, window.innerWidth - r.right) });
    }
    setOpen((v) => !v);
  };

  const dotStyle = () => {
    if (props.target.kind === "local") {
      return props.localInfo ? "background:var(--success-foreground);" : "background:var(--warning-foreground);";
    }
    const st = props.remoteStatus;
    if (!st || st.state === "connecting" || st.state === "needs-key") {
      return "background:var(--warning-foreground);";
    }
    if (st.state === "connected") return "background:var(--success-foreground);";
    return "background:var(--destructive);";
  };

  const pillBadgeText = () => {
    if (props.target.kind === "local") {
      return props.localInfo
        ? `#${props.localInfo.blockHeight} · ${props.localInfo.ledgerEra}`
        : "booting…";
    }
    const st = props.remoteStatus;
    if (!st || st.state === "connecting") return "connecting…";
    if (st.state === "needs-key") return "API key needed";
    if (st.state === "connected" && st.blockHeight !== undefined) {
      return `#${st.blockHeight.toLocaleString()} · ${st.latencyMs ?? 0}ms`;
    }
    return "unreachable";
  };

  const connectCustom = () => {
    const url = customUrl().trim();
    if (!url) return;
    let host = "Custom Indexer";
    try {
      host = new URL(url).host;
    } catch {
      // keep default label
    }
    props.onSelect({
      kind: "remote",
      id: "custom",
      label: host,
      networkId: "undeployed",
      indexerUrl: url,
      nodeWsUrl: url.replace(/^http/, "ws"),
    });
    setOpen(false);
  };

  return (
    <>
      <button
        ref={(el) => {
          triggerRef = el;
        }}
        type="button"
        class={shell.pillButton}
        onClick={toggle}
        aria-expanded={open()}
        aria-haspopup="dialog"
        data-testid="network-switcher"
      >
        <span class={shell.dot} style={dotStyle()} aria-hidden="true" />
        <span>{props.target.label}</span>
        <span class={shell.pillMeta}>{pillBadgeText()}</span>
        <ChevronDown class={shell.pillChevron} />
      </button>

      <Show when={open()}>
        <div
          ref={(el) => {
            popoverRef = el;
          }}
          class={shell.switcherPopover}
          style={`top:${pos().top}px;right:${pos().right}px;`}
          role="dialog"
          aria-label="Midnight network settings"
        >
          <div class={shell.popoverHeader}>
            <span class={shell.popoverHeading}>Midnight Network</span>
            <Show
              when={props.target.kind === "local"}
              fallback={
                <Button size="sm" variant="ghost" onPress={props.onRefreshRemote}>
                  <RefreshCw size={11} /> Probe
                </Button>
              }
            >
              <Show when={props.localInfo}>
                {(info) => (
                  <span class={shell.popoverSubbadge}>
                    Block #{info().blockHeight} · {new Date(info().blockTimeSecs * 1000).toISOString().slice(0, 16)}Z
                  </span>
                )}
              </Show>
            </Show>
          </div>

          <div class={shell.popoverBody}>
            <div class={shell.popoverSection}>
              <div class={shell.popoverLabel}>Networks</div>
              <For each={NETWORK_PRESETS}>
                {(preset) => {
                  const active = () => props.target.id === preset.id;
                  return (
                    <button
                      type="button"
                      class={`${shell.optionRow} ${active() ? shell.optionRowActive : ""}`}
                      onClick={() => {
                        if (preset.kind === "remote" && preset.requiresProjectId) {
                          setProjectIdInput(props.blockfrostKey(preset.networkId));
                        }
                        props.onSelect(preset);
                        if (preset.kind === "local" || !preset.requiresProjectId) {
                          setOpen(false);
                        }
                      }}
                    >
                      <div class={shell.optionMain}>
                        <span
                          class={`${shell.dot} ${
                            preset.kind === "local"
                              ? shell.dotLocal
                              : preset.id === "mainnet"
                                ? shell.dotMainnet
                                : shell.dotTestnet
                          }`}
                        />
                        <div class={shell.optionText}>
                          <span class={shell.optionTitle}>{preset.label}</span>
                          <span class={shell.optionDesc}>
                            {preset.kind === "local"
                              ? "In-browser Rust WASM · Zero-Docker"
                              : preset.indexerUrl}
                          </span>
                        </div>
                      </div>
                      <div class={shell.optionRight}>
                        <span class={shell.optionTag}>
                          {preset.kind === "local" ? "WASM" : "GraphQL"}
                        </span>
                        <Show when={active()}>
                          <Check size={14} />
                        </Show>
                      </div>
                    </button>
                  );
                }}
              </For>
            </div>

            <Show when={props.target.kind === "remote" && props.remoteStatus}>
              {(st) => (
                <div class={shell.card}>
                  <div class={shell.rowBetween}>
                    <strong style="font-size:12px;">Live Indexer Probe</strong>
                    <span
                      style={`font-size:11px;font-weight:600;color:${
                        st().state === "connected"
                          ? "var(--success-foreground)"
                          : st().state === "connecting" || st().state === "needs-key"
                            ? "var(--warning-foreground)"
                            : "var(--destructive)"
                      };`}
                    >
                      {st().state === "needs-key" ? "API KEY REQUIRED" : st().state.toUpperCase()}
                    </span>
                  </div>
                  <Show when={st().state === "connected"}>
                    <div style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);display:flex;flex-direction:column;gap:2px;">
                      <span>Height: #{st().blockHeight?.toLocaleString()}</span>
                      <Show when={st().blockHash}>
                        <span>Hash: {st().blockHash!.slice(0, 20)}…</span>
                      </Show>
                      <span>Latency: {st().latencyMs} ms</span>
                    </div>
                  </Show>
                  <Show when={st().error}>
                    {(err) => (
                      <div
                        style={`font-size:11px;font-family:var(--font-mono);color:${
                          st().state === "needs-key"
                            ? "var(--warning-foreground)"
                            : "var(--destructive)"
                        };word-break:break-word;`}
                      >
                        {err()}
                      </div>
                    )}
                  </Show>
                </div>
              )}
            </Show>

            <Show when={props.target.kind === "remote" && props.target.requiresProjectId}>
              <div class={shell.popoverSection}>
                <div class={shell.popoverLabel}>Blockfrost project_id (required for {props.target.networkId})</div>
                <div class={shell.rowBetween}>
                  <Input
                    size="sm"
                    type="password"
                    aria-label="Blockfrost project_id"
                    placeholder={`midnight_${props.target.networkId}_…`}
                    value={projectIdInput()}
                    onInput={(e) => setProjectIdInput((e.currentTarget as HTMLInputElement).value)}
                  />
                  <Button
                    size="sm"
                    variant="outline"
                    onPress={() => {
                      props.onApplyBlockfrostKey(props.target.networkId, projectIdInput());
                    }}
                  >
                    Apply
                  </Button>
                </div>
              </div>
            </Show>

            <div class={shell.popoverSection}>
              <div class={shell.popoverLabel}>Custom Indexer GraphQL URL</div>
              <div class={shell.rowBetween}>
                <Input
                  size="sm"
                  aria-label="Custom Midnight indexer GraphQL URL"
                  placeholder="http://127.0.0.1:8088/api/v4/graphql"
                  value={customUrl()}
                  onInput={(e) => setCustomUrl((e.currentTarget as HTMLInputElement).value)}
                />
                <Button size="sm" variant="outline" onPress={connectCustom}>
                  Connect
                </Button>
              </div>
            </div>

            <Show when={props.target.kind === "local"}>
              <div class={shell.popoverSection}>
                <div class={shell.popoverLabel}>Simulator Clock (Time Travel)</div>
                <div class={shell.rowWrap}>
                  <Button size="sm" variant="outline" onPress={() => props.onWarp(3600)}>
                    <Clock size={12} /> +1h
                  </Button>
                  <Button size="sm" variant="outline" onPress={() => props.onWarp(86400)}>
                    <Clock size={12} /> +1d
                  </Button>
                  <Button size="sm" variant="outline" onPress={() => props.onWarp(86400 * 7)}>
                    <Clock size={12} /> +7d
                  </Button>
                </div>
              </div>
            </Show>
          </div>

          <div class={shell.popoverFooter}>
            <span class={shell.popoverSubbadge}>
              {props.target.kind === "local"
                ? props.localInfo
                  ? `${props.localInfo.deployedCount} deployed · ${props.localInfo.compiledCount} compiled`
                  : "Booting…"
                : props.target.networkId}
            </span>
            <Show when={props.target.kind === "local"}>
              <Button
                size="sm"
                variant="ghost"
                onPress={() => {
                  props.onReset();
                  setOpen(false);
                }}
              >
                <RotateCw size={12} /> Reset chain
              </Button>
            </Show>
          </div>
        </div>
      </Show>
    </>
  );
}
