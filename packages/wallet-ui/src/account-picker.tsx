import {
  AccountAvatar,
  AccountCard,
  Badge,
  Button,
  type ContextGroup,
  ContextPicker,
  DescriptionList,
  FormattedNumber,
  HashDisplay,
} from "@barqjs/arc";
import { Show, createSignal, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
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

  function chosen(): string | undefined {
    const active = saved().find((one) => one.isActive === true);
    return active === undefined ? undefined : `account:${active.id}`;
  }

  function groups(): ContextGroup[] {
    const accounts = saved();
    return [
      ...(accounts.length === 0
        ? []
        : [
            {
              id: "accounts",
              label: "Accounts",
              options: accounts.map((account) => ({
                id: `account:${account.id}`,
                label: account.label,
                ...(account.address ? { description: short(account.address) } : {}),
                icon: <AccountAvatar seed={account.address || account.id} size="sm" />,
                ...(account.address ? { keywords: [account.address] } : {}),
              })),
            },
          ]),
      {
        id: "wallet",
        label: wallet()?.name ?? "Wallet",
        options: [
          { id: "refresh", label: "Refresh balances", icon: <RefreshCw /> },
          { id: "switch", label: "Switch wallet", icon: <ArrowLeftRight /> },
          { id: "disconnect", label: "Disconnect", icon: <LogOut /> },
        ],
      },
    ];
  }

  function choose(id: string): void {
    if (id === "refresh") {
      void props.registry.refresh();
      return;
    }
    if (id === "switch") {
      setConnectOpen(true);
      return;
    }
    if (id === "disconnect") {
      void props.registry.disconnect();
      return;
    }
    const active = wallet();
    const account = saved().find((one) => `account:${one.id}` === id);
    if (active === null || account === undefined) return;
    void props.registry.connect(active.id, props.networkId, { accountId: account.id, label: account.label });
  }

  function others() {
    const held = addresses();
    if (held === null) return [];
    return [
      ...(held.shieldedAddress && held.shieldedAddress !== address()
        ? [{ id: "shielded", term: "Shielded", details: <HashDisplay value={held.shieldedAddress} copyLabel="Copy the shielded address" /> }]
        : []),
      ...(held.dustAddress
        ? [{ id: "dust", term: "DUST", details: <HashDisplay value={held.dustAddress} copyLabel="Copy the DUST address" /> }]
        : []),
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
        <ContextPicker
          label="Midnight wallet"
          value={chosen()}
          groups={groups()}
          trigger={{
            label: name(),
            icon: <AccountAvatar seed={address() || name()} size="sm" />,
            meta:
              shown() === undefined ? undefined : (
                <>
                  <FormattedNumber value={shown() ?? "0"} options={{ notation: "compact", maximumFractionDigits: 2 }} />
                  {" NIGHT"}
                </>
              ),
          }}
          onSelect={choose}
          header={
            <AccountCard
              name={name()}
              address={address() === "" ? undefined : address()}
              copyLabel="Copy the unshielded address"
              status={<Badge variant="secondary">{networkId()}</Badge>}
              balance={night()}
              unit="NIGHT"
              detail={
                dust() === undefined ? undefined : (
                  <>
                    <FormattedNumber value={dust() ?? "0"} options={{ maximumFractionDigits: 4 }} />
                    {" DUST"}
                  </>
                )
              }
            >
              <Show when={others().length > 0}>
                <DescriptionList items={others()} density="compact" divided={false} />
              </Show>
            </AccountCard>
          }
        />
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
