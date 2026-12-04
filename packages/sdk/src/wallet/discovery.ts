/**
 * Standard Midnight DApp Connector discovery (`@midnight-ntwrk/dapp-connector-api`
 * v4.x / CAIP-372 `window.midnight` + EIP-6963-style `midnight:announceProvider`
 * / `midnight:requestProvider` events) and built-in Midnight ecosystem adapters.
 */

import { InjectedTransport, type InjectedInitialAPI } from "./transports/injected.js";
import { LoopbackTransport } from "./transports/loopback.js";
import type { WalletMethodName, WalletProviderOptions, WalletTransport } from "./types.js";

/** Dispatched by dApps to request dynamic Midnight wallet providers. */
export const MIDNIGHT_REQUEST_PROVIDER_EVENT = "midnight:requestProvider";

/** Dispatched by Midnight wallets to announce an `InitialAPI` dynamically. */
export const MIDNIGHT_ANNOUNCE_PROVIDER_EVENT = "midnight:announceProvider";

/** Standard read-only methods batched via `hintUsage()` on connect so wallets show 1 prompt. */
export const DEFAULT_READ_HINTS: readonly WalletMethodName[] = [
  "getUnshieldedAddress",
  "getShieldedAddresses",
  "getDustAddress",
  "getUnshieldedBalances",
  "getShieldedBalances",
  "getDustBalance",
];

export type MidnightWalletKind = "injected" | "loopback" | "embedded" | "deep-link" | "universal";

export interface UniversalPairingSession {
  readonly sessionId: string;
  readonly publicKeyHex: string;
  readonly relayUrl: string;
  readonly networkId: string;
  readonly origin: string;
  /** `moonproof://pair?v=1&...` deep link & scannable QR payload. */
  readonly uri: string;
}

