import {
  Avatar,
  AvatarImage,
  Button,
  CopyButton,
  Inline,
  Link,
  type ProviderFailure,
  type ProviderOption,
  ProviderPicker,
  QrCode,
  Stack,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal, onCleanup } from "@barqjs/core";
import { ArrowUpRight } from "@barqjs/lucide/icons/arrow-up-right";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import type {
  DetectedMidnightWallet,
  MidnightWalletKind,
  MidnightWalletRegistry,
  UniversalPairingSession,
} from "@moonproof/wallet";

import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

export interface ConnectDialogProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const KINDS: Readonly<Record<MidnightWalletKind, string>> = {
  injected: "Midnight browser extension (window.midnight)",
  loopback: "Local Moonproof Desktop bridge (127.0.0.1:6301)",
  embedded: "Built-in Moonproof WASM wallet",
  "deep-link": "Mobile / desktop deep-link wallet",
  universal: "Scan QR with Moonproof Mobile or open native app",
};

function messageOf(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error);
  return raw.replace(/^(?:[A-Za-z]*Error:\s*)+/, "").trim() || "Connection failed.";
}

/** What Midnight wallets say when they refuse, in words a reader can act on. */
function failureOf(error: unknown, provider: ProviderOption, networkId: string, fallback?: string): ProviderFailure {
  const detail = messageOf(error);
  const name = provider.name;
  const alternative = fallback !== undefined && fallback !== provider.id ? { alternative: fallback } : {};
  if (/project_id|blockfrost|api key/i.test(detail)) {
    return { title: "Blockfrost API key required", detail };
  }
  if (/reject|declin|cancel|denied/i.test(detail)) {
    return { title: "Connection cancelled", detail: `${name} cancelled the request.`, tone: "warning" };
  }
  if (/network/i.test(detail)) {
    return { title: `Wrong network in ${name}`, detail: `${detail} (expected "${networkId}")`, ...alternative };
  }
  if (/lock|unlock|password/i.test(detail)) {
    return { title: `${name} is locked`, detail: `Unlock ${name} and try again.` };
  }
  return { title: `Could not connect to ${name}`, detail, ...alternative };
}

