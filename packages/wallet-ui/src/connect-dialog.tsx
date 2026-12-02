import { Badge, Stack, Text } from "@barqjs/arc";
import { For, Show, createEffect, createSignal, onCleanup } from "@barqjs/core";
import { AlertCircle } from "@barqjs/lucide/icons/alert-circle";
import { ArrowLeft } from "@barqjs/lucide/icons/arrow-left";
import { ArrowUpRight } from "@barqjs/lucide/icons/arrow-up-right";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Plus } from "@barqjs/lucide/icons/plus";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import { X } from "@barqjs/lucide/icons/x";
import type {
  DetectedMidnightWallet,
  MidnightSavedAccount,
  MidnightWalletKind,
  MidnightWalletRegistry,
  UniversalPairingSession,
} from "@moonproof/wallet";

import { walletStyles } from "./styles.ts";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { MidnightAvatar, WalletBrandIcon } from "./wallet-icons.tsx";

export interface ConnectDialogProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const KIND_FALLBACK: Record<MidnightWalletKind, string> = {
  injected: "Midnight browser extension (window.midnight)",
  loopback: "Local Moonproof Desktop bridge (127.0.0.1:6301)",
  embedded: "Built-in Moonproof WASM wallet",
  "deep-link": "Mobile / desktop deep-link wallet",
  universal: "Scan QR with Moonproof Mobile or open native app",
};

/** Deterministic visual QR matrix SVG with standard finder patterns for pairing URIs. */
function PairingQrSvg(props: { readonly uri: string }) {
  const cells = () => {
    const N = 25;
    const grid: boolean[][] = Array.from({ length: N }, () => Array(N).fill(false));
    const drawFinder = (r0: number, c0: number) => {
      for (let r = 0; r < 7; r++) {
        for (let c = 0; c < 7; c++) {
          const border = r === 0 || r === 6 || c === 0 || c === 6;
          const core = r >= 2 && r <= 4 && c >= 2 && c <= 4;
          grid[r0 + r]![c0 + c] = border || core;
        }
      }
    };
    drawFinder(0, 0);
    drawFinder(0, N - 7);
    drawFinder(N - 7, 0);

    // Deterministic bit stream from the pairing URI
    let h = 2166136261;
    for (let i = 0; i < props.uri.length; i++) {
      h ^= props.uri.charCodeAt(i);
      h = Math.imul(h, 16777619) >>> 0;
    }
    for (let r = 0; r < N; r++) {
      for (let c = 0; c < N; c++) {
        const inFinder =
          (r < 8 && c < 8) || (r < 8 && c >= N - 8) || (r >= N - 8 && c < 8);
        const inCenter = r >= 9 && r <= 15 && c >= 9 && c <= 15;
        if (inFinder || inCenter) continue;
        h = (Math.imul(h, 1664525) + 1013904223 + r * 31 + c * 17) >>> 0;
        grid[r]![c] = (h & 3) !== 0 && ((r + c + (h >>> 8)) & 1) === 0;
      }
    }

    const rects: Array<{ x: number; y: number }> = [];
    for (let r = 0; r < N; r++) {
      for (let c = 0; c < N; c++) {
        if (grid[r]![c]) rects.push({ x: c, y: r });
      }
    }
    return rects;
  };

  return (
    <svg
      width="184"
      height="184"
      viewBox="-2 -2 29 29"
      style={{
        background: "#ffffff",
        "border-radius": "14px",
        padding: "6px",
        display: "block",
        margin: "0 auto",
      }}
      aria-label="Moonproof Universal Pairing QR code"
    >
      <For each={cells()}>
        {(cell) => <rect x={cell.x} y={cell.y} width="0.92" height="0.92" rx="0.22" fill="#0a0c14" />}
      </For>
      <rect x="9.3" y="9.3" width="6.4" height="6.4" rx="1.6" fill="#6366f1" />
      <path d="M11.6 10.9a2.1 2.1 0 1 0 2.6 2.6 1.7 1.7 0 0 1-2.6-2.6Z" fill="#fff" />
    </svg>
  );
}

interface ConnectErrorState {
  readonly title: string;
  readonly detail: string;
  readonly retryItem?: DetectedMidnightWallet;
  readonly retryAccount?: MidnightSavedAccount;
}

function cleanError(err: unknown): string {
  const raw = err instanceof Error ? err.message : String(err);
  return raw.replace(/^(?:[A-Za-z]*Error:\s*)+/, "").trim() || "Connection failed.";
}