function randomHex(bytes: number): string {
  const buf = new Uint8Array(bytes);
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(buf);
  } else {
    for (let i = 0; i < bytes; i++) buf[i] = Math.floor(Math.random() * 256);
  }
  return Array.from(buf, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Creates an ephemeral Moonproof Universal Pairing URI (`moonproof://pair?...`)
 * for cross-device QR scanning (Desktop browser -> Moonproof Mobile) and mobile
 * deep-link handoff (iOS Safari / Android Chrome -> Moonproof Mobile).
 */
export function createUniversalPairingSession(opts: {
  readonly networkId: string;
  readonly origin?: string;
  readonly relayUrl?: string;
}): UniversalPairingSession {
  const sessionId = randomHex(16);
  const publicKeyHex = randomHex(32);
  const relayUrl = opts.relayUrl ?? "wss://relay.moonproof.dev/v1";
  const origin =
    opts.origin ??
    (typeof globalThis.location?.origin === "string" && globalThis.location.origin !== "null"
      ? globalThis.location.origin
      : "https://moonproof.dev");

  const params = new URLSearchParams({
    v: "1",
    session: sessionId,
    pk: publicKeyHex,
    relay: relayUrl,
    network: opts.networkId,
    origin,
  });

  return {
    sessionId,
    publicKeyHex,
    relayUrl,
    networkId: opts.networkId,
    origin,
    uri: `moonproof://pair?${params.toString()}`,
  };
}

export interface MidnightProviderDetail {
  readonly key: string;
  readonly provider: InjectedInitialAPI;
}

export interface MidnightSavedAccount {
  readonly id: string;
  readonly label: string;
  readonly address?: string;
  readonly subtitle?: string;
  readonly isActive?: boolean;
}

/**
 * Headless wallet adapter contract consumed by `MidnightWalletRegistry`,
 * `@moonproof/wallet-ui`, and `@moonproof/react`.
 */
export interface MidnightWalletAdapter {
  readonly id: string;
  readonly name: string;
  readonly kind: MidnightWalletKind;
  readonly rdns?: string;
  readonly icon?: string;
  readonly apiVersion?: string;
  readonly description?: string;
  readonly installUrl?: string;
  /** Underlying `window.midnight[key]` property when backed by an injected wallet. */
  readonly providerKey?: string;
  /** Returns true when this wallet is installed/reachable in the current environment. */
  detect(): Promise<boolean>;
  /** Connects and returns a standard `WalletTransport` (`WalletConnectedAPI`). */
  connect(
    networkId: string,
    options?: { readonly accountId?: string },
  ): Promise<WalletTransport>;
  /** Optional cooperative cancellation while `connect()` is syncing in background. */
  cancelConnect?(): void;
  /** Optional teardown called on disconnect. */
  disconnect?(): Promise<void>;
  /** Optional saved accounts (e.g. for built-in in-app / playground wallets). */
  listAccounts?(): readonly MidnightSavedAccount[];
  /** Optional 1-click wallet creation directly from the connect modal. */
  createAccount?(label?: string): Promise<MidnightSavedAccount>;
  /** Optional label for the currently active account (e.g. `"Localdev Genesis"`). */
  activeAccountLabel?(): string | null;
  /** Optional pairing session generator for QR / mobile deep-link handoff in ConnectDialog. */
  createPairing?(networkId: string): UniversalPairingSession;
}

export interface DetectedMidnightWallet {
  readonly wallet: MidnightWalletAdapter;
  readonly available: boolean;
}

function getTargetWindow(target?: Window): Window | undefined {
  if (target) return target;
  return typeof globalThis.window !== "undefined" ? globalThis.window : undefined;
}

function getMidnightMap(win?: Window): Record<string, InjectedInitialAPI> {
  const g = (win ?? globalThis) as unknown as {
    midnight?: Record<string, InjectedInitialAPI>;
  };
  if (!g.midnight || typeof g.midnight !== "object") return {};
  return g.midnight;
}

/**
 * Registers an `@midnight-ntwrk/dapp-connector-api` `InitialAPI` on
 * `window.midnight[key]` (CAIP-372) and announces it via
 * `midnight:announceProvider` / `midnight:requestProvider`.
 */
export function announceMidnightProvider(
  key: string,
  provider: InjectedInitialAPI,
  options: { readonly targetWindow?: Window; readonly installGlobal?: boolean } = {},
): () => void {
  const win = getTargetWindow(options.targetWindow);
  if (!win) return () => {};

  if (options.installGlobal ?? true) {
    const host = win as unknown as { midnight?: Record<string, InjectedInitialAPI> };
    host.midnight = host.midnight ?? {};
    host.midnight[key] = provider;
  }

  const detail: MidnightProviderDetail = Object.freeze({ key, provider });
  const announce = (): void => {
    win.dispatchEvent(
      new CustomEvent<MidnightProviderDetail>(MIDNIGHT_ANNOUNCE_PROVIDER_EVENT, {
        detail,
      }),
    );
  };

  win.addEventListener(MIDNIGHT_REQUEST_PROVIDER_EVENT, announce);
  announce();

  return () => {
    win.removeEventListener(MIDNIGHT_REQUEST_PROVIDER_EVENT, announce);
    if (options.installGlobal ?? true) {
      const host = win as unknown as { midnight?: Record<string, InjectedInitialAPI> };
      if (host.midnight && host.midnight[key] === provider) {
        delete host.midnight[key];
      }
    }
  };
}

/**
 * Discovers all CAIP-372 `window.midnight` wallets immediately AND listens for
 * dynamically announced providers (`midnight:announceProvider`).
 */
export function discoverMidnightProviders(
  onProvider: (detail: MidnightProviderDetail) => void,
  targetWindow?: Window,
): () => void {
  const win = getTargetWindow(targetWindow);
  if (!win) return () => {};

  const seen = new Set<string>();
  const emit = (key: string, provider: InjectedInitialAPI | undefined): void => {
    if (!provider || typeof provider !== "object" || typeof provider.connect !== "function") {
      return;
    }
    if (seen.has(key)) return;
    seen.add(key);
    onProvider({ key, provider });
  };

  for (const [key, provider] of Object.entries(getMidnightMap(win))) {
    emit(key, provider);
  }

  const onAnnounce = (event: Event): void => {
    const custom = event as CustomEvent<MidnightProviderDetail | undefined>;
    if (custom.detail?.key && custom.detail?.provider) {
      emit(custom.detail.key, custom.detail.provider);
    }
  };

  win.addEventListener(MIDNIGHT_ANNOUNCE_PROVIDER_EVENT, onAnnounce);
  win.dispatchEvent(new Event(MIDNIGHT_REQUEST_PROVIDER_EVENT));

  return () => {
    win.removeEventListener(MIDNIGHT_ANNOUNCE_PROVIDER_EVENT, onAnnounce);
  };
}

function prettyNameForKey(key: string, provider?: InjectedInitialAPI): string {
  if (provider?.name && provider.name.trim()) return provider.name.trim();
  if (key === "mnLace" || key === "lace-mn" || /lace/i.test(key)) return "Lace Midnight";
  if (key === "moonproof") return "Moonproof Extension";
  if (/1am/i.test(key)) return "1AM Wallet";
  if (/gero/i.test(key)) return "GeroWallet";
  if (/eternl/i.test(key)) return "Eternl";
  if (/nufi/i.test(key)) return "NuFi";
  if (/ctrl/i.test(key)) return "Ctrl Wallet";
  return key;
}

/**
 * Wraps any `window.midnight[key]` `InitialAPI` as a `MidnightWalletAdapter`.
 */
export function injectedWalletAdapter(
  key: string,
  provider?: InjectedInitialAPI,
  options: {
    readonly id?: string;
    readonly name?: string;
    readonly description?: string;
    readonly installUrl?: string;
    readonly targetWindow?: Window;
  } = {},
): MidnightWalletAdapter {
  const id = options.id ?? key;
  const getLiveProvider = (): InjectedInitialAPI | undefined => {
    const map = getMidnightMap(getTargetWindow(options.targetWindow));
    return map[key] ?? provider;
  };

  return {
    id,
    name: options.name ?? prettyNameForKey(key, provider),
    kind: "injected",
    rdns: provider?.rdns,
    icon: (provider as { icon?: string } | undefined)?.icon,
    apiVersion: provider?.apiVersion ?? "4.x",
    description: options.description ?? "Midnight browser extension (window.midnight)",
    installUrl: options.installUrl,
    providerKey: key,
    async detect(): Promise<boolean> {
      const p = getLiveProvider();
      return Boolean(p && typeof p.connect === "function");
    },
    async connect(networkId: string): Promise<WalletTransport> {
      const transport = await InjectedTransport.open({
        networkId,
        injectedKey: key,
      });
      await transport.hintUsage([...DEFAULT_READ_HINTS]).catch(() => {});
      return transport;
    },
  };
}

interface KnownExtensionSpec {
  readonly id: string;
  readonly name: string;
  readonly rdns: string;
  readonly keys: readonly string[];
  readonly pattern: RegExp;
  readonly description: string;
  readonly installUrl: string;
}

function createKnownExtensionAdapter(
  spec: KnownExtensionSpec,
  targetWindow?: Window,
): MidnightWalletAdapter {
  const resolveKey = (): string | undefined => {
    const map = getMidnightMap(getTargetWindow(targetWindow));
    for (const candidate of spec.keys) {
      if (typeof map[candidate]?.connect === "function") return candidate;
    }
    for (const [k, v] of Object.entries(map)) {
      if (
        typeof v?.connect === "function" &&
        k !== "moonproof-playground" &&
        v.rdns !== "com.moonproof.playground" &&
        (spec.pattern.test(k) ||
          spec.pattern.test(v.name ?? "") ||
          spec.pattern.test(v.rdns ?? ""))
      ) {
        return k;
      }
    }
    return undefined;
  };

  return {
    id: spec.id,
    name: spec.name,
    kind: "injected",
    rdns: spec.rdns,
    apiVersion: "4.x",
    description: spec.description,
    installUrl: spec.installUrl,
    providerKey: spec.keys[0],
    async detect(): Promise<boolean> {
      return resolveKey() !== undefined;
    },
    async connect(networkId: string): Promise<WalletTransport> {
      const key = resolveKey();
      if (!key) {
        throw new Error(`${spec.name} extension is not installed or enabled in this browser.`);
      }
      const transport = await InjectedTransport.open({ networkId, injectedKey: key });
      await transport.hintUsage([...DEFAULT_READ_HINTS]).catch(() => {});
      return transport;
    },
  };
}

/** **Moonproof Chrome Extension** (`window.midnight.moonproof`) — zero-key browser companion to Moonproof Desktop. */
export function moonproofExtensionAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "moonproof",
      name: "Moonproof Extension",
      rdns: "com.moonproof.wallet",
      keys: ["moonproof"],
      pattern: /com\.moonproof\.wallet|^moonproof$/i,
      description: "Zero-key browser companion for Moonproof Desktop",
      installUrl: "https://github.com/salamaashoush/moonproof/tree/main/packages/extension",
    },
    targetWindow,
  );
}

