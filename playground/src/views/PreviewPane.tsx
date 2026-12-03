import { Badge, Button, InlineAlert, Text } from "@barqjs/arc";
import { Show, createEffect, createSignal, onCleanup } from "@barqjs/core";
import { Globe } from "@barqjs/lucide/icons/globe";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import * as MoonproofReact from "@moonproof/react";
import * as MoonproofWalletSdk from "@moonproof/wallet";
import type { MidnightWalletRegistry } from "@moonproof/wallet";
import * as MoonproofWalletUi from "@moonproof/wallet-ui";
import * as React from "react";
import * as ReactDOMClient from "react-dom/client";
import * as JsxRuntime from "react/jsx-runtime";

import type { LiveWalletSession } from "../compact/live-sdk.ts";
import {
  createMoonproofNodeModule,
  createMoonproofSdkModule,
  type MoonproofBridgeHost,
} from "../compact/moonproof-shim.ts";
import type { Files } from "../compact/protocol.ts";
import type { RemoteNetworkStatus } from "../compact/remote.ts";
import { liveSessionToWalletTransport } from "../compact/wallet-registry.ts";
import { bundleWorkspaceApp } from "../preview/bundler.ts";
import { shell } from "../shell.ts";

export interface PreviewPaneProps {
  readonly entry: string;
  readonly files: () => Files;
  readonly revision: number;
  readonly account: string;
  readonly simRevision: number;
  readonly isRemote?: boolean;
  readonly networkId?: string;
  readonly networkLabel?: string;
  readonly remoteStatus?: RemoteNetworkStatus;
  readonly liveSession?: LiveWalletSession;
  readonly registry: MidnightWalletRegistry;
  readonly host: MoonproofBridgeHost;
}

const ReactComponentBase = (
  React as unknown as {
    Component: new <P, S>(props: P) => {
      props: P;
      state: S;
      render(): unknown;
    };
  }
).Component;

class PreviewErrorBoundary extends ReactComponentBase<
  { children?: unknown },
  { error?: Error }
> {
  constructor(props: { children?: unknown }) {
    super(props);
    this.state = { error: undefined };
  }

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  render() {
    if (this.state.error) {
      return React.createElement(
        "div",
        {
          style: {
            padding: 20,
            fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace",
            fontSize: 12,
            color: "var(--destructive, #ef4444)",
            whiteSpace: "pre-wrap",
          },
        },
        `Runtime error in dApp preview:\n\n${this.state.error.message}`,
      );
    }
    return this.props.children ?? null;
  }
}

