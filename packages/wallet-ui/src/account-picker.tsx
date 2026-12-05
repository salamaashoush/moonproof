import {
  AccountAvatar,
  AccountCard,
  Badge,
  Button,
  DescriptionList,
  FormattedNumber,
  HashDisplay,
  IconButton,
  Stack,
  StatGroup,
  Text,
} from "@barqjs/arc";
import { For, Show, createSignal, onSettled } from "@barqjs/core";
import { create } from "@barqjs/css";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { Popover, PopoverContent, PopoverTrigger } from "@barqjs/ui/popover";
import type {
  MidnightConnectionState,
  MidnightSavedAccount,
  MidnightWalletAdapter,
  MidnightWalletAddresses,
  MidnightWalletBalances,
  MidnightWalletRegistry,
} from "@moonproof/wallet";

import { dustText, nightText } from "./amounts.ts";
import { ConnectDialog } from "./connect-dialog.tsx";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";

export interface AccountPickerProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const styles = create({
  menu: { inlineSize: "20rem", maxInlineSize: "calc(100vw - 1rem)" },
  name: { whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" },
  account: { justifyContent: "flex-start", inlineSize: "100%" },
  accountName: { flex: "1", minInlineSize: "0", textAlign: "start", overflow: "hidden", textOverflow: "ellipsis" },
  actions: { display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" },
});

function short(address: string): string {
  return address.length > 20 ? `${address.slice(0, 10)}…${address.slice(-6)}` : address;
}

/**
 * The account button over a `MidnightWalletRegistry`: Connect Wallet while
 * nothing is connected, and once a wallet is, its account with the NIGHT and
 * DUST balances and addresses, the wallet's other saved accounts, Refresh,
 * Switch wallet and Disconnect.
 */
export function AccountPicker(props: AccountPickerProps) {
  const [status, setStatus] = createSignal<MidnightConnectionState>(props.registry.status);
  const [wallet, setWallet] = createSignal<MidnightWalletAdapter | null>(props.registry.active);
  const [accountLabel, setAccountLabel] = createSignal<string | null>(props.registry.accountLabel);
  const [network, setNetwork] = createSignal<string | null>(props.registry.networkId);
  const [addresses, setAddresses] = createSignal<MidnightWalletAddresses | null>(props.registry.addresses);
  const [balances, setBalances] = createSignal<MidnightWalletBalances | null>(props.registry.balances);
  const [saved, setSaved] = createSignal<readonly MidnightSavedAccount[]>([]);
  const [ownOpen, setOwnOpen] = createSignal(false);

  function sync(): void {
    setStatus(props.registry.status);
    setWallet(props.registry.active);
    setAccountLabel(props.registry.accountLabel);
    setNetwork(props.registry.networkId);
    setAddresses(props.registry.addresses);
    setBalances(props.registry.balances);
    setSaved(props.registry.active?.listAccounts?.() ?? []);
  }
  onSettled(() => {
    sync();
    return props.registry.onChange(sync);
  });

  const connectOpen = (): boolean => props.connectOpen ?? ownOpen();
  function setConnectOpen(open: boolean): void {
    setOwnOpen(open);
    props.onConnectOpenChange?.(open);
  }

  const networkId = (): string => network() ?? props.networkId;
  const address = (): string => addresses()?.unshieldedAddress || addresses()?.shieldedAddress || "";
  const name = (): string => {
    const label = accountLabel()?.trim();
    if (label) return label;
    return address() === "" ? (wallet()?.name ?? "Connected") : short(address());
  };
  const night = (): string | undefined => {
    const held = balances();
    return held === null ? undefined : nightText(held.night, networkId());
  };
  const dust = (): string | undefined => {
    const held = balances();
    return held === null ? undefined : dustText(held.dust, networkId());
  };
  const shown = (): string | undefined => (props.branding?.showBalance === false ? undefined : night());

  const [menuOpen, setMenuOpen] = createSignal(false);

  function switchAccount(account: MidnightSavedAccount): void {
    const active = wallet();
    setMenuOpen(false);
    if (active === null || account.isActive === true) return;
    void props.registry.connect(active.id, props.networkId, { accountId: account.id, label: account.label });
  }

  function switchWallet(): void {
    setMenuOpen(false);
    setConnectOpen(true);
  }

  function disconnect(): void {
    setMenuOpen(false);
    void props.registry.disconnect();
  }

  function others() {
    const held = addresses();
    if (held === null) return [];
    return [
      ...(held.shieldedAddress && held.shieldedAddress !== address()
        ? [
            {
              id: "shielded",
              term: "Shielded",
              details: <HashDisplay value={held.shieldedAddress} chars={8} copyLabel="Copy the shielded address" />,
            },
          ]
        : []),
      ...(held.dustAddress
        ? [
            {
              id: "dust",
              term: "DUST",
              details: <HashDisplay value={held.dustAddress} chars={8} copyLabel="Copy the DUST address" />,
            },
          ]
        : []),
    ];
  }

  function stats() {
    return [
      { label: "NIGHT", value: <FormattedNumber value={night() ?? "0"} options={{ maximumFractionDigits: 6 }} /> },
      { label: "DUST", value: <FormattedNumber value={dust() ?? "0"} options={{ maximumFractionDigits: 4 }} /> },
    ];
  }

  return (
    <>
      <Show
        when={status() === "connected"}
        fallback={
          <Button data-slot="wallet-connect" onPress={() => setConnectOpen(true)}>
            <WalletIcon aria-hidden="true" />
            {status() === "connecting" ? "Syncing Wallet…" : (props.branding?.connectLabel ?? "Connect Wallet")}
          </Button>
        }
      >
        <Popover isOpen={menuOpen()} onOpenChange={setMenuOpen}>
          <PopoverTrigger>
            <Button variant="ghost" size="sm" data-slot="wallet-account" aria-label={`Wallet: ${name()}`}>
              <AccountAvatar seed={address() || name()} size="sm" />
              <span>{name()}</span>
              <Show when={shown()}>
                {(held: () => string) => (
                  <Text size="xs" color="muted" numeric>
                    <FormattedNumber value={held()} options={{ notation: "compact", maximumFractionDigits: 2 }} />
                    {" NIGHT"}
                  </Text>
                )}
              </Show>
              <ChevronDown aria-hidden="true" />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            sideOffset={6}
            aria-label="Connected Midnight wallet"
            data-slot="wallet-account-content"
            class={styles.menu}
          >
            <Stack gap={3}>
              <AccountCard
                name={name()}
                address={address() === "" ? undefined : address()}
                copyLabel="Copy the unshielded address"
                status={<Badge variant="secondary">{networkId()}</Badge>}
                classes={{ name: styles.name }}
                detail={wallet()?.name === name() ? undefined : wallet()?.name}
                actions={
                  <IconButton label="Refresh balances" size="xs" variant="ghost" onPress={() => void props.registry.refresh()}>
                    <RefreshCw />
                  </IconButton>
                }
              />
              <Show when={balances() !== null}>
                <StatGroup aria-label="Balances" stats={stats()} columns={2} />
              </Show>
              <Show when={others().length > 0}>
                <DescriptionList items={others()} layout="inline" density="compact" divided={false} align="end" />
              </Show>
              <Show when={saved().length > 1}>
                <Stack gap={0.5} aria-label="Accounts">
                  <Text size="xs" color="muted" weight="medium">
                    Accounts
                  </Text>
                  <For each={saved()}>
                    {(account: MidnightSavedAccount) => (
                      <Button
                        variant="ghost"
                        size="sm"
                        class={styles.account}
                        aria-current={account.isActive === true ? "true" : undefined}
                        onPress={() => switchAccount(account)}
                      >
                        <AccountAvatar seed={account.address || account.id} size="sm" />
                        <span class={styles.accountName}>{account.label}</span>
                        <Show when={account.isActive === true}>
                          <Check aria-hidden="true" />
                        </Show>
                      </Button>
                    )}
                  </For>
                </Stack>
              </Show>
              <div class={styles.actions}>
                <Button variant="outline" size="sm" onPress={switchWallet}>
                  <ArrowLeftRight aria-hidden="true" />
                  Switch wallet
                </Button>
                <Button variant="outline" size="sm" onPress={disconnect}>
                  <LogOut aria-hidden="true" />
                  Disconnect
                </Button>
              </div>
            </Stack>
          </PopoverContent>
        </Popover>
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