/**
 * **Moonproof Mobile / Universal QR** — works on any browser without an
 * extension via `moonproof://pair` QR scan (Desktop -> Mobile) or native app
 * deep-link handoff (iOS Safari / Android Chrome -> Moonproof Mobile).
 */
export function moonproofUniversalAdapter(opts: {
  readonly relayUrl?: string;
  readonly origin?: string;
} = {}): MidnightWalletAdapter {
  return {
    id: "moonproof-mobile",
    name: "Moonproof Mobile / QR",
    kind: "universal",
    rdns: "com.moonproof.wallet.mobile",
    apiVersion: "4.1.0",
    description: "Scan QR with Moonproof iOS/Android or open native app",
    installUrl: "https://github.com/salamaashoush/moonproof/releases",
    async detect(): Promise<boolean> {
      return true;
    },
    createPairing(networkId: string): UniversalPairingSession {
      return createUniversalPairingSession({
        networkId,
        relayUrl: opts.relayUrl,
        origin: opts.origin,
      });
    },
    async connect(networkId: string): Promise<WalletTransport> {
      // Auto-upgrade if Desktop loopback or Browser Extension is already active locally.
      if (InjectedTransport.hasProvider("moonproof")) {
        const t = await InjectedTransport.open({ networkId, injectedKey: "moonproof" });
        await t.hintUsage([...DEFAULT_READ_HINTS]).catch(() => {});
        return t;
      }
      const desk = await LoopbackTransport.probeStatus();
      if (desk && !desk.locked) {
        const t = new LoopbackTransport({ networkId });
        await t.connect(networkId);
        await t.hintUsage([...DEFAULT_READ_HINTS]).catch(() => {});
        return t;
      }
      throw new Error(
        "Scan the Moonproof QR code with Moonproof Mobile or open Moonproof Desktop to complete pairing.",
      );
    },
  };
}

