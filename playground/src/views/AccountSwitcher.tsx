import { Button } from "@barqjs/arc";
import { For, Show, createSignal, onCleanup } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Droplets } from "@barqjs/lucide/icons/droplets";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Wallet } from "@barqjs/lucide/icons/wallet";

import {
  formatDustAmount,
  formatNightAmount,
  type InAppWalletProfile,
  type LiveWalletSnapshot,
} from "../compact/live-sdk.ts";
import type { DevAccount } from "../compact/protocol.ts";
import type {
  DiscoveredMidnightWallet,
  NetworkTarget,
} from "../compact/remote.ts";
import { shell } from "../shell.ts";

export interface AccountSwitcherProps {
  readonly target: NetworkTarget;
  readonly accounts: readonly DevAccount[];
  readonly activeAccount: string;
  readonly vault: readonly InAppWalletProfile[];
  readonly discoveredWallets: readonly DiscoveredMidnightWallet[];
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly onSelect: (account: string) => void;
  readonly onFaucet: (account: string) => void;
  readonly onConnectInAppWallet: (profile: InAppWalletProfile) => void;
  readonly onConnectExtensionWallet: (key: string) => void;
  readonly onSyncLiveWallet: () => void;
  readonly onDisconnectLiveWallet: () => void;
  readonly onOpenWallet: () => void;
}

