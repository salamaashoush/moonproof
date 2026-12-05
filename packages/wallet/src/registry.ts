/**
 * Headless `MidnightWalletRegistry` — discovers `window.midnight` CAIP-372
 * extensions, Moonproof Desktop loopback, and embedded/in-app wallets; manages
 * connection lifecycle, addresses, NIGHT/DUST/shielded balances, persistence,
 * and reactive subscriptions for `@moonproof/wallet-ui` and `@moonproof/react`.
 */

import {
  builtinMidnightWallets,
  discoverMidnightProviders,
  injectedWalletAdapter,
  type DetectedMidnightWallet,
  type MidnightWalletAdapter,
} from "./discovery.js";
import type { ConnectedConfiguration, TokenType, WalletTransport } from "./types.js";

const NIGHT_TOKEN_TYPE = "0".repeat(64);
const DEFAULT_STORAGE_KEY = "moonproof:wallet:v1";
const DEFAULT_LOOPBACK_PROBE_CACHE_MS = 15_000;

export interface DetectMidnightWalletsOptions {
  /** Bypass the short-lived loopback probe cache and force a fresh probe. */
  readonly force?: boolean;
}

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface MidnightWalletAddresses {
  readonly unshieldedAddress: string;
  readonly shieldedAddress: string;
  readonly dustAddress: string;
  readonly shieldedCoinPublicKey: string;
  readonly shieldedEncryptionPublicKey: string;
}

export interface MidnightWalletBalances {
  /** Native NIGHT balance (raw STARs on live networks, units on simulator). */
  readonly night: bigint;
  /** Available DUST balance (raw SPECKs on live networks, units on simulator). */
  readonly dust: bigint;
  /** Maximum DUST generation cap. */
  readonly dustCap: bigint;
  readonly shielded: Readonly<Record<TokenType, bigint>>;
  readonly unshielded: Readonly<Record<TokenType, bigint>>;
}

export type MidnightConnectionState = "disconnected" | "connecting" | "connected";

export interface MidnightWalletRegistryOptions {
  /** Storage for persisting the last connected wallet id; defaults to `localStorage`. */
  readonly storage?: StorageLike | null;
  readonly storageKey?: string;
  /** Auto-discover `window.midnight` & `midnight:announceProvider` wallets; defaults to `true`. */
  readonly discover?: boolean;
  /** Include built-in Lace Midnight & Moonproof Desktop installable adapters; defaults to `true`. */
  readonly includeBuiltins?: boolean;
  /** Window to scan for `window.midnight`; defaults to `globalThis.window`. */
  readonly targetWindow?: Window;
  /**
   * TTL in milliseconds for caching loopback (`127.0.0.1:6301/healthz`) probes across
   * `detect()` calls; defaults to `15_000` (15s). Set to `0` to disable caching.
   */
  readonly loopbackProbeCacheMs?: number;
}

function defaultStorage(): StorageLike | null {
  try {
    return typeof globalThis !== "undefined" &&
      "localStorage" in globalThis &&
      globalThis.localStorage !== null
      ? globalThis.localStorage
      : null;
  } catch {
    return null;
  }
}

function resolveNightBalance(
  unshielded: Record<TokenType, bigint>,
  shielded: Record<TokenType, bigint>,
): bigint {
  return (
    unshielded[NIGHT_TOKEN_TYPE] ??
    unshielded.NIGHT ??
    unshielded.night ??
    Object.values(unshielded)[0] ??
    shielded[NIGHT_TOKEN_TYPE] ??
    0n
  );
}

function decimalText(units: bigint, places: number): string {
  const sign = units < 0n ? "-" : "";
  const digits = (units < 0n ? -units : units).toString().padStart(places + 1, "0");
  const fraction = digits.slice(-places).replace(/0+$/, "");
  return `${sign}${digits.slice(0, -places)}${fraction === "" ? "" : `.${fraction}`}`;
}

/** STARs as NIGHT's decimal text, exactly: 1 NIGHT is 10^6 STARs. */
export function nightText(stars: bigint): string {
  return decimalText(stars, 6);
}