/** **Lace Midnight** (`window.midnight.mnLace` / `io.lace.midnight`). */
export function laceWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "mnLace",
      name: "Lace Midnight",
      rdns: "io.lace.midnight",
      keys: ["mnLace", "lace-mn", "lace"],
      pattern: /lace/i,
      description: "Official Midnight browser extension wallet by IOG",
      installUrl: "https://www.lace.io/",
    },
    targetWindow,
  );
}

/** **1AM Wallet** (`io.1am.wallet`) — Midnight ecosystem browser wallet. */
export function oneAmWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "1am",
      name: "1AM Wallet",
      rdns: "io.1am.wallet",
      keys: ["1am", "oneam", "mn1am"],
      pattern: /\b1am\b|oneam/i,
      description: "Midnight privacy wallet & dApp connector",
      installUrl: "https://1am.io/",
    },
    targetWindow,
  );
}

/** **GeroWallet** (`io.gerowallet`) — Midnight + DUST generation dashboard wallet. */
export function geroWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "gero",
      name: "GeroWallet",
      rdns: "io.gerowallet",
      keys: ["gero", "gerowallet", "mnGero"],
      pattern: /gero/i,
      description: "Midnight & DUST generation dashboard wallet",
      installUrl: "https://gerowallet.io/",
    },
    targetWindow,
  );
}