export function AccountSwitcher(props: AccountSwitcherProps) {
  const [open, setOpen] = createSignal(false);
  const [pos, setPos] = createSignal<{ top: number; right: number }>({ top: 44, right: 12 });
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

  const active = () => props.accounts.find((a) => a.name === props.activeAccount);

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
        data-testid="account-switcher"
      >
        <Wallet size={13} />
        <Show
          when={props.target.kind === "local"}
          fallback={
            <Show
              when={props.liveWallet}
              fallback={<span>{props.walletBusy ? "Syncing Wallet…" : "Select Wallet"}</span>}
            >
              {(w) => (
                <>
                  <span>{w().name}</span>
                  <span class={shell.pillMeta}>{formatNightAmount(w().nightBalance)} NIGHT</span>
                </>
              )}
            </Show>
          }
        >
          <span>{props.activeAccount}</span>
          <Show when={active()}>
            {(a) => (
              <span class={shell.pillMeta}>{a().nightBalance.toLocaleString()} NIGHT</span>
            )}
          </Show>
        </Show>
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
          aria-label="Midnight wallet"
        >
          <Show
            when={props.target.kind === "local"}
            fallback={
              <>
                <div class={shell.popoverHeader}>
                  <span class={shell.popoverHeading}>Wallet ({props.target.label})</span>
                  <Show when={props.liveWallet}>
                    <Button size="sm" variant="ghost" onPress={props.onSyncLiveWallet}>
                      <RefreshCw size={11} /> Sync
                    </Button>
                  </Show>
                </div>
                <div class={shell.popoverBody}>
                  <Show when={props.liveWallet}>
                    {(w) => (
                      <div class={shell.card}>
                        <div class={shell.rowBetween}>
                          <strong style="font-size:12px;">{w().name}</strong>
                          <span class={shell.optionTag}>
                            {w().source === "in-app" ? "In-App" : "Extension"}
                          </span>
                        </div>
                        <div style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                          {w().unshieldedAddress.slice(0, 18)}…{w().unshieldedAddress.slice(-6)}
                        </div>
                        <div style="font-size:11px;font-family:var(--font-mono);">
                          {formatNightAmount(w().nightBalance)} NIGHT ·{" "}
                          {formatDustAmount(w().dustBalance)} DUST
                        </div>
                        <div class={shell.rowWrap}>
                          <Button
                            size="sm"
                            variant="ghost"
                            onPress={() =>
                              void navigator.clipboard?.writeText(w().unshieldedAddress)
                            }
                          >
                            <Copy size={11} /> Copy Addr
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onPress={() => {
                              props.onDisconnectLiveWallet();
                              setOpen(false);
                            }}
                          >
                            Disconnect
                          </Button>
                        </div>
                      </div>
                    )}
                  </Show>

                  <div class={shell.popoverSection}>
                    <div class={shell.popoverLabel}>In-App Moonproof Wallets</div>
                    <For each={props.vault}>
                      {(profile) => {
                        const isActive = () =>
                          props.liveWallet?.source === "in-app" &&
                          props.liveWallet.walletId === profile.id;
                        return (
                          <button
                            type="button"
                            class={`${shell.optionRow} ${isActive() ? shell.optionRowActive : ""}`}
                            disabled={props.walletBusy}
                            onClick={() => {
                              props.onConnectInAppWallet(profile);
                              setOpen(false);
                            }}
                          >
                            <div class={shell.optionText}>
                              <span class={shell.optionTitle}>{profile.name}</span>
                              <span class={shell.optionDesc}>
                                {profile.isGenesis
                                  ? "Pre-funded Localdev Genesis Seed"
                                  : profile.kind === "mnemonic"
                                    ? "In-App BIP-39 Wallet"
                                    : "In-App HD Seed Wallet"}
                              </span>
                            </div>
                            <Show when={isActive()}>
                              <Check size={14} />
                            </Show>
                          </button>
                        );
                      }}
                    </For>
                  </div>

                  <Show when={props.discoveredWallets.length > 0}>
                    <div class={shell.popoverSection}>
                      <div class={shell.popoverLabel}>Browser Extensions (window.midnight)</div>
                      <For each={props.discoveredWallets}>
                        {(dw) => (
                          <button
                            type="button"
                            class={shell.optionRow}
                            disabled={props.walletBusy}
                            onClick={() => {
                              props.onConnectExtensionWallet(dw.key);
                              setOpen(false);
                            }}
                          >
                            <div class={shell.optionText}>
                              <span class={shell.optionTitle}>{dw.name}</span>
                              <span class={shell.optionDesc}>v{dw.apiVersion}</span>
                            </div>
                            <span class={shell.optionTag}>Connect</span>
                          </button>
                        )}
                      </For>
                    </div>
                  </Show>

                  <Show when={props.target.kind === "remote" && props.target.faucetUrl}>
                    <div class={shell.popoverSection}>
                      <Button
                        size="sm"
                        variant="outline"
                        onPress={() => {
                          if (props.target.kind === "remote" && props.target.faucetUrl) {
                            window.open(props.target.faucetUrl, "_blank", "noopener,noreferrer");
                          }
                        }}
                      >
                        <ExternalLink size={12} /> Open {props.target.label} Faucet
                      </Button>
                    </div>
                  </Show>
                </div>
                <div class={shell.popoverFooter}>
                  <span class={shell.popoverSubbadge}>@moonproof/node WASM</span>
                  <Button
                    size="sm"
                    variant="ghost"
                    onPress={() => {
                      props.onOpenWallet();
                      setOpen(false);
                    }}
                  >
                    Manage Wallets →
                  </Button>
                </div>
              </>
            }
          >
            <div class={shell.popoverHeader}>
              <span class={shell.popoverHeading}>Simulator Accounts</span>
              <span class={shell.popoverSubbadge}>NIGHT / DUST</span>
            </div>
            <div class={shell.popoverBody}>
              <div class={shell.popoverSection}>
                <For each={props.accounts}>
                  {(acct) => {
                    const isActive = () => acct.name === props.activeAccount;
                    return (
                      <button
                        type="button"
                        class={`${shell.optionRow} ${isActive() ? shell.optionRowActive : ""}`}
                        onClick={() => {
                          props.onSelect(acct.name);
                          setOpen(false);
                        }}
                      >
                        <div class={shell.optionText}>
                          <span class={shell.optionTitle}>{acct.name}</span>
                          <span class={shell.optionDesc}>
                            {acct.nightBalance.toLocaleString()} NIGHT ·{" "}
                            {acct.dustBalance.toLocaleString()} DUST
                          </span>
                        </div>
                        <div class={shell.optionRight}>
                          <Show when={isActive()}>
                            <Check size={14} />
                          </Show>
                        </div>
                      </button>
                    );
                  }}
                </For>
              </div>
            </div>
            <div class={shell.popoverFooter}>
              <Button
                size="sm"
                variant="outline"
                onPress={() => {
                  props.onFaucet(props.activeAccount);
                }}
              >
                <Droplets size={12} /> +100k NIGHT
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onPress={() => {
                  props.onOpenWallet();
                  setOpen(false);
                }}
              >
                Full Wallet →
              </Button>
            </div>
          </Show>
        </div>
      </Show>
    </>
  );
}
