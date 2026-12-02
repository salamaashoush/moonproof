import { Badge, Stack } from "@barqjs/arc";
import { Show, createEffect, createSignal, onCleanup, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import {
  formatDustAmount,
  formatNightAmount,
  type MidnightConnectionState,
  type MidnightWalletAddresses,
  type MidnightWalletBalances,
  type MidnightWalletRegistry,
} from "@moonproof/wallet";

import { ConnectDialog } from "./connect-dialog.tsx";
import { walletStyles } from "./styles.ts";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { MidnightAvatar } from "./wallet-icons.tsx";

export interface AccountPickerProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

function shortAddr(addr: string): string {
  return addr.length > 20 ? `${addr.slice(0, 10)}…${addr.slice(-6)}` : addr;
}

export function AccountPicker(props: AccountPickerProps) {
  const [status, setStatus] = createSignal<MidnightConnectionState>(props.registry.status);
  const [walletName, setWalletName] = createSignal<string>(
    props.registry.active?.name ?? "Connected",
  );
  const [accountLabel, setAccountLabel] = createSignal<string | null>(props.registry.accountLabel);
  const [activeNet, setActiveNet] = createSignal<string | null>(props.registry.networkId);
  const [addresses, setAddresses] = createSignal<MidnightWalletAddresses | null>(
    props.registry.addresses,
  );
  const [balances, setBalances] = createSignal<MidnightWalletBalances | null>(
    props.registry.balances,
  );
  const [menuOpen, setMenuOpen] = createSignal(false);
  const [menuPos, setMenuPos] = createSignal<{ top: number; right: number }>({ top: 56, right: 16 });
  const [internalConnectOpen, setInternalConnectOpen] = createSignal(false);
  const [copiedKey, setCopiedKey] = createSignal<string | null>(null);
  const [refreshing, setRefreshing] = createSignal(false);

  let triggerRef: HTMLButtonElement | undefined;
  let popoverRef: HTMLDivElement | undefined;

  function connectOpen(): boolean {
    return props.connectOpen ?? internalConnectOpen();
  }

  function setConnectOpen(next: boolean): void {
    setInternalConnectOpen(next);
    props.onConnectOpenChange?.(next);
  }

  function sync(): void {
    setStatus(props.registry.status);
    setWalletName(props.registry.active?.name ?? "Connected");
    setAccountLabel(props.registry.accountLabel);
    setActiveNet(props.registry.networkId);
    setAddresses(props.registry.addresses);
    setBalances(props.registry.balances);
  }

  onSettled(() => {
    sync();
    return props.registry.onChange(sync);
  });

  function toggleMenu(): void {
    if (!menuOpen() && triggerRef && typeof window !== "undefined") {
      const rect = triggerRef.getBoundingClientRect();
      setMenuPos({
        top: Math.round(rect.bottom + 8),
        right: Math.max(12, Math.round(window.innerWidth - rect.right)),
      });
    }
    setMenuOpen(!menuOpen());
  }

  createEffect(menuOpen, (isOpen) => {
    if (!isOpen || typeof window === "undefined") return;
    const onPointerDown = (e: PointerEvent) => {
      const path = e.composedPath();
      if (
        (triggerRef && path.includes(triggerRef)) ||
        (popoverRef && path.includes(popoverRef))
      ) {
        return;
      }
      setMenuOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMenuOpen(false);
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  function copyAddress(key: string, value: string): void {
    if (!value) return;
    void navigator.clipboard?.writeText(value).catch(() => {});
    setCopiedKey(key);
    setTimeout(() => {
      if (copiedKey() === key) setCopiedKey(null);
    }, 1500);
  }

  async function refreshNow(): Promise<void> {
    if (refreshing()) return;
    setRefreshing(true);
    try {
      await props.registry.refresh();
    } finally {
      setRefreshing(false);
    }
  }

  function switchWallet(): void {
    setMenuOpen(false);
    setConnectOpen(true);
  }

  async function disconnect(): Promise<void> {
    setMenuOpen(false);
    await props.registry.disconnect();
  }

  const primaryAddr = () =>
    addresses()?.unshieldedAddress || addresses()?.shieldedAddress || "";

  const displayLabel = () => {
    const lbl = accountLabel();
    if (lbl && lbl.trim()) return lbl;
    const addr = primaryAddr();
    return addr ? shortAddr(addr) : walletName();
  };

  const formattedNight = () => {
    const b = balances();
    if (!b) return null;
    return formatNightAmount(b.night, activeNet() ?? props.networkId);
  };

  const formattedDust = () => {
    const b = balances();
    if (!b) return null;
    return formatDustAmount(b.dust, activeNet() ?? props.networkId);
  };

  function connectTriggerClass(): string {
    const variant = props.branding?.triggerVariant ?? "pill";
    if (variant === "rounded")
      return `${walletStyles.connectTrigger} ${walletStyles.connectTriggerRounded}`;
    if (variant === "minimal")
      return `${walletStyles.connectTrigger} ${walletStyles.connectTriggerMinimal}`;
    return walletStyles.connectTrigger;
  }

  function triggerClass(): string {
    const variant = props.branding?.triggerVariant ?? "pill";
    if (variant === "rounded")
      return `${walletStyles.pickerTrigger} ${walletStyles.pickerTriggerRounded}`;
    if (variant === "minimal")
      return `${walletStyles.pickerTrigger} ${walletStyles.pickerTriggerMinimal}`;
    return walletStyles.pickerTrigger;
  }

  return (
    <>
      <Show
        when={status() === "connected"}
        fallback={
          <button
            type="button"
            part="trigger"
            class={connectTriggerClass()}
            data-testid="moonproof-connect-button"
            onClick={() => setConnectOpen(true)}
          >
            <WalletIcon size={15} aria-hidden="true" />
            <span>
              {status() === "connecting"
                ? "Syncing Wallet…"
                : (props.branding?.connectLabel ?? "Connect Wallet")}
            </span>
          </button>
        }
      >
        <button
          ref={(el) => {
            triggerRef = el;
          }}
          type="button"
          part="trigger"
          aria-expanded={menuOpen()}
          class={triggerClass()}
          data-testid="moonproof-account-button"
          onClick={toggleMenu}
        >
          <Show when={props.branding?.showBalance !== false && formattedNight()}>
            {(bal) => <span class={walletStyles.pickerBalChip}>{bal()}</span>}
          </Show>
          <Show when={props.branding?.showAvatar !== false}>
            <MidnightAvatar
              seed={primaryAddr() || displayLabel()}
              label={displayLabel()}
              size={20}
            />
          </Show>
          <span>{displayLabel()}</span>
          <ChevronDown size={14} aria-hidden="true" />
        </button>

        <Show when={menuOpen()}>
          <div
            ref={(el) => {
              popoverRef = el;
            }}
            role="dialog"
            part="popover"
            class={walletStyles.pickerPopover}
            aria-label="Connected Midnight wallet"
            style={{
              position: "fixed",
              top: `${menuPos().top}px`,
              right: `${menuPos().right}px`,
              "z-index": "9998",
            }}
          >
            <Stack gap={2.5}>
              <div class={walletStyles.pickerHero}>
                <span class={walletStyles.walletTileLeft}>
                  <MidnightAvatar
                    seed={primaryAddr() || displayLabel()}
                    label={displayLabel()}
                    size={32}
                  />
                  <span class={walletStyles.walletTileText}>
                    <span class={walletStyles.walletTileName}>{displayLabel()}</span>
                    <span class={walletStyles.walletTileSub}>{walletName()}</span>
                  </span>
                </span>
                <Stack gap={1} align="end">
                  <Badge variant="secondary">{activeNet() || props.networkId}</Badge>
                  <button
                    type="button"
                    aria-label="Refresh balances"
                    title="Refresh balances"
                    class={walletStyles.pickerIconBtn}
                    onClick={() => void refreshNow()}
                  >
                    <RefreshCw size={13} />
                  </button>
                </Stack>
              </div>

              <Show when={balances()}>
                <div class={walletStyles.pickerBalGrid}>
                  <div class={walletStyles.pickerBalCard}>
                    <span class={walletStyles.pickerBalLabel}>NIGHT</span>
                    <span class={walletStyles.pickerBalVal}>
                      {formattedNight()?.replace(/ NIGHT$/, "") ?? "0"}
                    </span>
                  </div>
                  <div class={walletStyles.pickerBalCard}>
                    <span class={walletStyles.pickerBalLabel}>DUST</span>
                    <span class={walletStyles.pickerBalVal}>
                      {formattedDust()?.replace(/ DUST$/, "") ?? "0"}
                    </span>
                  </div>
                </div>
              </Show>

              <Show when={addresses()}>
                {(a) => (
                  <Stack gap={1}>
                    <Show when={a().unshieldedAddress}>
                      <div class={walletStyles.pickerAddrRow}>
                        <span class={walletStyles.pickerAddrText} title={a().unshieldedAddress}>
                          {`NIGHT: ${shortAddr(a().unshieldedAddress)}`}
                        </span>
                        <button
                          type="button"
                          aria-label="Copy unshielded address"
                          class={walletStyles.pickerIconBtn}
                          onClick={() => copyAddress("unshielded", a().unshieldedAddress)}
                        >
                          {copiedKey() === "unshielded" ? <Check size={13} /> : <Copy size={13} />}
                        </button>
                      </div>
                    </Show>
                    <Show when={a().shieldedAddress}>
                      <div class={walletStyles.pickerAddrRow}>
                        <span class={walletStyles.pickerAddrText} title={a().shieldedAddress}>
                          {`Shielded: ${shortAddr(a().shieldedAddress)}`}
                        </span>
                        <button
                          type="button"
                          aria-label="Copy shielded address"
                          class={walletStyles.pickerIconBtn}
                          onClick={() => copyAddress("shielded", a().shieldedAddress)}
                        >
                          {copiedKey() === "shielded" ? <Check size={13} /> : <Copy size={13} />}
                        </button>
                      </div>
                    </Show>
                    <Show when={a().dustAddress}>
                      <div class={walletStyles.pickerAddrRow}>
                        <span class={walletStyles.pickerAddrText} title={a().dustAddress}>
                          {`DUST: ${shortAddr(a().dustAddress)}`}
                        </span>
                        <button
                          type="button"
                          aria-label="Copy DUST address"
                          class={walletStyles.pickerIconBtn}
                          onClick={() => copyAddress("dust", a().dustAddress)}
                        >
                          {copiedKey() === "dust" ? <Check size={13} /> : <Copy size={13} />}
                        </button>
                      </div>
                    </Show>
                  </Stack>
                )}
              </Show>

              <div class={walletStyles.pickerFooter}>
                <button
                  type="button"
                  class={walletStyles.pickerActionBtn}
                  onClick={switchWallet}
                >
                  <ArrowLeftRight size={13} aria-hidden="true" />
                  <span>Switch</span>
                </button>
                <button
                  type="button"
                  class={`${walletStyles.pickerActionBtn} ${walletStyles.pickerDangerBtn}`}
                  onClick={() => void disconnect()}
                >
                  <LogOut size={13} aria-hidden="true" />
                  <span>Disconnect</span>
                </button>
              </div>
            </Stack>
          </div>
        </Show>
      </Show>

      <ConnectDialog
        registry={props.registry}
        networkId={props.networkId}
        open={connectOpen()}
        onOpenChange={setConnectOpen}
        branding={props.branding}
        theme={props.theme}
      />
    </>
  );
}