/** **Eternl** (`io.eternl`) — multi-account & hardware wallet (Ledger/Trezor). */
export function eternlWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "eternl",
      name: "Eternl",
      rdns: "io.eternl",
      keys: ["eternl", "mnEternl"],
      pattern: /eternl/i,
      description: "Advanced UTxO & Ledger/Trezor hardware wallet",
      installUrl: "https://eternl.io/",
    },
    targetWindow,
  );
}

/** **NuFi** (`fi.nu`) — multi-chain web extension wallet. */
export function nufiWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "nufi",
      name: "NuFi",
      rdns: "fi.nu",
      keys: ["nufi", "mnNufi"],
      pattern: /nufi|fi\.nu/i,
      description: "Multi-chain self-custody wallet",
      installUrl: "https://nu.fi/",
    },
    targetWindow,
  );
}

/** **Ctrl Wallet** (`xyz.ctrl`) — multi-chain Midnight & Web3 wallet. */
export function ctrlWalletAdapter(targetWindow?: Window): MidnightWalletAdapter {
  return createKnownExtensionAdapter(
    {
      id: "ctrl",
      name: "Ctrl Wallet",
      rdns: "xyz.ctrl",
      keys: ["ctrl", "xdefi", "mnCtrl"],
      pattern: /\bctrl\b|xyz\.ctrl/i,
      description: "Multi-chain self-custody browser wallet",
      installUrl: "https://ctrl.xyz/",
    },
    targetWindow,
  );
}

/**
 * Built-in adapter for **Moonproof Desktop** loopback bridge (`127.0.0.1:6301`).
 * Automatically batches read permissions via `hintUsage()` so users approve once.
 */
export function loopbackWalletAdapter(
  opts: Omit<WalletProviderOptions, "forceTransport"> = {},
): MidnightWalletAdapter {
  let inflightDetect: Promise<boolean> | null = null;
  return {
    id: "moonproof-desktop",
    name: "Moonproof Desktop",
    kind: "loopback",
    rdns: "com.moonproof.wallet.desktop",
    apiVersion: "4.1.0",
    description: "Native desktop vault + local Rust ZK prover (127.0.0.1:6301)",
    installUrl: "https://github.com/salamaashoush/moonproof/releases",
    async detect(): Promise<boolean> {
      if (inflightDetect !== null) return inflightDetect;
      inflightDetect = LoopbackTransport.probeStatus(opts)
        .then((status) => status !== null)
        .catch(() => false)
        .finally(() => {
          inflightDetect = null;
        });
      return inflightDetect;
    },
    async connect(networkId: string): Promise<WalletTransport> {
      const status = await LoopbackTransport.probeStatus(opts);
      if (!status) {
        throw new Error(
          "Moonproof Desktop is not running on 127.0.0.1:6301. Launch Moonproof Wallet first.",
        );
      }
      if (status.locked) {
        throw new Error("Moonproof Desktop is locked. Unlock your wallet in the desktop app and try again.");
      }
      const transport = new LoopbackTransport({ ...opts, networkId });
      await transport.connect(networkId);
      // Batch all read-only permissions into a single approval prompt.
      await transport.hintUsage([...DEFAULT_READ_HINTS]).catch(() => {});
      return transport;
    },
  };
}

/** Full curated list of built-in Midnight ecosystem wallet adapters. */
export function builtinMidnightWallets(targetWindow?: Window): readonly MidnightWalletAdapter[] {
  return [
    moonproofExtensionAdapter(targetWindow),
    loopbackWalletAdapter(),
    moonproofUniversalAdapter(),
    laceWalletAdapter(targetWindow),
    oneAmWalletAdapter(targetWindow),
    geroWalletAdapter(targetWindow),
    eternlWalletAdapter(targetWindow),
    nufiWalletAdapter(targetWindow),
    ctrlWalletAdapter(targetWindow),
  ];
}