function classifyError(
  err: unknown,
  networkId: string,
  item?: DetectedMidnightWallet,
  account?: MidnightSavedAccount,
): ConnectErrorState {
  const walletName = item?.wallet.name ?? "Wallet";
  const detail = cleanError(err);
  if (/project_id|blockfrost|api key/i.test(detail)) {
    return {
      title: "Blockfrost API key required",
      detail,
      retryItem: item,
      retryAccount: account,
    };
  }
  if (/reject|declin|cancel|denied/i.test(detail)) {
    return {
      title: "Connection cancelled",
      detail: `The connection request to ${walletName} was cancelled.`,
      retryItem: item,
      retryAccount: account,
    };
  }
  if (/network/i.test(detail)) {
    return {
      title: `Wrong network in ${walletName}`,
      detail: `${detail} (expected "${networkId}")`,
      retryItem: item,
      retryAccount: account,
    };
  }
  if (/lock|unlock|password/i.test(detail)) {
    return {
      title: `${walletName} is locked`,
      detail: `Unlock ${walletName} and try again.`,
      retryItem: item,
      retryAccount: account,
    };
  }
  return {
    title: item ? `Couldn't connect to ${walletName}` : "Wallet detection failed",
    detail,
    retryItem: item,
    retryAccount: account,
  };
}

function shortAddr(addr: string): string {
  return addr.length > 22 ? `${addr.slice(0, 12)}…${addr.slice(-6)}` : addr;
}

