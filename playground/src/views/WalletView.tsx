import {
  AccountAvatar,
  AccountCard,
  ActionMenu,
  Button,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  FormDialog,
  FormattedNumber,
  HashDisplay,
  IconButton,
  InlineAlert,
  Text,
  setServerErrors,
  toast,
  useArcForm,
} from "@barqjs/arc";
import { place } from "@barqjs/arc/style";
import { Pane, PaneRow, PaneSection } from "@barqjs/arc-workbench";
import { For, Show, createSignal } from "@barqjs/core";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Droplets } from "@barqjs/lucide/icons/droplets";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Plug } from "@barqjs/lucide/icons/plug";
import { Plus } from "@barqjs/lucide/icons/plus";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Send } from "@barqjs/lucide/icons/send";
import { Unlink } from "@barqjs/lucide/icons/unlink";
import { dustText, nightText } from "@moonproof/wallet";

import {
  type DevWalletKey,
  type LiveWalletSnapshot,
} from "../compact/live-sdk.ts";
import type { DevAccount } from "../compact/protocol.ts";
import type { DiscoveredMidnightWallet, NetworkTarget } from "../compact/remote.ts";

export interface WalletViewProps {
  readonly target: NetworkTarget;
  readonly accounts: readonly DevAccount[];
  readonly activeAccount: string;
  readonly vault: readonly DevWalletKey[];
  readonly liveWallet: LiveWalletSnapshot | undefined;
  readonly walletBusy: boolean;
  readonly discoveredWallets: readonly DiscoveredMidnightWallet[];
  readonly onCancelWalletSync: () => void;
  readonly onSelectAccount: (name: string) => void;
  readonly onFaucet: (name: string) => Promise<void>;
  readonly onTransfer: (from: string, to: string, amount: number) => Promise<void>;
  readonly onCreateAccount: (name: string, mnemonic?: string) => Promise<void>;
  readonly onGenerateMnemonic: () => Promise<string>;
  readonly onConnectDevWallet: (profile: DevWalletKey) => Promise<void>;
  readonly onCreateDevWalletKey: (
    name: string,
    kind: "seed" | "mnemonic",
    secret?: string,
    autoConnect?: boolean,
  ) => Promise<void>;
  readonly onDeleteDevWalletKey: (id: string) => void;
  readonly onSyncLiveWallet: () => Promise<void>;
  readonly onSendLiveTransfer: (
    kind: "unshielded" | "shielded",
    recipient: string,
    amount: bigint,
  ) => Promise<void>;
  readonly onConnectExtensionWallet: (key: string) => Promise<void>;
  readonly onDisconnectLiveWallet: () => void;
}

function failureOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function keyFacts(items: readonly { id: string; term: string; value: string }[]): DescriptionItem[] {
  return items
    .filter((item) => item.value !== "")
    .map((item) => ({
      id: item.id,
      term: item.term,
      details: <HashDisplay value={item.value} chars={10} copyable={false} />,
      action: <CopyButton value={item.value} label={`Copy the ${item.term.toLowerCase()}`} />,
    }));
}

/**
 * The Midnight Wallet view: the simulator's accounts, or on a Midnight
 * network the wallet connected to it, the dev wallet's keys and the browser's
 * extensions. Transfers and new accounts are forms that say why they failed.
 */