/** SPECKs as DUST's decimal text, exactly: 1 DUST is 10^15 SPECKs. */
export function dustText(specks: bigint): string {
  return decimalText(specks, 15);
}

/** Format raw Midnight NIGHT balance into a compact human-readable label. */
export function formatNightAmount(raw: bigint, networkId?: string | null): string {
  if (networkId === "simulator") return `${raw.toLocaleString()} NIGHT`;
  const night = Number(raw) / 1_000_000;
  if (night >= 1_000_000) return `${(night / 1_000_000).toFixed(2)}M NIGHT`;
  if (night >= 1_000) return `${(night / 1_000).toFixed(2)}K NIGHT`;
  return `${night.toLocaleString(undefined, { maximumFractionDigits: 4 })} NIGHT`;
}

/** Format raw Midnight DUST balance into a compact human-readable label. */
export function formatDustAmount(raw: bigint, networkId?: string | null): string {
  if (networkId === "simulator") return `${raw.toLocaleString()} DUST`;
  const dust = Number(raw / 1_000_000_000_000n) / 1_000;
  if (dust >= 1_000_000_000) return `${(dust / 1_000_000_000).toFixed(2)}B DUST`;
  if (dust >= 1_000_000) return `${(dust / 1_000_000).toFixed(2)}M DUST`;
  if (dust >= 1_000) return `${(dust / 1_000).toFixed(2)}K DUST`;
  return `${dust.toFixed(2)} DUST`;
}

export class MidnightWalletRegistry {
  readonly #wallets = new Map<string, MidnightWalletAdapter>();
  readonly #storage: StorageLike | null;
  readonly #storageKey: string;
  readonly #loopbackProbeCacheMs: number;
  readonly #listeners = new Set<() => void>();
  readonly #loopbackProbeCache = new Map<
    string,
    { readonly available: boolean; readonly expiresAt: number }
  >();
  #detectInflight: Promise<readonly DetectedMidnightWallet[]> | null = null;
  #active: MidnightWalletAdapter | null = null;
  #transport: WalletTransport | null = null;
  #status: MidnightConnectionState = "disconnected";
  #connectingWalletId: string | null = null;
  #connectingLabel: string | null = null;
  #networkId: string | null = null;
  #configuration: ConnectedConfiguration | null = null;
  #addresses: MidnightWalletAddresses | null = null;
  #balances: MidnightWalletBalances | null = null;
  #accountLabel: string | null = null;
  #connectEpoch = 0;
  #stopDiscovery: (() => void) | undefined;

  constructor(
    wallets: readonly MidnightWalletAdapter[] = [],
    options: MidnightWalletRegistryOptions = {},
  ) {
    this.#storage = options.storage === undefined ? defaultStorage() : options.storage;
    this.#storageKey = options.storageKey ?? DEFAULT_STORAGE_KEY;
    this.#loopbackProbeCacheMs = Math.max(
      0,
      options.loopbackProbeCacheMs ?? DEFAULT_LOOPBACK_PROBE_CACHE_MS,
    );

    for (const wallet of wallets) {
      this.#wallets.set(wallet.id, wallet);
    }

    if (options.includeBuiltins ?? true) {
      for (const builtin of builtinMidnightWallets(options.targetWindow)) {
        if (!this.#wallets.has(builtin.id)) {
          this.#wallets.set(builtin.id, builtin);
        }
      }
    }

