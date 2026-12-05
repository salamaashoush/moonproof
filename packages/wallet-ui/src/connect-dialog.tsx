import {
  ConnectDialog as WalletConnectDialog,
  type ConnectFailure,
  ConnectNote,
  type WalletOption,
  type WalletPairing,
  WalletIcon,
  connectFailureKind,
  errorText,
} from "@barqjs/arc-wallet";
import { Inline } from "@barqjs/arc";
import { Show, createEffect, createSignal, onSettled } from "@barqjs/core";
import type {
  DetectedMidnightWallet,
  MidnightWalletAdapter,
  MidnightWalletKind,
  MidnightWalletRegistry,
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
  injected: "Browser extension",
  loopback: "Desktop app on this computer",
  embedded: "Built into this page",
  "deep-link": "Mobile or desktop app",
  universal: "Scan a code with your phone",
};

/** A wallet's logo for a tile: the app's override, the wallet's own, or the one drawn for its name. */
export function walletIconOf(wallet: MidnightWalletAdapter, branding: WalletUiBranding | undefined) {
  return branding?.walletIcons?.[wallet.id] ?? wallet.icon ?? <WalletBrandIcon id={wallet.id} />;
}

/** What Midnight wallets say when they refuse, as the kind of failure it is. */
function failureOf(error: unknown, networkId: string, fallback: string | undefined): ConnectFailure {
  const detail = errorText(error);
  if (/project_id|blockfrost|api key/i.test(detail)) {
    return { title: "Blockfrost API key required", detail };
  }
  const kind = connectFailureKind(error);
  if (kind === "network") {
    return { kind, detail: `${detail} This app uses ${networkId}.`, alternative: fallback };
  }
  return kind === "failed" ? { kind, alternative: fallback } : { kind };
}

/**
 * The connect dialog over a `MidnightWalletRegistry`: the registry's wallets,
 * the one connected last time first, a wallet's saved accounts under it, and
 * a code to scan for a wallet that pairs across devices.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedMidnightWallet[] | undefined>(undefined);
  const [pairing, setPairing] = createSignal<WalletPairing | undefined>(undefined);
  const [revision, setRevision] = createSignal(0);
  let request = 0;

  createEffect(
    () => props.open,
    (open, before) => {
      // Looked for as it opens, not again whenever a prop changes while it is open.
      if (!open || before === true) return;
      const mine = ++request;
      setDetected(undefined);
      setPairing(undefined);
      void props.registry.detect().then(
        (found) => {
          if (mine === request) setDetected(found);
        },
        () => {
          if (mine === request) setDetected([]);
        },
      );
    },
  );
  onSettled(() => props.registry.onChange(() => setRevision((n) => n + 1)));

  function walletOf(id: string): MidnightWalletAdapter | undefined {
    return detected()?.find(({ wallet }) => wallet.id === id)?.wallet;
  }

  function wallets(): WalletOption[] | undefined {
    revision();
    const active = props.registry.active?.id;
    const last = props.registry.lastWalletId;
    return detected()?.map(({ wallet, available }) => {
      const saved = wallet.listAccounts?.();
      return {
        id: wallet.id,
        name: wallet.name,
        description: props.branding?.walletDescriptions?.[wallet.id] ?? wallet.description ?? KINDS[wallet.kind],
        icon: walletIconOf(wallet, props.branding),
        available,
        connected: wallet.id === active,
        recent: wallet.id === last,
        ...(wallet.kind === "injected" ? { tag: "Installed" } : {}),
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
        ...(wallet.createAccount === undefined ? {} : { newAccount: true }),
      };
    });
  }

  function embedded(): string | undefined {
    return detected()?.find(({ wallet, available }) => available && wallet.kind === "embedded")?.wallet.id;
  }

  async function connect(id: string, accountId?: string): Promise<void> {
    const wallet = walletOf(id);
    if (wallet?.createPairing !== undefined && pairing() === undefined) {
      setPairing({ uri: wallet.createPairing(props.networkId).uri });
    }
    const label = accountId === undefined ? undefined : wallet?.listAccounts?.().find((a) => a.id === accountId)?.label;
    try {
      await props.registry.connect(id, props.networkId, { accountId, label });
    } finally {
      setPairing(undefined);
    }
    props.onConnected?.(id);
  }

  async function createAccount(id: string): Promise<void> {
    const wallet = walletOf(id);
    if (wallet?.createAccount === undefined) throw new Error(`${wallet?.name ?? id} cannot create accounts.`);
    const created = await wallet.createAccount();
    setRevision((n) => n + 1);
    await connect(id, created.id);
  }

  function heading(): string {
    if (props.branding?.title !== undefined) return props.branding.title;
    return props.branding?.appName === undefined ? "Connect a wallet" : `Connect to ${props.branding.appName}`;
  }

  return (
    <WalletConnectDialog
      open={props.open}
      onOpenChange={props.onOpenChange}
      heading={
        <Inline gap={2} align="center">
          <Show when={props.branding?.appIcon}>
            {(icon: () => string) => <WalletIcon name={props.branding?.appName ?? ""} icon={icon()} size="sm" />}
          </Show>
          {heading()}
        </Inline>
      }
      description={
        props.branding?.description ??
        (props.branding?.showNetwork === false
          ? "Choose a Midnight wallet to continue."
          : `Choose a Midnight wallet to continue on ${props.networkId}.`)
      }
      wallets={wallets()}
      connect={connect}
      createAccount={createAccount}
      failure={(error, wallet) => failureOf(error, props.networkId, embedded() === wallet.id ? undefined : embedded())}
      onCancel={() => props.registry.cancelConnect()}
      pairing={pairing()}
      onBack={() => setPairing(undefined)}
      footer={
        <ConnectNote href={props.branding?.learnMoreUrl}>
          {props.branding?.disclaimer ?? "Connecting shares your addresses. Nothing moves without your approval."}
        </ConnectNote>
      }
    />
  );
}
