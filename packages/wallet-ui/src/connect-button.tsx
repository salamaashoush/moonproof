import { AccountMenu, type WalletAddress, type WalletBalance, ConnectButton as WalletConnectButton } from "@barqjs/arc-wallet";
import { Show, createSignal, onSettled } from "@barqjs/core";
import type {
  MidnightConnectionState,
  MidnightSavedAccount,
  MidnightWalletAdapter,
  MidnightWalletAddresses,
  MidnightWalletBalances,
  MidnightWalletRegistry,
} from "@moonproof/wallet";

import { dustText, nightText } from "./amounts.ts";
import { ConnectDialog, walletIconOf } from "./connect-dialog.tsx";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";

export interface ConnectButtonProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

/**
 * The wallet button over a `MidnightWalletRegistry`: Connect wallet while
 * nothing is connected, and once a wallet is, its account with the NIGHT
 * balance, DUST against its cap, the shielded and DUST addresses, the
 * wallet's other saved accounts, Switch wallet and Disconnect.
 */
export function ConnectButton(props: ConnectButtonProps) {
  const [status, setStatus] = createSignal<MidnightConnectionState>(props.registry.status);
  const [wallet, setWallet] = createSignal<MidnightWalletAdapter | null>(props.registry.active);
  const [accountLabel, setAccountLabel] = createSignal<string | null>(props.registry.accountLabel);
  const [network, setNetwork] = createSignal<string | null>(props.registry.networkId);
  const [addresses, setAddresses] = createSignal<MidnightWalletAddresses | null>(props.registry.addresses);
  const [held, setHeld] = createSignal<MidnightWalletBalances | null>(props.registry.balances);
  const [saved, setSaved] = createSignal<readonly MidnightSavedAccount[]>([]);
  const [ownOpen, setOwnOpen] = createSignal(false);

  function sync(): void {
    setStatus(props.registry.status);
    setWallet(props.registry.active);
    setAccountLabel(props.registry.accountLabel);
    setNetwork(props.registry.networkId);
    setAddresses(props.registry.addresses);
    setHeld(props.registry.balances);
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
  function name(): string {
    const label = accountLabel()?.trim();
    if (label) return label;
    return address() === "" ? (wallet()?.name ?? "Connected") : address();
  }

  function balances(): WalletBalance[] {
    const now = held();
    const cap = now === null || now.dustCap <= 0n ? undefined : dustText(now.dustCap, networkId());
    return [
      { id: "night", label: "NIGHT", value: now === null ? undefined : nightText(now.night, networkId()) },
      {
        id: "dust",
        label: "DUST",
        value: now === null ? undefined : dustText(now.dust, networkId()),
        minimumFractionDigits: 2,
        ...(cap === undefined ? {} : { cap, detail: "Pays transaction fees" }),
      },
    ];
  }

  function others(): WalletAddress[] {
    const own = addresses();
    if (own === null) return [];
    return [
      ...(own.shieldedAddress && own.shieldedAddress !== address()
        ? [{ id: "shielded", label: "Shielded", address: own.shieldedAddress }]
        : []),
      ...(own.dustAddress ? [{ id: "dust", label: "DUST", address: own.dustAddress }] : []),
    ];
  }

  function switchAccount(id: string): void {
    const active = wallet();
    const account = saved().find((one) => one.id === id);
    if (active === null || account === undefined) return;
    void props.registry.connect(active.id, props.networkId, { accountId: account.id, label: account.label });
  }

  return (
    <>
      <Show
        when={status() === "connected" ? wallet() : undefined}
        fallback={
          <WalletConnectButton pending={status() === "connecting"} onPress={() => setConnectOpen(true)}>
            {props.branding?.connectLabel}
          </WalletConnectButton>
        }
      >
        {(active: () => MidnightWalletAdapter) => (
          <AccountMenu
            account={{ id: address() || name(), name: name(), ...(address() === "" ? {} : { address: address() }) }}
            wallet={{ name: active().name, icon: walletIconOf(active(), props.branding) }}
            network={networkId()}
            expectedNetwork={props.networkId}
            balances={balances()}
            addresses={others()}
            accounts={saved().map((account) => ({
              id: account.id,
              name: account.label,
              ...(account.address ? { address: account.address } : {}),
              ...(account.subtitle === undefined ? {} : { description: account.subtitle }),
              active: account.isActive === true,
            }))}
            onSelectAccount={switchAccount}
            onRefresh={() => void props.registry.refresh()}
            onSwitchWallet={() => setConnectOpen(true)}
            onDisconnect={() => void props.registry.disconnect()}
            showBalance={props.branding?.showBalance !== false}
          />
        )}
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