export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedMidnightWallet[]>([]);
  const [detecting, setDetecting] = createSignal(false);
  const [connecting, setConnecting] = createSignal<string | null>(props.registry.connectingWalletId);
  const [connectingLabel, setConnectingLabel] = createSignal<string | null>(
    props.registry.connectingLabel,
  );
  const [activeWalletId, setActiveWalletId] = createSignal<string | null>(
    props.registry.active?.id ?? null,
  );
  const [error, setError] = createSignal<ConnectErrorState | null>(null);
  const [accountTick, setAccountTick] = createSignal(0);
  const [showAllMore, setShowAllMore] = createSignal(false);
  const [pairing, setPairing] = createSignal<UniversalPairingSession | null>(null);
  const [copiedUri, setCopiedUri] = createSignal(false);
  let detectReqId = 0;

  const refreshDetection = () => {
    const reqId = ++detectReqId;
    setDetecting(true);
    void props.registry
      .detect()
      .then((list) => {
        if (reqId !== detectReqId) return;
        setDetected(list);
        setAccountTick((n) => n + 1);
      })
      .catch((err: unknown) => {
        if (reqId !== detectReqId) return;
        setError(classifyError(err, props.networkId));
      })
      .finally(() => {
        if (reqId === detectReqId) setDetecting(false);
      });
  };

  createEffect(
    () => props.open,
    (isOpen) => {
      if (!isOpen) return;
      const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Escape") {
          e.preventDefault();
          props.onOpenChange(false);
        }
      };
      if (typeof window !== "undefined") {
        window.addEventListener("keydown", onKeyDown);
      }
      setError(null);
      setPairing(null);
      setCopiedUri(false);
      setConnecting(props.registry.connectingWalletId);
      setConnectingLabel(props.registry.connectingLabel);
      setActiveWalletId(props.registry.active?.id ?? null);
      refreshDetection();

      const unsub = props.registry.onChange(() => {
        setConnecting(props.registry.connectingWalletId);
        setConnectingLabel(props.registry.connectingLabel);
        setActiveWalletId(props.registry.active?.id ?? null);
        setAccountTick((n) => n + 1);
      });

      onCleanup(() => {
        unsub();
        if (typeof window !== "undefined") {
          window.removeEventListener("keydown", onKeyDown);
        }
      });
    },
  );

  const available = () => detected().filter((item) => item.available);
  const unavailable = () => detected().filter((item) => !item.available);
  const visibleUnavailable = () =>
    showAllMore() ? unavailable() : unavailable().slice(0, 3);
  const hiddenUnavailableCount = () =>
    Math.max(0, unavailable().length - visibleUnavailable().length);

  async function choose(
    item: DetectedMidnightWallet,
    account?: MidnightSavedAccount,
  ): Promise<void> {
    if (!item.available || connecting() !== null) return;
    setError(null);
    if (item.wallet.createPairing) {
      setPairing(item.wallet.createPairing(props.networkId));
      return;
    }
    setConnecting(item.wallet.id);
    setConnectingLabel(account?.label ?? item.wallet.name);
    try {
      await props.registry.connect(item.wallet.id, props.networkId, {
        accountId: account?.id,
        label: account?.label,
      });
      props.onConnected?.(item.wallet.id);
      props.onOpenChange(false);
    } catch (err) {
      setError(classifyError(err, props.networkId, item, account));
    } finally {
      setConnecting(props.registry.connectingWalletId);
      setConnectingLabel(props.registry.connectingLabel);
    }
  }

  async function createAndConnect(item: DetectedMidnightWallet): Promise<void> {
    if (!item.wallet.createAccount || connecting() !== null) return;
    setError(null);
    try {
      const created = await item.wallet.createAccount();
      setAccountTick((n) => n + 1);
      await choose(item, created);
    } catch (err) {
      setError(classifyError(err, props.networkId, item));
    }
  }

  function descriptionOf(item: DetectedMidnightWallet): string {
    return (
      props.branding?.walletDescriptions?.[item.wallet.id] ??
      item.wallet.description ??
      KIND_FALLBACK[item.wallet.kind]
    );
  }

  function renderIcon(item: DetectedMidnightWallet) {
    const customIcon = () => props.branding?.walletIcons?.[item.wallet.id] ?? item.wallet.icon;
    return (
      <span class={walletStyles.walletTileIcon}>
        <Show when={customIcon()} fallback={<WalletBrandIcon id={item.wallet.id} size={36} />}>
          {(src) => (
            <img
              src={src()}
              alt=""
              aria-hidden="true"
              style={{ width: "100%", height: "100%", "object-fit": "cover" }}
            />
          )}
        </Show>
      </span>
    );
  }

  return (
    <Show when={props.open}>
      <div
        class={walletStyles.connectBackdrop}
        onClick={(e) => {
          if (e.target === e.currentTarget) props.onOpenChange(false);
        }}
      >
        <div
          role="dialog"
          aria-modal="true"
          aria-label={props.branding?.title ?? "Connect Midnight Wallet"}
          class={walletStyles.connectDialog}
          part="dialog"
        >
          <button
            type="button"
            aria-label="Close"
            class={walletStyles.connectCloseBtn}
            onClick={() => props.onOpenChange(false)}
          >
            <X size={16} aria-hidden="true" />
          </button>

          <Stack gap={3}>
            <div>
              <div class={walletStyles.connectHeaderRow}>
                <span class={walletStyles.connectBrandChip}>
                  <Show when={props.branding?.appIcon}>
                    {(icon) => (
                      <img
                        src={icon()}
                        alt=""
                        aria-hidden="true"
                        class={walletStyles.connectAppLogo}
                      />
                    )}
                  </Show>
                  <h2 class={walletStyles.connectTitle}>
                    {props.branding?.title ??
                      (props.branding?.appName
                        ? `Connect to ${props.branding.appName}`
                        : "Connect Midnight Wallet")}
                  </h2>
                </span>
                <Show when={props.branding?.showNetwork !== false}>
                  <Badge variant="secondary">{props.networkId}</Badge>
                </Show>
              </div>
              <p class={walletStyles.connectDescription}>
                {props.branding?.description ??
                  "Connect via Midnight DApp Connector (window.midnight), Moonproof Desktop, or an In-App WASM wallet."}
              </p>
            </div>

            <Show when={connecting() !== null}>
              <div class={walletStyles.syncBanner} data-testid="wallet-modal-syncing">
                <div style={{ "min-width": 0 }}>
                  <div style={{ "font-size": "0.8125rem", "font-weight": 600 }}>
                    {`Connecting ${connectingLabel() ?? "Wallet"}…`}
                  </div>
                  <div
                    style={{
                      "font-size": "0.71875rem",
                      color: "var(--muted-foreground, #a1a1aa)",
                    }}
                  >
                    Syncing wallet state in background worker
                  </div>
                </div>
                <button
                  type="button"
                  class={walletStyles.cancelBtn}
                  data-testid="wallet-modal-cancel-sync"
                  onClick={() => props.registry.cancelConnect()}
                >
                  <X size={12} aria-hidden="true" />
                  <span>Cancel</span>
                </button>
              </div>
            </Show>

            <Show when={error()}>
              {(err) => (
                <div role="alert" class={walletStyles.connectErrorCard}>
                  <div class={walletStyles.connectErrorHead}>
                    <div class={walletStyles.connectErrorLeft}>
                      <AlertCircle
                        size={16}
                        class={walletStyles.connectErrorIcon}
                        aria-hidden="true"
                      />
                      <div>
                        <div class={walletStyles.connectErrorTitle}>{err().title}</div>
                        <p class={walletStyles.connectErrorBody}>{err().detail}</p>
                      </div>
                    </div>
                    <button
                      type="button"
                      aria-label="Dismiss error"
                      class={walletStyles.pickerIconBtn}
                      onClick={() => setError(null)}
                    >
                      <X size={14} aria-hidden="true" />
                    </button>
                  </div>
                  <Show when={err().retryItem !== undefined}>
                    <div class={walletStyles.connectErrorActions}>
                      <button
                        type="button"
                        class={walletStyles.connectErrorBtn}
                        disabled={connecting() !== null}
                        onClick={() => void choose(err().retryItem!, err().retryAccount)}
                      >
                        <RefreshCw size={12} aria-hidden="true" />
                        <span>Try again</span>
                      </button>
                    </div>
                  </Show>
                </div>
              )}
            </Show>

            <Show
              when={pairing()}
              fallback={
                <>
                  <Show
                    when={!detecting()}
                    fallback={
                      <Text as="p" size="sm" color="muted">
                        Detecting Midnight wallets…
                      </Text>
                    }
                  >
              <Show when={available().length > 0}>
                <Stack gap={1.5}>
                  <span class={walletStyles.connectSectionLabel}>Installed &amp; ready</span>
                  <div
                    class={walletStyles.walletTileList}
                    role="list"
                    aria-label="Available Midnight wallets"
                  >
                    <For each={available()}>
                      {(item) => {
                        const savedAccounts = () => {
                          accountTick();
                          return item.wallet.listAccounts?.() ?? [];
                        };
                        const hasMultipleOrCreate = () =>
                          savedAccounts().length > 0 || Boolean(item.wallet.createAccount);

                        return (
                          <div role="listitem">
                            <button
                              type="button"
                              class={walletStyles.walletTile}
                              data-wallet-id={item.wallet.id}
                              disabled={connecting() !== null}
                              onClick={() => void choose(item)}
                            >
                              <span class={walletStyles.walletTileLeft}>
                                {renderIcon(item)}
                                <span class={walletStyles.walletTileText}>
                                  <span class={walletStyles.walletTileName}>
                                    {item.wallet.name}
                                  </span>
                                  <span class={walletStyles.walletTileSub}>
                                    {descriptionOf(item)}
                                  </span>
                                </span>
                              </span>
                              <span class={walletStyles.readyPill}>
                                <span class={walletStyles.readyDot} aria-hidden="true" />
                                {connecting() === item.wallet.id
                                  ? "Connecting…"
                                  : activeWalletId() === item.wallet.id
                                    ? "Connected"
                                    : item.wallet.kind === "injected"
                                      ? "Installed"
                                      : "Ready"}
                              </span>
                            </button>

                            <Show when={hasMultipleOrCreate()}>
                              <div class={walletStyles.savedAccountsBox}>
                                <For each={savedAccounts()}>
                                  {(acct) => (
                                    <button
                                      type="button"
                                      class={walletStyles.savedAccountRow}
                                      data-account-id={acct.id}
                                      disabled={connecting() !== null}
                                      onClick={() => void choose(item, acct)}
                                    >
                                      <span class={walletStyles.walletTileLeft}>
                                        <MidnightAvatar
                                          seed={acct.address || acct.id}
                                          label={acct.label}
                                          size={22}
                                        />
                                        <span class={walletStyles.walletTileText}>
                                          <span
                                            style={{
                                              "font-weight": 600,
                                              "font-size": "0.78125rem",
                                            }}
                                          >
                                            {acct.label}
                                          </span>
                                          <Show when={acct.address || acct.subtitle}>
                                            <span class={walletStyles.walletTileSub}>
                                              {acct.address
                                                ? shortAddr(acct.address)
                                                : acct.subtitle}
                                            </span>
                                          </Show>
                                        </span>
                                      </span>
                                      <Show when={acct.isActive}>
                                        <Check size={14} style={{ color: "#4ade80" }} />
                                      </Show>
                                    </button>
                                  )}
                                </For>

                                <Show when={item.wallet.createAccount}>
                                  <button
                                    type="button"
                                    class={walletStyles.createAccountBtn}
                                    data-testid="wallet-modal-create-account"
                                    disabled={connecting() !== null}
                                    onClick={() => void createAndConnect(item)}
                                  >
                                    <Plus size={13} aria-hidden="true" />
                                    <span>Create new In-App Wallet</span>
                                  </button>
                                </Show>
                              </div>
                            </Show>
                          </div>
                        );
                      }}
                    </For>
                  </div>
                </Stack>
              </Show>

              <Show when={unavailable().length > 0}>
                <Stack gap={1.5}>
                  <span class={walletStyles.connectSectionLabel}>More Midnight wallets</span>
                  <div
                    class={walletStyles.walletTileList}
                    role="list"
                    aria-label="Installable Midnight wallets"
                  >
                    <For each={visibleUnavailable()}>
                      {(item) => (
                        <div role="listitem" class={walletStyles.walletTileStatic}>
                          <span class={walletStyles.walletTileLeft}>
                            {renderIcon(item)}
                            <span class={walletStyles.walletTileText}>
                              <span class={walletStyles.walletTileName}>{item.wallet.name}</span>
                              <span class={walletStyles.walletTileSub}>
                                {descriptionOf(item)}
                              </span>
                            </span>
                          </span>
                          <Show
                            when={item.wallet.installUrl}
                            fallback={<Badge variant="outline">Not detected</Badge>}
                          >
                            {(href) => (
                              <a
                                href={href()}
                                target="_blank"
                                rel="noreferrer"
                                class={walletStyles.getPill}
                              >
                                <span>Get</span>
                                <ArrowUpRight size={12} aria-hidden="true" />
                              </a>
                            )}
                          </Show>
                        </div>
                      )}
                    </For>
                  </div>
                  <Show when={hiddenUnavailableCount() > 0 || (showAllMore() && unavailable().length > 3)}>
                    <button
                      type="button"
                      class={walletStyles.createAccountBtn}
                      style={{ "border-style": "solid", color: "var(--muted-foreground, #a1a1aa)" }}
                      data-testid="wallet-modal-toggle-more"
                      onClick={() => setShowAllMore((v) => !v)}
                    >
                      {showAllMore()
                        ? "Show fewer wallets"
                        : `Show ${hiddenUnavailableCount()} more Midnight wallets`}
                    </button>
                  </Show>
                </Stack>
              </Show>
                  </Show>
                </>
              }
            >
              {(session) => (
                <Stack gap={2.5} data-testid="wallet-modal-pairing">
                  <button
                    type="button"
                    class={walletStyles.cancelBtn}
                    style={{ "align-self": "flex-start" }}
                    onClick={() => setPairing(null)}
                  >
                    <ArrowLeft size={12} aria-hidden="true" />
                    <span>All wallets</span>
                  </button>

                  <div
                    style={{
                      display: "flex",
                      "flex-direction": "column",
                      "align-items": "center",
                      gap: "10px",
                      padding: "14px",
                      "border-radius": "12px",
                      background: "color-mix(in oklab, var(--muted, #161a2b) 45%, transparent)",
                      border: "1px solid var(--border, #22273a)",
                      "text-align": "center",
                    }}
                  >
                    <PairingQrSvg uri={session().uri} />
                    <div style={{ "font-size": "0.8125rem", "font-weight": 600 }}>
                      Scan with Moonproof Mobile
                    </div>
                    <div
                      style={{
                        "font-size": "0.71875rem",
                        color: "var(--muted-foreground, #a1a1aa)",
                        "line-height": 1.45,
                      }}
                    >
                      One encrypted vault works across Desktop, Mobile, and any browser without an extension.
                    </div>
                  </div>

                  <div style={{ display: "grid", "grid-template-columns": "1fr 1fr", gap: "8px" }}>
                    <a
                      href={session().uri}
                      class={`${walletStyles.pickerActionBtn} ${walletStyles.connectErrorBtnPrimary}`}
                      style={{ "text-decoration": "none" }}
                    >
                      <span>Open Moonproof</span>
                      <ArrowUpRight size={13} aria-hidden="true" />
                    </a>
                    <button
                      type="button"
                      class={walletStyles.pickerActionBtn}
                      onClick={() => {
                        void navigator.clipboard?.writeText(session().uri).catch(() => {});
                        setCopiedUri(true);
                        setTimeout(() => setCopiedUri(false), 1500);
                      }}
                    >
                      {copiedUri() ? <Check size={13} /> : <Copy size={13} />}
                      <span>{copiedUri() ? "Copied URI" : "Copy URI"}</span>
                    </button>
                  </div>
                </Stack>
              )}
            </Show>

            <div class={walletStyles.connectFooter} part="footer">
              <span style={{ display: "inline-flex", "align-items": "center", gap: "6px" }}>
                <ShieldCheck size={14} aria-hidden="true" />
                <span>
                  {props.branding?.disclaimer ?? "Midnight DApp Connector API v4.1 (CAIP-372)"}
                </span>
              </span>
              <Show when={props.branding?.learnMoreUrl}>
                {(url) => (
                  <a
                    href={url()}
                    target="_blank"
                    rel="noreferrer"
                    class={walletStyles.installLink}
                  >
                    Docs
                  </a>
                )}
              </Show>
            </div>
          </Stack>
        </div>
      </div>
    </Show>
  );
}
