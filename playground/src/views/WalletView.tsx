import { Badge, Button, InlineAlert, Input, Text, toast } from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { ArrowRightLeft } from "@barqjs/lucide/icons/arrow-right-left";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Droplets } from "@barqjs/lucide/icons/droplets";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Plus } from "@barqjs/lucide/icons/plus";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { Wallet } from "@barqjs/lucide/icons/wallet";

import {
  LOCAL_PROOF_SERVER_URL,
  formatDustAmount,
  formatNightAmount,
  type InAppWalletProfile,
  type LiveWalletSnapshot,
  type ProofServerMode,
  type ProofServerProbeResult,
} from "../compact/live-sdk.ts";
import type { DevAccount } from "../compact/protocol.ts";
import type {
  DiscoveredMidnightWallet,
  NetworkTarget,
} from "../compact/remote.ts";
import { shell, viewHeader } from "../shell.ts";

export interface WalletViewProps {
  readonly target: NetworkTarget;
  readonly accounts: readonly DevAccount[];
  readonly activeAccount: string;
  readonly vault: readonly InAppWalletProfile[];
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly proofServerMode: ProofServerMode;
  readonly proofServerUrl: string;
  readonly proofServerStatus: ProofServerProbeResult | undefined;
  readonly discoveredWallets: readonly DiscoveredMidnightWallet[];
  readonly onChangeProofServerMode: (mode: ProofServerMode) => void;
  readonly onChangeProofServerUrl: (url: string) => void;
  readonly onProbeProofServer: () => void;
  readonly onCancelWalletSync: () => void;
  readonly onSelectAccount: (name: string) => void;
  readonly onFaucet: (name: string) => Promise<void>;
  readonly onTransfer: (from: string, to: string, amount: number) => Promise<void>;
  readonly onCreateAccount: (name: string, mnemonic?: string) => Promise<void>;
  readonly onGenerateMnemonic: () => Promise<string>;
  readonly onConnectInAppWallet: (profile: InAppWalletProfile) => Promise<void>;
  readonly onCreateInAppWallet: (
    name: string,
    kind: "seed" | "mnemonic",
    secret?: string,
    autoConnect?: boolean,
  ) => Promise<void>;
  readonly onDeleteInAppWallet: (id: string) => void;
  readonly onSyncLiveWallet: () => Promise<void>;
  readonly onSendLiveTransfer: (
    kind: "unshielded" | "shielded",
    recipient: string,
    amount: bigint,
  ) => Promise<void>;
  readonly onConnectExtensionWallet: (key: string) => Promise<void>;
  readonly onDisconnectLiveWallet: () => void;
}