export function WalletView(props: WalletViewProps) {
  const local = () => props.target.kind === "local";
  const active = () => props.accounts.find((a) => a.name === props.activeAccount);
  const [sending, setSending] = createSignal(false);
  const [creating, setCreating] = createSignal(false);

  const sendForm = useArcForm(() => ({
    defaultValues: { to: "", kind: "unshielded", amount: "" },
    onSubmit: async ({ value, formApi }) => {
      const amount = value.amount.trim().replaceAll(",", "");
      if (!/^\d+$/.test(amount) || BigInt(amount) <= 0n) {
        setServerErrors(formApi, { fields: { amount: "Write a whole number above 0." } });
        return;
      }
      if (value.to.trim() === "") {
        setServerErrors(formApi, { fields: { to: "Choose who receives it." } });
        return;
      }
      try {
        if (local()) await props.onTransfer(props.activeAccount, value.to, Number(amount));
        else {
          await props.onSendLiveTransfer(
            value.kind === "shielded" ? "shielded" : "unshielded",
            value.to.trim(),
            BigInt(amount),
          );
        }
        setSending(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, { form: failureOf(error) });
      }
    },
  }));

  const createForm = useArcForm(() => ({
    defaultValues: { name: "", kind: "mnemonic", secret: "" },
    onSubmit: async ({ value, formApi }) => {
      const name = value.name.trim();
      const secret = value.secret.trim() === "" ? undefined : value.secret.trim();
      try {
        if (local()) {
          if (name === "") {
            setServerErrors(formApi, { fields: { name: "Name the account." } });
            return;
          }
          await props.onCreateAccount(name, secret);
        } else {
          await props.onCreateDevWalletKey(
            name === "" ? `Wallet ${String(props.vault.length + 1)}` : name,
            value.kind === "seed" ? "seed" : "mnemonic",
            secret,
            true,
          );
        }
        setCreating(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, { form: failureOf(error) });
      }
    },
  }));

  function openSend(): void {
    sendForm.reset();
    sendForm.setFieldValue(
      "to",
      local() ? (props.accounts.find((a) => a.name !== props.activeAccount)?.name ?? "") : "",
    );
    setSending(true);
  }

  function liveCard(wallet: LiveWalletSnapshot) {
    const faucet = () => (props.target.kind === "remote" ? props.target.faucetUrl : undefined);
    return (
      <AccountCard
        variant="strip"
        name={wallet.name}
        address={wallet.unshieldedAddress}
        copyLabel="Copy the unshielded address"
        status={wallet.source === "dev-wallet" ? "Dev wallet" : "Browser extension"}
        balance={nightText(wallet.nightBalance)}
        unit="NIGHT"
        detail={
          <>
            <FormattedNumber value={dustText(wallet.dustBalance)} />
            {` DUST on ${props.target.label}`}
          </>
        }
        actions={
          <>
            <Button size="xs" variant="ghost" onPress={openSend}>
              <Send aria-hidden="true" />
              Send
            </Button>
            <Button
              size="xs"
              variant="ghost"
              isPending={props.walletBusy}
              onPress={() => void props.onSyncLiveWallet()}
            >
              <RefreshCw aria-hidden="true" />
              Sync
            </Button>
            <Show when={faucet()}>
              {(url) => (
                <Button size="xs" variant="ghost" href={url()} target="_blank" rel="noopener noreferrer">
                  <ExternalLink aria-hidden="true" />
                  Fund
                </Button>
              )}
            </Show>
            <Button size="xs" variant="ghost" onPress={props.onDisconnectLiveWallet}>
              <Unlink aria-hidden="true" />
              Disconnect
            </Button>
          </>
        }
      />
    );
  }

  function noWallet() {
    return (
      <div class={place.padded}>
        <Show
          when={props.walletBusy}
          fallback={
            <InlineAlert tone="info" title={`No wallet on ${props.target.label}`}>
              Open one of the dev wallet's keys below, which syncs in a worker, or connect a browser extension.
            </InlineAlert>
          }
        >
          <InlineAlert
            tone="info"
            title="Syncing the wallet"
            actions={
              <Button size="xs" variant="outline" onPress={props.onCancelWalletSync}>
                Cancel
              </Button>
            }
          >
            {`Folding ${props.target.label}'s state in a worker, so the playground stays responsive.`}
          </InlineAlert>
        </Show>
      </div>
    );
  }

  return (
    <>
      <Pane
        title="Wallet"
        actions={
          <IconButton
            label={local() ? "New simulator account" : "New dev wallet key"}
            size="xs"
            variant="ghost"
            onPress={() => {
              createForm.reset();
              setCreating(true);
            }}
          >
            <Plus />
          </IconButton>
        }
        sticky={
          <Show
            when={local()}
            fallback={
              <Show when={props.liveWallet} fallback={noWallet()}>
                {(wallet) => liveCard(wallet())}
              </Show>
            }
          >
            <Show when={active()}>
              {(account) => (
                <AccountCard
                  variant="strip"
                  name={account().name}
                  address={account().unshieldedAddress}
                  copyLabel="Copy the unshielded address"
                  status="Simulator account"
                  balance={String(account().nightBalance)}
                  unit="NIGHT"
                  detail={
                    <>
                      <FormattedNumber value={account().dustBalance} />
                      {" DUST"}
                    </>
                  }
                  actions={
                    <>
                      <Button size="xs" variant="ghost" isDisabled={props.accounts.length < 2} onPress={openSend}>
                        <Send aria-hidden="true" />
                        Send
                      </Button>
                      <Button size="xs" variant="ghost" onPress={() => void props.onFaucet(account().name)}>
                        <Droplets aria-hidden="true" />
                        Fund
                      </Button>
                    </>
                  }
                />
              )}
            </Show>
          </Show>
        }
      >
        <Show
          when={local()}
          fallback={
            <>
              <PaneSection title="Dev wallet keys" count={props.vault.length}>
                <For each={props.vault}>
                  {(profile) => {
                    const connected = () =>
                      props.liveWallet?.source === "dev-wallet" && props.liveWallet.walletId === profile.id;
                    return (
                      <PaneRow
                        icon={<AccountAvatar seed={profile.id} size="sm" />}
                        title={profile.name}
                        secondary={
                          profile.isGenesis === true
                            ? "Genesis seed of the local harness"
                            : profile.kind === "mnemonic"
                              ? "Recovery phrase"
                              : "HD seed"
                        }
                        active={connected()}
                        meta={connected() ? "Connected" : undefined}
                        actions={
                          <>
                            <Show when={!connected()}>
                              <Button
                                size="xs"
                                variant="ghost"
                                isDisabled={props.walletBusy}
                                onPress={() => void props.onConnectDevWallet(profile)}
                              >
                                <Plug aria-hidden="true" />
                                Connect
                              </Button>
                            </Show>
                            <ActionMenu
                              label={`More for ${profile.name}`}
                              size="xs"
                              actions={[
                                {
                                  id: "copy",
                                  label: profile.kind === "mnemonic" ? "Copy the recovery phrase" : "Copy the seed",
                                  onAction: () => {
                                    void navigator.clipboard?.writeText(profile.secret);
                                    toast.success(`Copied the secret of ${profile.name}`);
                                  },
                                },
                                ...(profile.isGenesis === true
                                  ? []
                                  : [
                                      {
                                        id: "remove",
                                        label: "Remove",
                                        tone: "danger" as const,
                                        confirm: {
                                          title: `Remove ${profile.name}?`,
                                          description:
                                            "Its secret leaves this browser. Copy it first to keep the wallet.",
                                        },
                                        onAction: () => props.onDeleteDevWalletKey(profile.id),
                                      },
                                    ]),
                              ]}
                            />
                          </>
                        }
                      />
                    );
                  }}
                </For>
              </PaneSection>
              <PaneSection title="Browser extensions" count={props.discoveredWallets.length}>
                <Show
                  when={props.discoveredWallets.length > 0}
                  fallback={
                    <Text size="xs" color="muted" class={place.padded}>
                      No wallet on window.midnight. Install Lace or the Moonproof extension to sign outside the playground.
                    </Text>
                  }
                >
                  <For each={props.discoveredWallets}>
                    {(wallet) => (
                      <PaneRow
                        icon={<AccountAvatar seed={wallet.rdns} size="sm" />}
                        title={wallet.name}
                        secondary={`${wallet.rdns}, connector ${wallet.apiVersion}`}
                        actions={
                          <Button
                            size="xs"
                            variant="ghost"
                            isDisabled={props.walletBusy}
                            onPress={() => void props.onConnectExtensionWallet(wallet.key)}
                          >
                            <Plug aria-hidden="true" />
                            Connect
                          </Button>
                        }
                      />
                    )}
                  </For>
                </Show>
              </PaneSection>
              <Show when={(props.liveWallet?.txHistory.length ?? 0) > 0}>
                <PaneSection title="History" count={props.liveWallet?.txHistory.length ?? 0}>
                  <For each={(props.liveWallet?.txHistory ?? []).slice(0, 8)}>
                    {(tx) => (
                      <PaneRow
                        title={<HashDisplay value={tx.txHash} chars={10} />}
                        meta={tx.status}
                      />
                    )}
                  </For>
                </PaneSection>
              </Show>
              <Show when={props.liveWallet}>
                {(wallet) => (
                  <PaneSection title="Keys" bodyPadding="padded" defaultOpen={false}>
                    <DescriptionList
                      aria-label="Addresses"
                      layout="stacked"
                      density="compact"
                      items={keyFacts([
                        { id: "shielded", term: "Shielded address", value: wallet().shieldedAddress },
                        { id: "dust", term: "DUST address", value: wallet().dustAddress },
                      ])}
                    />
                  </PaneSection>
                )}
              </Show>
            </>
          }
        >
          <PaneSection title="Accounts" count={props.accounts.length}>
            <For each={props.accounts}>
              {(account) => (
                <PaneRow
                  density="single"
                  icon={<AccountAvatar seed={account.unshieldedAddress} size="sm" />}
                  title={account.name}
                  titleText={`${account.name}: ${account.nightBalance.toLocaleString()} NIGHT, ${account.dustBalance.toLocaleString()} DUST`}
                  meta={
                    <>
                      <FormattedNumber
                        value={account.nightBalance}
                        options={{ notation: "compact", maximumFractionDigits: 2 }}
                      />
                      {" NIGHT"}
                    </>
                  }
                  active={account.name === props.activeAccount}
                  onPress={() => props.onSelectAccount(account.name)}
                  actions={
                    <>
                      <IconButton label={`Fund ${account.name}`} size="xs" onPress={() => void props.onFaucet(account.name)}>
                        <Droplets />
                      </IconButton>
                      <IconButton
                        label={`Copy the address of ${account.name}`}
                        size="xs"
                        onPress={() => {
                          void navigator.clipboard?.writeText(account.unshieldedAddress);
                          toast.success(`Copied the address of ${account.name}`);
                        }}
                      >
                        <Copy />
                      </IconButton>
                    </>
                  }
                />
              )}
            </For>
          </PaneSection>
          <Show when={active()}>
            {(account) => (
              <PaneSection title="Keys" bodyPadding="padded" defaultOpen={false}>
                <DescriptionList
                  aria-label={`Keys of ${account().name}`}
                  layout="stacked"
                  density="compact"
                  items={keyFacts([
                    { id: "shielded", term: "Shielded address", value: account().shieldedAddress },
                    { id: "coin", term: "Coin public key", value: account().coinPublicKey },
                    { id: "encryption", term: "Encryption public key", value: account().encryptionPublicKey },
                  ])}
                />
              </PaneSection>
            )}
          </Show>

        </Show>
      </Pane>

      <FormDialog
        form={sendForm}
        heading={local() ? `Send NIGHT from ${props.activeAccount}` : `Send from ${props.liveWallet?.name ?? "the wallet"}`}
        description={
          local()
            ? "A transfer between simulator accounts, in the next block."
            : `Proved, balanced with DUST and submitted to ${props.target.label}.`
        }
        submitLabel="Send"
        open={sending()}
        onOpenChange={setSending}
      >
        <sendForm.FormError />
        <Show when={!local()}>
          <sendForm.AppField name="kind">
            {(field) => (
              <field.SegmentedField
                label="Kind"
                items={[
                  { value: "unshielded", label: "Unshielded" },
                  { value: "shielded", label: "Shielded" },
                ]}
              />
            )}
          </sendForm.AppField>
        </Show>
        <sendForm.AppField name="to">
          {(field) =>
            local() ? (
              <field.SelectField
                label="To"
                options={props.accounts
                  .filter((a) => a.name !== props.activeAccount)
                  .map((a) => ({ value: a.name, label: a.name }))}
              />
            ) : (
              <field.TextField label="To" placeholder="mn_addr_…" spellCheck={false} />
            )
          }
        </sendForm.AppField>
        <sendForm.AppField name="amount">
          {(field) => (
            <field.TextField
              label={local() ? "NIGHT" : "Amount in base units"}
              inputMode="numeric"
              spellCheck={false}
            />
          )}
        </sendForm.AppField>
      </FormDialog>

      <FormDialog
        form={createForm}
        heading={local() ? "New simulator account" : "New dev wallet key"}
        description={
          local()
            ? "An HD account at m/44'/2400'/0', from a recovery phrase or a new one."
            : `Kept in this browser, and connected to ${props.target.label} once saved.`
        }
        submitLabel={local() ? "Create" : "Save and connect"}
        open={creating()}
        onOpenChange={setCreating}
      >
        <createForm.FormError />
        <createForm.AppField name="name">
          {(field) => <field.TextField label="Name" placeholder={local() ? "treasury" : "Preview dev"} />}
        </createForm.AppField>
        <Show when={!local()}>
          <createForm.AppField name="kind">
            {(field) => (
              <field.SegmentedField
                label="From"
                items={[
                  { value: "mnemonic", label: "Recovery phrase" },
                  { value: "seed", label: "Hex seed" },
                ]}
              />
            )}
          </createForm.AppField>
        </Show>
        <createForm.AppField name="secret">
          {(field) => (
            <field.TextareaField
              label={createForm.state.values.kind === "seed" && !local() ? "Seed" : "Recovery phrase"}
              description="Left empty, a new one is made."
              rows={3}
              spellCheck={false}
            />
          )}
        </createForm.AppField>
        <Show when={local() || createForm.state.values.kind === "mnemonic"}>
          <Button
            size="xs"
            variant="outline"
            onPress={() =>
              void props.onGenerateMnemonic().then((phrase) => createForm.setFieldValue("secret", phrase))
            }
          >
            <KeyRound aria-hidden="true" />
            Generate a recovery phrase
          </Button>
        </Show>
      </FormDialog>
    </>
  );
}
