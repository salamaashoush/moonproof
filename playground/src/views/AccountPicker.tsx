import {
  AccountAvatar,
  AccountCard,
  Badge,
  Button,
  type ContextGroup,
  ContextPicker,
  FormattedNumber,
  Inline,
} from "@barqjs/arc";
import { Show } from "@barqjs/core";
import { Droplets } from "@barqjs/lucide/icons/droplets";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Settings2 } from "@barqjs/lucide/icons/settings-2";
import { Unlink } from "@barqjs/lucide/icons/unlink";
import { Wallet } from "@barqjs/lucide/icons/wallet";

import {
  type InAppWalletProfile,
  type LiveWalletSnapshot,
  dustText,
  nightText,
} from "../compact/live-sdk.ts";
import type { DevAccount } from "../compact/protocol.ts";
import type { DiscoveredMidnightWallet, NetworkTarget } from "../compact/remote.ts";

export interface AccountChoices {
  readonly target: NetworkTarget;
  readonly accounts: readonly DevAccount[];
  readonly activeAccount: string;
  readonly vault: readonly InAppWalletProfile[];
  readonly discoveredWallets: readonly DiscoveredMidnightWallet[];
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
}

/** What a choice of the account picker or its quick pick does. */
export type AccountChoice =
  | { readonly kind: "account"; readonly name: string }
  | { readonly kind: "vault"; readonly profile: InAppWalletProfile }
  | { readonly kind: "extension"; readonly key: string };

/** The simulator's accounts, or on a Midnight network the wallets that can connect to it. */
export function accountGroups(choices: AccountChoices): ContextGroup[] {
  if (choices.target.kind === "local") {
    return [
      {
        id: "accounts",
        label: "Simulator accounts",
        options: choices.accounts.map((account) => ({
          id: `account:${account.name}`,
          label: account.name,
          icon: <AccountAvatar seed={account.unshieldedAddress} size="sm" />,
          description: `${account.dustBalance.toLocaleString()} DUST`,
          meta: <Amount value={account.nightBalance} unit="NIGHT" />,
          keywords: [account.unshieldedAddress],
        })),
      },
    ];
  }
  const busy = choices.walletBusy ? "Another wallet is syncing" : undefined;
  const groups: ContextGroup[] = [
    {
      id: "vault",
      label: "In-app wallets",
      options: choices.vault.map((profile) => ({
        id: `vault:${profile.id}`,
        label: profile.name,
        description: profile.isGenesis
          ? "Pre-funded genesis seed of the local harness"
          : profile.kind === "mnemonic"
            ? "BIP-39 recovery phrase"
            : "HD seed",
        disabled: busy,
      })),
    },
  ];
  if (choices.discoveredWallets.length > 0) {
    groups.push({
      id: "extensions",
      label: "Browser extensions",
      options: choices.discoveredWallets.map((wallet) => ({
        id: `extension:${wallet.key}`,
        label: wallet.name,
        description: `DApp connector ${wallet.apiVersion}`,
        tags: ["Extension"],
        disabled: busy,
      })),
    });
  }
  return groups;
}

/** The option id of what is chosen now. */
export function accountValue(choices: AccountChoices): string | undefined {
  if (choices.target.kind === "local") return `account:${choices.activeAccount}`;
  const live = choices.liveWallet;
  if (live === undefined) return undefined;
  return live.source === "in-app" ? `vault:${live.walletId}` : `extension:${live.walletId}`;
}

/** What an option id chooses. */
export function accountOf(id: string, choices: AccountChoices): AccountChoice | undefined {
  if (id.startsWith("account:")) return { kind: "account", name: id.slice("account:".length) };
  if (id.startsWith("extension:")) return { kind: "extension", key: id.slice("extension:".length) };
  const profile = choices.vault.find((p) => `vault:${p.id}` === id);
  return profile === undefined ? undefined : { kind: "vault", profile };
}

/** An amount shown short, as a picker's row has room for: `1.2M NIGHT`. */
function Amount(props: { readonly value: string | number; readonly unit: string }) {
  return (
    <>
      <FormattedNumber value={props.value} options={{ notation: "compact", maximumFractionDigits: 2 }} />
      {` ${props.unit}`}
    </>
  );
}

export interface AccountPickerProps extends AccountChoices {
  readonly onChoose: (choice: AccountChoice) => void;
  readonly onFund: (account: string) => void;
  readonly onSync: () => void;
  readonly onDisconnect: () => void;
  readonly onManage: () => void;
}

/** The title bar's signer: a simulator account, or a wallet connected to a Midnight network. */
export function AccountPicker(props: AccountPickerProps) {
  const local = () => props.target.kind === "local";
  const trigger = () => {
    if (local()) {
      const account = props.accounts.find((a) => a.name === props.activeAccount);
      return {
        label: props.activeAccount,
        icon:
          account === undefined ? (
            <Wallet aria-hidden="true" />
          ) : (
            <AccountAvatar seed={account.unshieldedAddress} size="sm" />
          ),
        meta: account === undefined ? undefined : <Amount value={account.nightBalance} unit="NIGHT" />,
      };
    }
    const live = props.liveWallet;
    return {
      label: live?.name ?? (props.walletBusy ? "Syncing wallet…" : "Connect a wallet"),
      icon:
        live === undefined ? (
          <Wallet aria-hidden="true" />
        ) : (
          <AccountAvatar seed={live.unshieldedAddress} size="sm" />
        ),
      meta: live === undefined ? undefined : <Amount value={nightText(live.nightBalance)} unit="NIGHT" />,
    };
  };
  const faucet = () => (props.target.kind === "remote" ? props.target.faucetUrl : undefined);
  return (
    <ContextPicker
      label={local() ? "Account" : "Wallet"}
      value={accountValue(props)}
      groups={accountGroups(props)}
      trigger={trigger()}
      onSelect={(id) => {
        const choice = accountOf(id, props);
        if (choice !== undefined) props.onChoose(choice);
      }}
      header={
        local() || props.liveWallet === undefined ? undefined : (
          <AccountCard
            name={props.liveWallet.name}
            address={props.liveWallet.unshieldedAddress}
            copyLabel="Copy the unshielded address"
            status={
              <Badge variant="outline">
                {props.liveWallet.source === "in-app" ? "In-app" : "Extension"}
              </Badge>
            }
            balance={nightText(props.liveWallet.nightBalance)}
            unit="NIGHT"
            detail={<Amount value={dustText(props.liveWallet.dustBalance)} unit="DUST" />}
          />
        )
      }
      footer={
        <Inline gap={1} wrap>
          <Show when={local()}>
            <Button size="xs" variant="ghost" onPress={() => props.onFund(props.activeAccount)}>
              <Droplets aria-hidden="true" />
              Fund 100,000 NIGHT
            </Button>
          </Show>
          <Show when={!local() && props.liveWallet !== undefined}>
            <Button size="xs" variant="ghost" onPress={props.onSync}>
              <RefreshCw aria-hidden="true" />
              Sync
            </Button>
            <Button size="xs" variant="ghost" onPress={props.onDisconnect}>
              <Unlink aria-hidden="true" />
              Disconnect
            </Button>
          </Show>
          <Show when={faucet()}>
            {(url) => (
              <Button size="xs" variant="ghost" href={url()} target="_blank" rel="noopener noreferrer">
                <ExternalLink aria-hidden="true" />
                Faucet
              </Button>
            )}
          </Show>
          <Button size="xs" variant="ghost" onPress={props.onManage}>
            <Settings2 aria-hidden="true" />
            Manage wallets
          </Button>
        </Inline>
      }
    />
  );
}