function safeHttpUrl(raw: string | undefined): string | undefined {
  if (raw === undefined) return undefined;
  try {
    const url = new URL(raw);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The connect dialog over a `MidnightWalletRegistry`: the registry's wallets
 * as providers, a wallet's saved accounts under it, and a pairing code for a
 * wallet that pairs across devices.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedMidnightWallet[] | undefined>(undefined);
  const [pairing, setPairing] = createSignal<UniversalPairingSession | null>(null);
  const [revision, setRevision] = createSignal(0);
  let request = 0;

  createEffect(
    () => props.open,
    (open) => {
      if (!open) return;
      const mine = ++request;
      setDetected(undefined);
      setPairing(null);
      void props.registry.detect().then(
        (found) => {
          if (mine === request) setDetected(found);
        },
        () => {
          if (mine === request) setDetected([]);
        },
      );
      onCleanup(props.registry.onChange(() => setRevision((n) => n + 1)));
    },
  );

  function walletOf(id: string): DetectedMidnightWallet["wallet"] | undefined {
    return detected()?.find(({ wallet }) => wallet.id === id)?.wallet;
  }

  function providers(): ProviderOption[] | undefined {
    revision();
    const active = props.registry.active?.id;
    return detected()?.map(({ wallet, available }) => {
      const icon = props.branding?.walletIcons?.[wallet.id] ?? wallet.icon;
      const saved = wallet.listAccounts?.();
      return {
        id: wallet.id,
        name: wallet.name,
        description: props.branding?.walletDescriptions?.[wallet.id] ?? wallet.description ?? KINDS[wallet.kind],
        icon: icon === undefined ? <WalletBrandIcon id={wallet.id} /> : <img src={icon} alt="" />,
        available,
        readyLabel: wallet.kind === "injected" ? "Installed" : "Ready",
        connected: wallet.id === active,
        ...(wallet.installUrl === undefined ? {} : { installUrl: wallet.installUrl }),
        ...(saved === undefined && wallet.createAccount === undefined
          ? {}
          : {
              accounts: (saved ?? []).map((account) => ({
                id: account.id,
                name: account.label,
                ...(account.address ? { address: account.address } : {}),
                ...(account.subtitle === undefined ? {} : { description: account.subtitle }),
                active: account.isActive === true,
              })),
            }),
      };
    });
  }

  function embedded(): string | undefined {
    return detected()?.find(({ wallet, available }) => available && wallet.kind === "embedded")?.wallet.id;
  }

  async function connect(id: string, accountId?: string): Promise<void> {
    const wallet = walletOf(id);
    if (wallet?.createPairing !== undefined && pairing() === null) {
      setPairing(wallet.createPairing(props.networkId));
    }
    const label = accountId === undefined ? undefined : wallet?.listAccounts?.().find((a) => a.id === accountId)?.label;
    await props.registry.connect(id, props.networkId, { accountId, label });
    props.onConnected?.(id);
  }

  async function createAccount(id: string): Promise<void> {
    const wallet = walletOf(id);
    if (wallet?.createAccount === undefined) throw new Error(`${wallet?.name ?? id} cannot create accounts.`);
    const created = await wallet.createAccount();
    setRevision((n) => n + 1);
    await connect(id, created.id);
  }

  function failure(error: unknown, provider: ProviderOption): ProviderFailure {
    if (pairing() !== null && walletOf(provider.id)?.createPairing !== undefined) {
      return { title: `Waiting for ${provider.name}`, detail: messageOf(error), tone: "info" };
    }
    return failureOf(error, provider, props.networkId, embedded());
  }

  function heading(): string {
    if (props.branding?.title !== undefined) return props.branding.title;
    return props.branding?.appName === undefined
      ? "Connect Midnight Wallet"
      : `Connect to ${props.branding.appName}`;
  }

  function pairingView() {
    const session = pairing();
    if (session === null) return undefined;
    return (
      <Stack gap={3} align="center">
        <QrCode value={session.uri} size={184} label="Moonproof pairing code" />
        <Text as="p" size="sm" color="muted">
          Scan with Moonproof Mobile. One encrypted vault works across Desktop, Mobile, and any browser
          without an extension.
        </Text>
        <Inline gap={2} align="center">
          <Button size="sm" href={session.uri}>
            Open Moonproof
            <ArrowUpRight aria-hidden="true" />
          </Button>
          <CopyButton value={session.uri} label="Copy pairing URI" />
        </Inline>
      </Stack>
    );
  }

  return (
    <ProviderPicker
      open={props.open}
      onOpenChange={props.onOpenChange}
      heading={
        <Inline gap={2} align="center">
          <Show when={props.branding?.appIcon}>
            {(icon: () => string) => (
              <Avatar size="sm">
                <AvatarImage src={icon()} alt="" />
              </Avatar>
            )}
          </Show>
          {heading()}
        </Inline>
      }
      description={
        props.branding?.description ??
        (props.branding?.showNetwork === false
          ? "Connect a Midnight DApp Connector wallet, Moonproof Desktop, or an in-app WASM wallet."
          : `Connect a Midnight DApp Connector wallet, Moonproof Desktop, or an in-app WASM wallet on ${props.networkId}.`)
      }
      providers={providers()}
      connect={connect}
      createAccount={createAccount}
      failure={failure}
      onCancel={() => props.registry.cancelConnect()}
      detail={pairingView()}
      onBack={() => setPairing(null)}
      footer={
        <Inline gap={1.5} align="center">
          <ShieldCheck size={14} aria-hidden="true" />
          <Text as="span" size="xs" color="muted">
            {props.branding?.disclaimer ?? "Midnight DApp Connector API v4.1 (CAIP-372)"}
          </Text>
          <Show when={safeHttpUrl(props.branding?.learnMoreUrl)}>
            {(url: () => string) => <Link href={url()}>Docs</Link>}
          </Show>
        </Inline>
      }
    />
  );
}