export function WalletView(props: WalletViewProps) {
  // Local simulator transfer/create state
  const [toAccount, setToAccount] = createSignal("bob");
  const [amount, setAmount] = createSignal("10000");
  const [newName, setNewName] = createSignal("");
  const [mnemonic, setMnemonic] = createSignal("");

  // Remote in-app Moonproof Wallet state
  const [vaultName, setVaultName] = createSignal("");
  const [vaultSecret, setVaultSecret] = createSignal("");
  const [vaultKind, setVaultKind] = createSignal<"mnemonic" | "seed">("mnemonic");
  const [liveRecipient, setLiveRecipient] = createSignal("");
  const [liveAmount, setLiveAmount] = createSignal("1000000");
  const [liveTransferKind, setLiveTransferKind] = createSignal<"unshielded" | "shielded">(
    "unshielded",
  );
  const [transferBusy, setTransferBusy] = createSignal(false);

  const activeObj = () => props.accounts.find((a) => a.name === props.activeAccount);
  const copy = (label: string, val: string) => {
    void navigator.clipboard?.writeText(val);
    toast.success(`Copied ${label}`);
  };

  return (
    <div class={shell.view}>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>Moonproof Wallet</span>
      </div>
      <div class={shell.scroll}>
        <Show
          when={props.target.kind === "local"}
          fallback={
            <>
              {/* Active Live Wallet Card (In-App Moonproof Wallet OR Extension) */}
              <div class={shell.section}>
                <span class={shell.sectionHeading}>
                  Active Wallet — {props.target.label}
                </span>
                <Show
                  when={props.liveWallet}
                  fallback={
                    <Show
                      when={props.walletBusy}
                      fallback={
                        <InlineAlert tone="info" title="No wallet connected on this network">
                          Connect a built-in Moonproof Wallet below (runs off the main thread in a
                          Web Worker) or connect an external browser extension (`window.midnight`).
                        </InlineAlert>
                      }
                    >
                      <InlineAlert tone="info" title="Syncing Wallet in Background Worker…">
                        Folding {props.target.label} chain state off the main thread so the IDE
                        stays responsive.
                        <div style="margin-top:6px;">
                          <Button
                            size="sm"
                            variant="outline"
                            onPress={props.onCancelWalletSync}
                            data-testid="cancel-wallet-sync"
                          >
                            Cancel Sync
                          </Button>
                        </div>
                      </InlineAlert>
                    </Show>
                  }
                >
                  {(w) => (
                    <div class={shell.card}>
                      <div class={shell.rowBetween}>
                        <div class={shell.rowWrap}>
                          <strong style="font-size:13px;">{w().name}</strong>
                          <Badge variant="secondary">
                            {w().source === "in-app" ? "In-App WASM" : "Extension"}
                          </Badge>
                        </div>
                        <div class={shell.rowWrap}>
                          <Button
                            size="sm"
                            variant="ghost"
                            disabled={props.walletBusy}
                            onPress={() => void props.onSyncLiveWallet()}
                          >
                            <RefreshCw size={11} /> Sync
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onPress={props.onDisconnectLiveWallet}
                          >
                            Disconnect
                          </Button>
                        </div>
                      </div>

                      <div style="display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:8px;">
                        <div
                          class={shell.card}
                          style="padding:8px;min-width:0;overflow:hidden;"
                          title={`${w().nightBalance.toLocaleString()} STARs`}
                        >
                          <span class={shell.sectionHeading}>NIGHT</span>
                          <strong style="font-size:14px;font-family:var(--font-mono);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">
                            {formatNightAmount(w().nightBalance)}
                          </strong>
                        </div>
                        <div
                          class={shell.card}
                          style="padding:8px;min-width:0;overflow:hidden;"
                          title={`${w().dustBalance.toLocaleString()} SPECKs`}
                        >
                          <span class={shell.sectionHeading}>DUST</span>
                          <strong style="font-size:14px;font-family:var(--font-mono);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">
                            {formatDustAmount(w().dustBalance)}
                          </strong>
                        </div>
                      </div>

                      <div style="display:flex;flex-direction:column;gap:4px;">
                        <Show when={w().unshieldedAddress}>
                          <div class={shell.rowBetween}>
                            <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                              NIGHT: {w().unshieldedAddress.slice(0, 18)}…{w().unshieldedAddress.slice(-6)}
                            </span>
                            <Button
                              size="sm"
                              variant="ghost"
                              onPress={() => copy("unshielded address", w().unshieldedAddress)}
                            >
                              <Copy size={11} />
                            </Button>
                          </div>
                        </Show>
                        <Show when={w().shieldedAddress}>
                          <div class={shell.rowBetween}>
                            <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                              Shielded: {w().shieldedAddress.slice(0, 18)}…{w().shieldedAddress.slice(-6)}
                            </span>
                            <Button
                              size="sm"
                              variant="ghost"
                              onPress={() => copy("shielded address", w().shieldedAddress)}
                            >
                              <Copy size={11} />
                            </Button>
                          </div>
                        </Show>
                        <Show when={w().dustAddress}>
                          <div class={shell.rowBetween}>
                            <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                              DUST: {w().dustAddress.slice(0, 18)}…{w().dustAddress.slice(-6)}
                            </span>
                            <Button
                              size="sm"
                              variant="ghost"
                              onPress={() => copy("DUST address", w().dustAddress)}
                            >
                              <Copy size={11} />
                            </Button>
                          </div>
                        </Show>
                      </div>

                      <Show when={props.target.kind === "remote" && props.target.faucetUrl}>
                        <div class={shell.rowWrap}>
                          <Button
                            size="sm"
                            variant="outline"
                            onPress={() => {
                              copy("unshielded address", w().unshieldedAddress);
                              if (props.target.kind === "remote" && props.target.faucetUrl) {
                                window.open(props.target.faucetUrl, "_blank", "noopener,noreferrer");
                              }
                            }}
                          >
                            <ExternalLink size={11} /> Copy Address &amp; Open Faucet
                          </Button>
                        </div>
                      </Show>
                    </div>
                  )}
                </Show>
              </div>

              {/* Send Real On-Chain Transfer */}
              <Show when={props.liveWallet}>
                <div class={shell.section}>
                  <span class={shell.sectionHeading}>Send On-Chain Transfer</span>
                  <div class={shell.card}>
                    <div class={shell.rowWrap}>
                      <Button
                        size="sm"
                        variant={liveTransferKind() === "unshielded" ? "default" : "ghost"}
                        onPress={() => setLiveTransferKind("unshielded")}
                      >
                        Unshielded
                      </Button>
                      <Button
                        size="sm"
                        variant={liveTransferKind() === "shielded" ? "default" : "ghost"}
                        onPress={() => setLiveTransferKind("shielded")}
                      >
                        Shielded
                      </Button>
                    </div>
                    <Input
                      size="sm"
                      aria-label="Recipient Midnight address"
                      placeholder={
                        liveTransferKind() === "unshielded"
                          ? "mn_addr_... (Bech32m)"
                          : "mn_shield-addr_... (Bech32m)"
                      }
                      value={liveRecipient()}
                      onInput={(e) => setLiveRecipient((e.currentTarget as HTMLInputElement).value)}
                    />
                    <Input
                      size="sm"
                      aria-label="Amount in base units"
                      placeholder="Amount (e.g. 1000000)"
                      value={liveAmount()}
                      onInput={(e) => setLiveAmount((e.currentTarget as HTMLInputElement).value)}
                    />
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={transferBusy() || props.walletBusy}
                      onPress={async () => {
                        const recipient = liveRecipient().trim();
                        if (!recipient) {
                          toast.error("Enter a recipient Bech32m address");
                          return;
                        }
                        let val: bigint;
                        try {
                          val = BigInt(liveAmount().trim());
                          if (val <= 0n) throw new Error();
                        } catch {
                          toast.error("Enter a positive integer amount");
                          return;
                        }
                        setTransferBusy(true);
                        try {
                          await props.onSendLiveTransfer(liveTransferKind(), recipient, val);
                          setLiveRecipient("");
                        } finally {
                          setTransferBusy(false);
                        }
                      }}
                    >
                      <ArrowRightLeft size={12} />{" "}
                      {transferBusy() ? "Proving & Submitting…" : "Send Transfer"}
                    </Button>
                  </div>
                </div>
              </Show>

              {/* Built-In Moonproof Wallet Vault */}
              <div class={shell.section}>
                <span class={shell.sectionHeading}>
                  In-App Moonproof Wallets ({props.vault.length})
                </span>
                <For each={props.vault}>
                  {(profile) => {
                    const isActive = () =>
                      props.liveWallet?.source === "in-app" &&
                      props.liveWallet.walletId === profile.id;
                    return (
                      <div class={shell.card}>
                        <div class={shell.rowBetween}>
                          <div class={shell.optionText}>
                            <span class={shell.optionTitle}>
                              {profile.name}
                              <Show when={profile.isGenesis}> · Genesis</Show>
                            </span>
                            <span class={shell.optionDesc}>
                              {profile.kind === "mnemonic" ? "BIP-39 Mnemonic" : "32-byte HD Seed"}
                            </span>
                          </div>
                          <Show
                            when={isActive()}
                            fallback={
                              <Button
                                size="sm"
                                variant="default"
                                disabled={props.walletBusy}
                                onPress={() => void props.onConnectInAppWallet(profile)}
                                data-testid={`connect-inapp-${profile.id}`}
                              >
                                {props.walletBusy ? "Syncing…" : "Connect"}
                              </Button>
                            }
                          >
                            <Badge variant="default">Connected</Badge>
                          </Show>
                        </div>
                        <div class={shell.rowWrap}>
                          <Button
                            size="sm"
                            variant="ghost"
                            onPress={() =>
                              copy(
                                profile.kind === "mnemonic" ? "mnemonic phrase" : "hex seed",
                                profile.secret,
                              )
                            }
                          >
                            <Copy size={11} /> Copy Secret
                          </Button>
                          <Show when={!profile.isGenesis}>
                            <Button
                              size="sm"
                              variant="ghost"
                              onPress={() => props.onDeleteInAppWallet(profile.id)}
                            >
                              <Trash2 size={11} /> Remove
                            </Button>
                          </Show>
                        </div>
                      </div>
                    );
                  }}
                </For>
              </div>

              {/* Create / Import In-App Wallet */}
              <div class={shell.section}>
                <span class={shell.sectionHeading}>Create or Import In-App Wallet</span>
                <div class={shell.card}>
                  <Input
                    size="sm"
                    aria-label="New wallet name"
                    placeholder="Wallet name (e.g. Preview Dev)"
                    value={vaultName()}
                    onInput={(e) => setVaultName((e.currentTarget as HTMLInputElement).value)}
                  />
                  <div class={shell.rowWrap}>
                    <Button
                      size="sm"
                      variant={vaultKind() === "mnemonic" ? "default" : "ghost"}
                      onPress={() => setVaultKind("mnemonic")}
                    >
                      Mnemonic
                    </Button>
                    <Button
                      size="sm"
                      variant={vaultKind() === "seed" ? "default" : "ghost"}
                      onPress={() => setVaultKind("seed")}
                    >
                      Hex Seed
                    </Button>
                  </div>
                  <textarea
                    class={shell.codeTextarea}
                    style="min-height:3.6rem;"
                    placeholder={
                      vaultKind() === "mnemonic"
                        ? "Paste 12/24-word BIP-39 phrase, or click Generate…"
                        : "Paste 64-char hex seed, or leave empty to generate…"
                    }
                    value={vaultSecret()}
                    onInput={(e) => setVaultSecret(e.currentTarget.value)}
                  />
                  <div class={shell.rowWrap}>
                    <Show when={vaultKind() === "mnemonic"}>
                      <Button
                        size="sm"
                        variant="ghost"
                        onPress={async () => {
                          const phrase = await props.onGenerateMnemonic();
                          setVaultSecret(phrase);
                        }}
                      >
                        <KeyRound size={11} /> Generate BIP-39
                      </Button>
                    </Show>
                    <Button
                      size="sm"
                      disabled={props.walletBusy}
                      onPress={async () => {
                        const name = vaultName().trim() || `Wallet ${props.vault.length + 1}`;
                        await props.onCreateInAppWallet(
                          name,
                          vaultKind(),
                          vaultSecret().trim() || undefined,
                          true,
                        );
                        setVaultName("");
                        setVaultSecret("");
                      }}
                    >
                      <Plus size={11} /> Save &amp; Connect
                    </Button>
                  </div>
                </div>
              </div>

              {/* Proving Configuration (Local Proof Server / Network Remote / Custom) */}
              <div class={shell.section}>
                <span class={shell.sectionHeading}>ZK Proving Configuration</span>
                <div class={shell.card}>
                  <div class={shell.rowBetween}>
                    <div class={shell.rowWrap}>
                      <Button
                        size="sm"
                        variant={props.proofServerMode === "local" ? "default" : "ghost"}
                        onPress={() => props.onChangeProofServerMode("local")}
                      >
                        Local (127.0.0.1:6300)
                      </Button>
                      <Show
                        when={
                          props.target.kind === "remote" &&
                          props.target.proofServerUrl &&
                          props.target.proofServerUrl !== LOCAL_PROOF_SERVER_URL
                        }
                      >
                        <Button
                          size="sm"
                          variant={props.proofServerMode === "remote" ? "default" : "ghost"}
                          onPress={() => props.onChangeProofServerMode("remote")}
                        >
                          Network Remote
                        </Button>
                      </Show>
                      <Button
                        size="sm"
                        variant={props.proofServerMode === "custom" ? "default" : "ghost"}
                        onPress={() => props.onChangeProofServerMode("custom")}
                      >
                        Custom
                      </Button>
                    </div>
                    <Show when={props.proofServerStatus}>
                      {(st) => (
                        <Badge
                          variant={
                            st().state === "online"
                              ? "secondary"
                              : st().state === "offline"
                                ? "destructive"
                                : "outline"
                          }
                        >
                          {st().state === "online"
                            ? `online · ${st().latencyMs ?? 0}ms`
                            : st().state}
                        </Badge>
                      )}
                    </Show>
                  </div>

                  <div class={shell.rowBetween}>
                    <Input
                      size="sm"
                      aria-label="Midnight proof server URL"
                      placeholder="http://127.0.0.1:6300"
                      value={props.proofServerUrl}
                      onInput={(e) => {
                        props.onChangeProofServerMode("custom");
                        props.onChangeProofServerUrl((e.currentTarget as HTMLInputElement).value);
                      }}
                    />
                    <Button size="sm" variant="outline" onPress={props.onProbeProofServer}>
                      Test
                    </Button>
                  </div>

                  <Text size="xs" color="muted">
                    Local Simulator runs circuits in-process in WASM without proofs. Live Midnight
                    networks prove via an HTTP Proof Server (run `moonproof proof-server` locally on
                    :6300, or use the network&apos;s remote proof server).
                  </Text>
                </div>
              </div>

              {/* External Browser Wallet Extension Option */}
              <div class={shell.section}>
                <span class={shell.sectionHeading}>
                  External Browser Wallets (window.midnight)
                </span>
                <Show
                  when={props.discoveredWallets.length > 0}
                  fallback={
                    <div class={shell.card}>
                      <Text size="xs" color="muted">
                        No browser extension detected on `window.midnight`. Install Lace Midnight or
                        Moonproof Extension if you prefer signing outside the Playground.
                      </Text>
                    </div>
                  }
                >
                  <For each={props.discoveredWallets}>
                    {(dw) => (
                      <div class={shell.card}>
                        <div class={shell.rowBetween}>
                          <div class={shell.optionText}>
                            <span class={shell.optionTitle}>{dw.name}</span>
                            <span class={shell.optionDesc}>
                              {dw.rdns} · API v{dw.apiVersion}
                            </span>
                          </div>
                          <Button
                            size="sm"
                            variant="outline"
                            disabled={props.walletBusy}
                            onPress={() => void props.onConnectExtensionWallet(dw.key)}
                          >
                            Connect
                          </Button>
                        </div>
                      </div>
                    )}
                  </For>
                </Show>
              </div>

              {/* Recent On-Chain Wallet History */}
              <Show when={(props.liveWallet?.txHistory.length ?? 0) > 0}>
                <div class={shell.section}>
                  <span class={shell.sectionHeading}>
                    Wallet Tx History ({props.liveWallet!.txHistory.length})
                  </span>
                  <For each={props.liveWallet!.txHistory.slice(0, 8)}>
                    {(tx) => (
                      <div class={shell.card} style="padding:8px;">
                        <div class={shell.rowBetween}>
                          <span style="font-size:11px;font-family:var(--font-mono);">
                            {tx.txHash.slice(0, 14)}…{tx.txHash.slice(-6)}
                          </span>
                          <Badge variant="outline">{tx.status}</Badge>
                        </div>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </>
          }
        >
          {/* Local Simulator Dev Accounts */}
          <div class={shell.section}>
            <span class={shell.sectionHeading}>Active Simulator Account</span>
            <Show when={activeObj()}>
              {(a) => (
                <div class={shell.card}>
                  <div class={shell.rowBetween}>
                    <div class={shell.rowWrap}>
                      <Wallet size={14} />
                      <strong style="font-size:13px;">{a().name}</strong>
                      <Badge variant="secondary">HD m/44&apos;/2400&apos;/0&apos;</Badge>
                    </div>
                    <Button size="sm" variant="outline" onPress={() => void props.onFaucet(a().name)}>
                      <Droplets size={11} /> +100k NIGHT
                    </Button>
                  </div>

                  <div style="display:grid;grid-template-columns:1fr 1fr;gap:8px;">
                    <div class={shell.card} style="padding:8px;">
                      <span class={shell.sectionHeading}>NIGHT</span>
                      <strong style="font-size:14px;font-family:var(--font-mono);">
                        {a().nightBalance.toLocaleString()}
                      </strong>
                    </div>
                    <div class={shell.card} style="padding:8px;">
                      <span class={shell.sectionHeading}>DUST</span>
                      <strong style="font-size:14px;font-family:var(--font-mono);">
                        {a().dustBalance.toLocaleString()}
                      </strong>
                    </div>
                  </div>

                  <div style="display:flex;flex-direction:column;gap:4px;">
                    <div class={shell.rowBetween}>
                      <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                        Unshielded: {a().unshieldedAddress.slice(0, 16)}…
                        {a().unshieldedAddress.slice(-6)}
                      </span>
                      <Button
                        size="sm"
                        variant="ghost"
                        onPress={() => copy("unshielded address", a().unshieldedAddress)}
                      >
                        <Copy size={11} />
                      </Button>
                    </div>
                    <div class={shell.rowBetween}>
                      <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                        Shielded: {a().shieldedAddress.slice(0, 16)}…
                        {a().shieldedAddress.slice(-6)}
                      </span>
                      <Button
                        size="sm"
                        variant="ghost"
                        onPress={() => copy("shielded address", a().shieldedAddress)}
                      >
                        <Copy size={11} />
                      </Button>
                    </div>
                    <div class={shell.rowBetween}>
                      <span style="font-size:11px;font-family:var(--font-mono);color:var(--muted-foreground);">
                        Coin PK: 0x{a().coinPublicKey.slice(0, 12)}…
                      </span>
                      <Button
                        size="sm"
                        variant="ghost"
                        onPress={() => copy("coin public key", a().coinPublicKey)}
                      >
                        <Copy size={11} />
                      </Button>
                    </div>
                  </div>
                </div>
              )}
            </Show>
          </div>

          <div class={shell.section}>
            <span class={shell.sectionHeading}>Transfer NIGHT (Simulator)</span>
            <div class={shell.card}>
              <div style="display:flex;flex-direction:column;gap:6px;">
                <label style="font-size:11px;color:var(--muted-foreground);">Recipient</label>
                <select
                  value={toAccount()}
                  onChange={(e) => setToAccount(e.currentTarget.value)}
                  class={shell.nativeSelect}
                >
                  <For each={props.accounts.filter((a) => a.name !== props.activeAccount)}>
                    {(a) => <option value={a.name}>{a.name}</option>}
                  </For>
                </select>
                <label style="font-size:11px;color:var(--muted-foreground);">Amount (NIGHT)</label>
                <Input
                  size="sm"
                  value={amount()}
                  onInput={(e) => setAmount((e.currentTarget as HTMLInputElement).value)}
                />
                <Button
                  size="sm"
                  variant="outline"
                  onPress={() => {
                    const n = Number(amount());
                    if (!Number.isFinite(n) || n <= 0) {
                      toast.error("Enter a positive NIGHT amount");
                      return;
                    }
                    void props.onTransfer(props.activeAccount, toAccount(), Math.floor(n));
                  }}
                >
                  <ArrowRightLeft size={12} /> Send {amount()} NIGHT → {toAccount()}
                </Button>
              </div>
            </div>
          </div>

          <div class={shell.section}>
            <span class={shell.sectionHeading}>Create Simulator HD Account</span>
            <div class={shell.card}>
              <Input
                size="sm"
                placeholder="Account name (e.g. treasury)"
                value={newName()}
                onInput={(e) => setNewName((e.currentTarget as HTMLInputElement).value)}
              />
              <textarea
                class={shell.codeTextarea}
                style="min-height:3.6rem;"
                placeholder="Optional BIP-39 mnemonic (click Generate or leave empty)…"
                value={mnemonic()}
                onInput={(e) => setMnemonic(e.currentTarget.value)}
              />
              <div class={shell.rowWrap}>
                <Button
                  size="sm"
                  variant="ghost"
                  onPress={async () => {
                    const phrase = await props.onGenerateMnemonic();
                    setMnemonic(phrase);
                  }}
                >
                  <KeyRound size={11} /> Generate BIP-39
                </Button>
                <Button
                  size="sm"
                  onPress={async () => {
                    const n = newName().trim();
                    if (!n) {
                      toast.error("Enter an account name");
                      return;
                    }
                    await props.onCreateAccount(n, mnemonic().trim() || undefined);
                    setNewName("");
                    setMnemonic("");
                  }}
                >
                  <Plus size={11} /> Create Account
                </Button>
              </div>
            </div>
          </div>

          <div class={shell.section}>
            <span class={shell.sectionHeading}>All Simulator Accounts ({props.accounts.length})</span>
            <For each={props.accounts}>
              {(a) => (
                <button
                  type="button"
                  class={`${shell.optionRow} ${
                    a.name === props.activeAccount ? shell.optionRowActive : ""
                  }`}
                  onClick={() => props.onSelectAccount(a.name)}
                >
                  <div class={shell.optionText}>
                    <span class={shell.optionTitle}>{a.name}</span>
                    <span class={shell.optionDesc}>
                      {a.nightBalance.toLocaleString()} NIGHT · {a.dustBalance.toLocaleString()} DUST
                    </span>
                  </div>
                </button>
              )}
            </For>
          </div>
        </Show>
      </div>
    </div>
  );
}