export function PreviewPane(props: PreviewPaneProps) {
  const [error, setError] = createSignal<string | undefined>();
  const [building, setBuilding] = createSignal(false);
  const [reloadTick, setReloadTick] = createSignal(0);

  let hostEl: HTMLDivElement | undefined;
  let root: ReactDOMClient.Root | undefined;
  let buildSeq = 0;

  // Keep dynamic references so `connect()`, `load()`, and `connectWallet()` always read
  // the latest network & live wallet session without remounting the user's React tree.
  const latest = {
    isRemote: Boolean(props.isRemote),
    networkId: props.networkId ?? (props.isRemote ? "undeployed" : "simulator"),
    networkLabel: props.networkLabel ?? "Remote Network",
    remoteStatus: props.remoteStatus,
    liveSession: props.liveSession,
  };

  createEffect(
    () => [props.isRemote, props.networkId, props.networkLabel, props.remoteStatus, props.liveSession] as const,
    ([isRemote, networkId, networkLabel, remoteStatus, liveSession]) => {
      latest.isRemote = Boolean(isRemote);
      latest.networkId = networkId ?? (isRemote ? "undeployed" : "simulator");
      latest.networkLabel = networkLabel ?? "Remote Network";
      latest.remoteStatus = remoteStatus;
      latest.liveSession = liveSession;
    },
  );

  createEffect(
    () =>
      [
        props.entry,
        props.revision,
        props.isRemote,
        props.networkId,
        props.networkLabel,
        reloadTick(),
      ] as const,
    ([entry]) => {
      const files = props.files();
      let cancelled = false;

      const mount = async () => {
        setBuilding(true);
        setError(undefined);
        try {
          const simNodeMod = createMoonproofNodeModule(props.host);
          const simSdkMod = createMoonproofSdkModule(props.host);

          const disconnectedReason = () => {
            const st = latest.remoteStatus;
            if (st?.state === "needs-key") {
              return `${latest.networkLabel} requires a Blockfrost project_id API key.`;
            }
            if (st?.state === "error") {
              return `${latest.networkLabel} indexer is unreachable (${st.error ?? "connection failed"}).`;
            }
            return `No Midnight wallet connected on ${latest.networkLabel}. Click Connect Wallet to choose a wallet.`;
          };

          const nodeMod = {
            ...simNodeMod,
            load: async (url: string, name?: string) => {
              if (latest.isRemote && latest.liveSession) {
                const resolvedUrl = url.startsWith("/contracts/")
                  ? `${import.meta.env.BASE_URL}${url.slice(1)}`
                  : url;
                return latest.liveSession.sdk.load(resolvedUrl, name);
              }
              return simNodeMod.load(url, name);
            },
            connect: async (wallet?: unknown, opts?: Record<string, unknown>) => {
              if (!latest.isRemote) {
                return simNodeMod.simulator();
              }
              const sess = latest.liveSession;
              if (!sess) {
                throw new Error(disconnectedReason());
              }
              return sess.sdk.connect(sess.walletHandle ?? wallet, {
                indexerUrl: sess.target.indexerUrl,
                proofServerUrl: sess.proofServerUrl,
                networkId: sess.target.networkId,
                zkConfigUrl: (n: string) =>
                  new URL(`${import.meta.env.BASE_URL}contracts/${n}`, globalThis.location.href).href,
                privateState: "localStorage",
                ...(opts ?? {}),
              });
            },
          };

          const sdkMod = {
            ...MoonproofWalletSdk,
            ...simSdkMod,
            connectWallet: async () => {
              if (!latest.isRemote) {
                const w = await simSdkMod.connectWallet();
                return {
                  ...w,
                  getConfiguration: async () => ({
                    ...(await w.getConfiguration()),
                    networkId: "simulator",
                  }),
                };
              }
              const sess = latest.liveSession;
              if (!sess) {
                throw new Error(disconnectedReason());
              }
              return liveSessionToWalletTransport(sess);
            },
          };

          // Bind `<MoonproofProvider>` defaults to the Playground's live `MidnightWalletRegistry`
          // and active `networkId` so `<ConnectButton />` and `useWallet()` work out of the box!
          const PlaygroundMoonproofProvider = (
            providerProps: MoonproofReact.MoonproofProviderProps,
          ) => {
            return React.createElement(MoonproofReact.MoonproofProvider, {
              theme: "midnight",
              ...providerProps,
              networkId: providerProps.networkId ?? latest.networkId,
              registry: providerProps.registry ?? props.registry,
            });
          };

          const reactMod = {
            ...MoonproofReact,
            MoonproofProvider: PlaygroundMoonproofProvider,
          };

          const g = globalThis as Record<string, unknown>;
          g.__MOONPROOF_REACT__ = React;
          g.__MOONPROOF_JSX_RUNTIME__ = JsxRuntime;
          g.__MOONPROOF_NODE_MOD__ = nodeMod;
          g.__MOONPROOF_SDK_MOD__ = sdkMod;
          g.__MOONPROOF_WALLET_UI_MOD__ = MoonproofWalletUi;
          g.__MOONPROOF_REACT_MOD__ = reactMod;

          const code = await bundleWorkspaceApp(entry, files);
          if (cancelled) return;

          const exportsObj = new Function(code)() as { default?: React.ComponentType };
          const AppComp = exportsObj?.default;
          if (typeof AppComp !== "function") {
            throw new Error(`${entry} must have a default-exported React component.`);
          }
          if (hostEl) {
            if (!root) {
              root = ReactDOMClient.createRoot(hostEl);
            }
            const seq = ++buildSeq;
            root.render(
              React.createElement(
                PreviewErrorBoundary,
                { key: seq },
                React.createElement(AppComp),
              ),
            );
          }
        } catch (err) {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        } finally {
          if (!cancelled) setBuilding(false);
        }
      };

      const timer = setTimeout(() => void mount(), 120);
      onCleanup(() => {
        cancelled = true;
        clearTimeout(timer);
      });
    },
  );

  onCleanup(() => {
    try {
      root?.unmount();
    } catch {
      // Ignore React unmount errors
    }
    root = undefined;
  });

  const modeBadge = () => {
    if (!props.isRemote) return { label: "Simulator", variant: "secondary" as const };
    if (props.liveSession) {
      return { label: `Live: ${props.networkLabel ?? "Network"}`, variant: "default" as const };
    }
    return { label: `Disconnected`, variant: "outline" as const };
  };

  return (
    <div style="display:flex;flex-direction:column;height:100%;min-height:0;background:var(--background);">
      <div class={shell.panelToolbar}>
        <div class={shell.rowWrap}>
          <Globe size={13} />
          <span style="font-size:12px;font-weight:600;">Live dApp Preview</span>
          <span class={shell.pillMeta}>{props.entry}</span>
          <Badge variant={modeBadge().variant}>{modeBadge().label}</Badge>
          <Show when={building()}>
            <Text size="xs" color="muted">
              Bundling…
            </Text>
          </Show>
        </div>
        <Button size="sm" variant="ghost" onPress={() => setReloadTick((n) => n + 1)}>
          <RefreshCw size={12} /> Reload
        </Button>
      </div>
      <Show when={error()}>
        {(err) => (
          <div style="padding:12px;">
            <InlineAlert tone="danger" title="Preview Bundle Error">
              {err()}
            </InlineAlert>
          </div>
        )}
      </Show>
      <div
        ref={(el) => {
          hostEl = el;
        }}
        style="flex:1;min-height:0;overflow:auto;"
        data-testid="dapp-preview-root"
      />
    </div>
  );
}