    if (options.discover ?? true) {
      this.#stopDiscovery = discoverMidnightProviders((detail) => {
        // Avoid duplicating an adapter that already covers this key/rdns.
        const existingByKey = [...this.#wallets.values()].find(
          (w) =>
            w.id === detail.key ||
            w.providerKey === detail.key ||
            (detail.provider.rdns && w.rdns === detail.provider.rdns),
        );
        if (existingByKey) {
          this.#notify();
          return;
        }
        this.register(
          injectedWalletAdapter(detail.key, detail.provider, {
            targetWindow: options.targetWindow,
          }),
        );
      }, options.targetWindow);
    }
  }

  dispose(): void {
    this.#stopDiscovery?.();
    this.#stopDiscovery = undefined;
  }

  register(wallet: MidnightWalletAdapter): void {
    this.#wallets.set(wallet.id, wallet);
    this.#loopbackProbeCache.delete(wallet.id);
    this.#detectInflight = null;
    this.#notify();
  }

  unregister(walletId: string): void {
    const wasActive = this.#active?.id === walletId;
    if (wasActive) {
      void this.disconnect();
    }
    this.#wallets.delete(walletId);
    this.#loopbackProbeCache.delete(walletId);
    this.#detectInflight = null;
    this.#notify();
  }

  get wallets(): readonly MidnightWalletAdapter[] {
    return [...this.#wallets.values()];
  }

  get(walletId: string): MidnightWalletAdapter | undefined {
    return this.#wallets.get(walletId);
  }

  get active(): MidnightWalletAdapter | null {
    return this.#active;
  }

  get transport(): WalletTransport | null {
    return this.#transport;
  }

  get status(): MidnightConnectionState {
    return this.#status;
  }

  get connectingWalletId(): string | null {
    return this.#connectingWalletId;
  }

  get connectingLabel(): string | null {
    return this.#connectingLabel;
  }

  get networkId(): string | null {
    return this.#networkId;
  }

  get configuration(): ConnectedConfiguration | null {
    return this.#configuration;
  }

  get addresses(): MidnightWalletAddresses | null {
    return this.#addresses;
  }

  get balances(): MidnightWalletBalances | null {
    return this.#balances;
  }

  get accountLabel(): string | null {
    return this.#accountLabel ?? this.#active?.activeAccountLabel?.() ?? null;
  }

  get lastWalletId(): string | null {
    try {
      return this.#storage?.getItem(this.#storageKey) ?? null;
    } catch {
      return null;
    }
  }

  onChange(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /** Probe every registered + discovered wallet in parallel, coalescing concurrent calls and caching loopback probes. */
  async detect(
    options?: DetectMidnightWalletsOptions,
  ): Promise<readonly DetectedMidnightWallet[]> {
    const force = options?.force === true;
    if (!force && this.#detectInflight !== null) {
      return this.#detectInflight;
    }

    const run = (async (): Promise<readonly DetectedMidnightWallet[]> => {
      const entries = this.wallets;
      const now = Date.now();
      return Promise.all(
        entries.map(async (wallet) => {
          if (!force && wallet.kind === "loopback" && this.#loopbackProbeCacheMs > 0) {
            const cached = this.#loopbackProbeCache.get(wallet.id);
            if (cached !== undefined && cached.expiresAt > now) {
              return { wallet, available: cached.available };
            }
          }
          try {
            const available = await wallet.detect();
            if (wallet.kind === "loopback" && this.#loopbackProbeCacheMs > 0) {
              this.#loopbackProbeCache.set(wallet.id, {
                available,
                expiresAt: Date.now() + this.#loopbackProbeCacheMs,
              });
            }
            return { wallet, available };
          } catch {
            if (wallet.kind === "loopback" && this.#loopbackProbeCacheMs > 0) {
              this.#loopbackProbeCache.set(wallet.id, {
                available: false,
                expiresAt: Date.now() + this.#loopbackProbeCacheMs,
              });
            }
            return { wallet, available: false };
          }
        }),
      );
    })();

    if (!force) {
      this.#detectInflight = run;
    }
    try {
      return await run;
    } finally {
      if (this.#detectInflight === run) {
        this.#detectInflight = null;
      }
    }
  }

  /** Cancel an in-flight wallet connection (e.g. a long initial Midnight Preview sync). */
  cancelConnect(): void {
    if (this.#status !== "connecting") return;
    const pendingId = this.#connectingWalletId;
    const pendingWallet = pendingId ? this.#wallets.get(pendingId) : undefined;
    this.#connectEpoch++;
    this.#status = this.#active && this.#transport ? "connected" : "disconnected";
    this.#connectingWalletId = null;
    this.#connectingLabel = null;
    try {
      pendingWallet?.cancelConnect?.();
    } catch {
      // Ignore adapter cancellation errors.
    }
    this.#notify();
  }

  /** Connect to `walletId` on `networkId`, query addresses + balances, and notify listeners. */
  async connect(
    walletId: string,
    networkId: string,
    options?: { readonly accountId?: string; readonly label?: string },
  ): Promise<WalletTransport> {
    const wallet = this.#wallets.get(walletId);
    if (!wallet) {
      throw new Error(`Unknown Midnight wallet: ${walletId}`);
    }

    const epoch = ++this.#connectEpoch;
    this.#status = "connecting";
    this.#connectingWalletId = wallet.id;
    this.#connectingLabel = options?.label ?? wallet.name;
    this.#notify();

    try {
      const transport = await wallet.connect(networkId, options);
      if (epoch !== this.#connectEpoch) {
        await transport.close().catch(() => {});
        throw new Error("Wallet connection cancelled.");
      }

      const [cfg, addresses, balances] = await this.#readTransportState(transport, networkId);
      if (epoch !== this.#connectEpoch) {
        await transport.close().catch(() => {});
        throw new Error("Wallet connection cancelled.");
      }

      const prevTransport = this.#transport;
      if (prevTransport && prevTransport !== transport) {
        void prevTransport.close().catch(() => {});
      }

      this.#active = wallet;
      this.#transport = transport;
      this.#status = "connected";
      this.#connectingWalletId = null;
      this.#connectingLabel = null;
      this.#networkId = cfg.networkId || networkId;
      this.#configuration = cfg;
      this.#addresses = addresses;
      this.#balances = balances;
      this.#accountLabel = options?.label ?? wallet.activeAccountLabel?.() ?? wallet.name;
      this.#persist(wallet.id);
      this.#notify();
      return transport;
    } catch (err) {
      if (epoch === this.#connectEpoch) {
        this.#status = this.#active && this.#transport ? "connected" : "disconnected";
        this.#connectingWalletId = null;
        this.#connectingLabel = null;
        this.#notify();
      }
      throw err;
    }
  }

  /** Re-query configuration, addresses, and balances from the active wallet transport. */
  async refresh(): Promise<void> {
    if (!this.#transport || !this.#active) return;
    const targetNet = this.#networkId ?? "undeployed";
    const [cfg, addresses, balances] = await this.#readTransportState(this.#transport, targetNet);
    this.#configuration = cfg;
    this.#networkId = cfg.networkId || targetNet;
    this.#addresses = addresses;
    this.#balances = balances;
    this.#accountLabel = this.#active.activeAccountLabel?.() ?? this.#accountLabel;
    this.#notify();
  }

  /**
   * Synchronize externally managed wallet state (for example when a host shell
   * like Moonproof Playground connects/disconnects a wallet from its sidebar).
   */
  syncExternalConnection(
    state:
      | {
          readonly connected: true;
          readonly walletId: string;
          readonly transport: WalletTransport;
          readonly networkId: string;
          readonly configuration?: ConnectedConfiguration;
          readonly addresses: MidnightWalletAddresses;
          readonly balances: MidnightWalletBalances;
          readonly accountLabel?: string;
        }
      | {
          readonly connected: false;
        },
  ): void {
    if (!state.connected) {
      if (this.#status === "disconnected" && this.#active === null) return;
      this.#active = null;
      this.#transport = null;
      this.#status = "disconnected";
      this.#connectingWalletId = null;
      this.#connectingLabel = null;
      this.#networkId = null;
      this.#configuration = null;
      this.#addresses = null;
      this.#balances = null;
      this.#accountLabel = null;
      this.#notify();
      return;
    }

    const wallet = this.#wallets.get(state.walletId) ?? this.#active;
    this.#active = wallet;
    this.#transport = state.transport;
    this.#status = "connected";
    this.#connectingWalletId = null;
    this.#connectingLabel = null;
    this.#networkId = state.networkId;
    this.#configuration = state.configuration ?? {
      indexerUri: "",
      indexerWsUri: "",
      substrateNodeUri: "",
      networkId: state.networkId,
    };
    this.#addresses = state.addresses;
    this.#balances = state.balances;
    this.#accountLabel = state.accountLabel ?? wallet?.name ?? "Connected Wallet";
    this.#notify();
  }

  /** Reconnect the previously used wallet if it is registered and detected. */
  async reconnect(networkId: string): Promise<WalletTransport | null> {
    const last = this.lastWalletId;
    if (!last) return null;
    const wallet = this.#wallets.get(last);
    if (!wallet) {
      this.#persist(null);
      return null;
    }
    const available = await wallet.detect().catch(() => false);
    if (!available) return null;
    try {
      return await this.connect(last, networkId);
    } catch {
      this.#persist(null);
      return null;
    }
  }

  async disconnect(): Promise<void> {
    this.#connectEpoch++;
    const prevWallet = this.#active;
    const prevTransport = this.#transport;
    this.#active = null;
    this.#transport = null;
    this.#status = "disconnected";
    this.#connectingWalletId = null;
    this.#connectingLabel = null;
    this.#networkId = null;
    this.#configuration = null;
    this.#addresses = null;
    this.#balances = null;
    this.#accountLabel = null;
    this.#persist(null);
    this.#notify();

    if (prevWallet?.disconnect) {
      await prevWallet.disconnect().catch(() => {});
    }
    if (prevTransport) {
      await prevTransport.close().catch(() => {});
    }
  }

  async #readTransportState(
    transport: WalletTransport,
    fallbackNetworkId: string,
  ): Promise<[ConnectedConfiguration, MidnightWalletAddresses, MidnightWalletBalances]> {
    const [cfg, unshieldedAddr, shieldedAddrs, dustAddr, unshieldedBals, shieldedBals, dustBal] =
      await Promise.all([
        transport.getConfiguration().catch(() => ({
          indexerUri: "",
          indexerWsUri: "",
          substrateNodeUri: "",
          networkId: fallbackNetworkId,
        })),
        transport.getUnshieldedAddress().catch(() => ({ unshieldedAddress: "" })),
        transport.getShieldedAddresses().catch(() => ({
          shieldedAddress: "",
          shieldedCoinPublicKey: "",
          shieldedEncryptionPublicKey: "",
        })),
        transport.getDustAddress().catch(() => ({ dustAddress: "" })),
        transport.getUnshieldedBalances().catch(() => ({}) as Record<TokenType, bigint>),
        transport.getShieldedBalances().catch(() => ({}) as Record<TokenType, bigint>),
        transport.getDustBalance().catch(() => ({ cap: 0n, balance: 0n })),
      ]);

    const addresses: MidnightWalletAddresses = {
      unshieldedAddress: unshieldedAddr.unshieldedAddress,
      shieldedAddress: shieldedAddrs.shieldedAddress,
      dustAddress: dustAddr.dustAddress,
      shieldedCoinPublicKey: shieldedAddrs.shieldedCoinPublicKey,
      shieldedEncryptionPublicKey: shieldedAddrs.shieldedEncryptionPublicKey,
    };

    const balances: MidnightWalletBalances = {
      night: resolveNightBalance(unshieldedBals, shieldedBals),
      dust: dustBal.balance,
      dustCap: dustBal.cap,
      shielded: shieldedBals,
      unshielded: unshieldedBals,
    };

    return [cfg, addresses, balances];
  }

  #persist(walletId: string | null): void {
    try {
      if (walletId === null) {
        this.#storage?.removeItem(this.#storageKey);
      } else {
        this.#storage?.setItem(this.#storageKey, walletId);
      }
    } catch {
      // Ignore quota/sandboxed storage failures.
    }
  }

  #notify(): void {
    for (const listener of [...this.#listeners]) {
      try {
        listener();
      } catch {
        // Keep other listeners running.
      }
    }
  }
}
