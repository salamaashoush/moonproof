/**
 * Real `@moonproof/node/browser` SDK integration for the Moonproof Playground:
 * - Runs the built-in **In-App Moonproof Wallet** (`ConnectedWallet`, chain sync,
 *   proving, deploys, and circuit calls) inside a dedicated Web Worker
 *   (`wallet.worker.ts`) so syncing 360k+ Midnight Preview blocks NEVER freezes
 *   the browser UI and can be cancelled instantaneously.
 * - Also supports external `window.midnight` browser extensions (Lace Midnight,
 *   Moonproof Extension) under the exact same `LiveWalletSession` interface.
 * - Includes live Proof Server health probing (`GET <url>/version`) and preset
 *   proving modes (`local-proof-server` / `remote-proof-server` / `custom`).
 */

import type { CallOutcome, ContractSurface, DeployedSummary } from "./protocol.ts";
import {
  getBlockfrostProjectId,
  type RemoteNetworkTarget,
} from "./remote.ts";

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type MoonproofBrowserSdk = Record<string, any>;

let sdkPromise: Promise<MoonproofBrowserSdk> | undefined;

/** Lazily load and initialize the real `@moonproof/node/browser` WASM SDK (used for extension mode & PreviewPane). */
export async function loadMoonproofBrowserSdk(): Promise<MoonproofBrowserSdk> {
  if (!sdkPromise) {
    sdkPromise = (async () => {
      const mod = (await import("../../../packages/wasm/dist/index.js")) as MoonproofBrowserSdk;
      if (mod.ready && typeof mod.ready.then === "function") {
        await mod.ready;
      }
      return mod;
    })();
  }
  return sdkPromise;
}

export type ProofServerMode = "local" | "remote" | "custom";

export interface ProofServerProbeResult {
  readonly url: string;
  readonly state: "checking" | "online" | "offline";
  readonly version?: string;
  readonly latencyMs?: number;
  readonly error?: string;
}

export const LOCAL_PROOF_SERVER_URL = "http://127.0.0.1:6300";

/** Probe an HTTP Midnight proof server (`GET <url>/version`) to verify reachability. */
export async function probeProofServer(
  url: string,
  signal?: AbortSignal,
): Promise<ProofServerProbeResult> {
  const clean = url.trim().replace(/\/+$/, "");
  if (!clean) {
    return { url: "", state: "offline", error: "Proof server URL is empty." };
  }
  const t0 = performance.now();
  try {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 3500);
    const onAbort = () => ctrl.abort();
    signal?.addEventListener("abort", onAbort, { once: true });
    try {
      const res = await fetch(`${clean}/version`, {
        method: "GET",
        signal: ctrl.signal,
      });
      const latencyMs = Math.max(1, Math.round(performance.now() - t0));
      if (!res.ok) {
        return {
          url: clean,
          state: "offline",
          latencyMs,
          error: `HTTP ${res.status} ${res.statusText}`,
        };
      }
      const text = (await res.text()).trim();
      return {
        url: clean,
        state: "online",
        version: text.slice(0, 48) || "ok",
        latencyMs,
      };
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
    }
  } catch (err) {
    return {
      url: clean,
      state: "offline",
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

export interface InAppWalletProfile {
  readonly id: string;
  readonly name: string;
  readonly kind: "seed" | "mnemonic";
  readonly secret: string;
  readonly isGenesis?: boolean;
  readonly createdAt: number;
}

export interface WalletTxHistoryEntry {
  readonly txHash: string;
  readonly status: string;
}

export interface LiveWalletSnapshot {
  readonly source: "in-app" | "extension";
  readonly walletId: string;
  readonly name: string;
  readonly networkId: string;
  readonly networkLabel: string;
  readonly indexerUrl: string;
  readonly proofServerUrl: string;
  readonly unshieldedAddress: string;
  readonly shieldedAddress: string;
  readonly dustAddress: string;
  readonly coinPublicKey: string;
  readonly encryptionPublicKey: string;
  readonly nightBalance: bigint;
  readonly shieldedBalances: Record<string, bigint>;
  readonly dustBalance: bigint;
  readonly dustCap: bigint;
  readonly txHistory: readonly WalletTxHistoryEntry[];
  readonly syncedAt: number;
}

export interface RemoteDeployedInstance {
  readonly networkId: string;
  readonly contractName: string;
  readonly address: string;
  readonly deployedAtBlock: number;
  readonly txHash?: string;
  readonly callCount: number;
  readonly ledger: Record<string, unknown>;
  readonly surface: ContractSurface;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  readonly handle?: any;
}

const VAULT_STORAGE_KEY = "moonproof.playground.walletVault.v1";

/** Default localdev genesis mint wallet seed (canonical Midnight dev-stack seed). */
export const LOCALDEV_GENESIS_SEED =
  "0000000000000000000000000000000000000000000000000000000000000001";

export function loadWalletVault(): InAppWalletProfile[] {
  try {
    const raw = localStorage.getItem(VAULT_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as InAppWalletProfile[];
      if (Array.isArray(parsed) && parsed.length > 0) {
        return parsed;
      }
    }
  } catch {
    // Fall back to default vault
  }
  const initial: InAppWalletProfile[] = [
    {
      id: "localdev-genesis",
      name: "Localdev Genesis",
      kind: "seed",
      secret: LOCALDEV_GENESIS_SEED,
      isGenesis: true,
      createdAt: Date.now(),
    },
  ];
  saveWalletVault(initial);
  return initial;
}

export function saveWalletVault(profiles: readonly InAppWalletProfile[]): void {
  try {
    localStorage.setItem(VAULT_STORAGE_KEY, JSON.stringify(profiles));
  } catch {
    // Ignore storage quota errors
  }
}

export function randomSeedHex(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function withProjectId(url: string, target: RemoteNetworkTarget): string {
  if (!target.requiresProjectId) return url;
  const pid = getBlockfrostProjectId(target.networkId);
  if (!pid) return url;
  try {
    const u = new URL(url);
    if (!u.searchParams.has("project_id")) {
      u.searchParams.set("project_id", pid);
    }
    return u.toString();
  } catch {
    return url;
  }
}

function parseBigIntMap(raw: unknown): Record<string, bigint> {
  const out: Record<string, bigint> = {};
  if (!raw) return out;
  const entries =
    raw instanceof Map
      ? Array.from(raw.entries())
      : typeof raw === "object"
        ? Object.entries(raw as Record<string, unknown>)
        : [];
  for (const [k, v] of entries) {
    try {
      out[String(k)] = typeof v === "bigint" ? v : BigInt(String(v ?? "0"));
    } catch {
      out[String(k)] = 0n;
    }
  }
  return out;
}

/** Recursively convert BigInt / Uint8Array values from `@moonproof/node` to JSON-friendly values. */
export function normalizeSdkValue(value: unknown): unknown {
  if (typeof value === "bigint") {
    return value <= BigInt(Number.MAX_SAFE_INTEGER) && value >= BigInt(Number.MIN_SAFE_INTEGER)
      ? Number(value)
      : value.toString();
  }
  if (value instanceof Uint8Array) {
    return "0x" + Array.from(value, (b) => b.toString(16).padStart(2, "0")).join("");
  }
  if (value instanceof Map) {
    const obj: Record<string, unknown> = {};
    for (const [k, v] of value.entries()) {
      obj[String(normalizeSdkValue(k))] = normalizeSdkValue(v);
    }
    return obj;
  }
  if (value instanceof Set) {
    return Array.from(value, (v) => normalizeSdkValue(v));
  }
  if (Array.isArray(value)) {
    return value.map((v) => normalizeSdkValue(v));
  }
  if (value && typeof value === "object") {
    const obj: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      obj[k] = normalizeSdkValue(v);
    }
    return obj;
  }
  return value;
}

/** Tiny RPC client over the dedicated `wallet.worker.ts` Web Worker. */
class WalletWorkerClient {
  private readonly worker: Worker;
  private nextId = 1;
  private disposed = false;
  private readonly pending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: Error) => void }
  >();

  constructor() {
    this.worker = new Worker(new URL("../worker/wallet.worker.ts", import.meta.url), {
      type: "module",
    });
    this.worker.onmessage = (
      ev: MessageEvent<{ id: number; ok: boolean; result?: unknown; error?: string }>,
    ) => {
      const { id, ok, result, error } = ev.data;
      const entry = this.pending.get(id);
      if (!entry) return;
      this.pending.delete(id);
      if (ok) entry.resolve(result);
      else entry.reject(new Error(error ?? "Wallet worker RPC failed"));
    };
    this.worker.onerror = (ev) => {
      const err = new Error(ev.message || "Wallet worker crashed");
      for (const [, p] of this.pending) p.reject(err);
      this.pending.clear();
    };
  }

  call<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    if (this.disposed) {
      return Promise.reject(new Error("Wallet sync cancelled."));
    }
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker.postMessage({ id, method, params });
    });
  }

  terminate(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const [, p] of this.pending) {
      p.reject(new Error("Wallet connection cancelled."));
    }
    this.pending.clear();
    this.worker.terminate();
  }
}

/** Active in-flight in-app wallet worker (allows instant cancellation while syncing!). */
let activeConnectingWorker: WalletWorkerClient | undefined;

export function cancelPendingWalletConnect(): void {
  if (activeConnectingWorker) {
    activeConnectingWorker.terminate();
    activeConnectingWorker = undefined;
  }
}

/**
 * Live Midnight wallet + `@moonproof/node/browser` network chain session.
 * - In-App Moonproof Wallet runs inside `wallet.worker.ts` (zero UI blocking!).
 * - External browser extensions (`window.midnight`) run directly on `window`.
 */
export class LiveWalletSession {
  readonly source: "in-app" | "extension";
  readonly walletId: string;
  readonly name: string;
  readonly target: RemoteNetworkTarget;
  readonly proofServerUrl: string;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  readonly walletHandle: any;
  readonly sdk: MoonproofBrowserSdk;

  private readonly workerClient?: WalletWorkerClient;
  private cachedSnapshot?: LiveWalletSnapshot;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private chainPromise?: Promise<any>;

  private constructor(params: {
    source: "in-app" | "extension";
    walletId: string;
    name: string;
    target: RemoteNetworkTarget;
    proofServerUrl: string;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    walletHandle: any;
    sdk: MoonproofBrowserSdk;
    workerClient?: WalletWorkerClient;
    initialSnapshot?: LiveWalletSnapshot;
  }) {
    this.source = params.source;
    this.walletId = params.walletId;
    this.name = params.name;
    this.target = params.target;
    this.proofServerUrl = params.proofServerUrl;
    this.walletHandle = params.walletHandle;
    this.sdk = params.sdk;
    this.workerClient = params.workerClient;
    this.cachedSnapshot = params.initialSnapshot;
  }

  /**
   * Open the built-in In-App Moonproof Wallet inside a dedicated Web Worker
   * so syncing 360k+ Midnight Preview blocks NEVER freezes the main UI thread!
   */
  static async openInApp(
    profile: InAppWalletProfile,
    target: RemoteNetworkTarget,
    proofServerUrlOverride?: string,
  ): Promise<LiveWalletSession> {
    cancelPendingWalletConnect();
    const client = new WalletWorkerClient();
    activeConnectingWorker = client;

    const proofServerUrl =
      proofServerUrlOverride?.trim() ||
      target.proofServerUrl ||
      LOCAL_PROOF_SERVER_URL;
    const projectId = target.requiresProjectId ? getBlockfrostProjectId(target.networkId) : "";

    try {
      const snap = await client.call<LiveWalletSnapshot>("openInApp", {
        profile,
        target,
        projectId,
        proofServerUrl,
        origin: globalThis.location.origin,
      });

      if (activeConnectingWorker === client) {
        activeConnectingWorker = undefined;
      }

      // Main-thread BrowserWalletConnector proxy delegating balance/submit to the worker
      // so PreviewPane user dApps (`connect(wallet)`) also stay completely non-blocking!
      const sdk = await loadMoonproofBrowserSdk();
      const workerConnector = {
        getConfiguration: async () => ({
          indexerUri: withProjectId(target.indexerUrl, target),
          indexerWsUri: withProjectId(target.indexerUrl, target).replace(/^http/, "ws"),
          proverServerUri: proofServerUrl,
          substrateNodeUri: withProjectId(target.nodeWsUrl, target),
          networkId: target.networkId,
        }),
        getShieldedAddresses: async () => ({
          shieldedAddress: snap.shieldedAddress,
          shieldedCoinPublicKey: snap.coinPublicKey,
          shieldedEncryptionPublicKey: snap.encryptionPublicKey,
        }),
        getUnshieldedAddress: async () => ({ unshieldedAddress: snap.unshieldedAddress }),
        getDustAddress: async () => ({ dustAddress: snap.dustAddress }),
        getUnshieldedBalances: async () => {
          const latest = await client.call<LiveWalletSnapshot>("snapshot");
          return { ["0".repeat(64)]: latest.nightBalance };
        },
        getShieldedBalances: async () => {
          const latest = await client.call<LiveWalletSnapshot>("snapshot");
          return latest.shieldedBalances;
        },
        getDustBalance: async () => {
          const latest = await client.call<LiveWalletSnapshot>("snapshot");
          return { balance: latest.dustBalance, cap: latest.dustCap };
        },
        balanceUnsealedTransaction: async (txHex: string, options?: { payFees?: boolean } | boolean) => {
          const payFees = typeof options === "boolean" ? options : (options?.payFees ?? true);
          const tx = await client.call<string>("balanceUnsealedTransaction", { txHex, payFees });
          return { tx };
        },
        submitTransaction: async (txHex: string) => {
          await client.call("submitTransaction", { txHex });
        },
      };

      return new LiveWalletSession({
        source: "in-app",
        walletId: profile.id,
        name: profile.name,
        target,
        proofServerUrl,
        walletHandle: workerConnector,
        sdk,
        workerClient: client,
        initialSnapshot: snap,
      });
    } catch (err) {
      if (activeConnectingWorker === client) {
        activeConnectingWorker = undefined;
      }
      client.terminate();
      throw err;
    }
  }

  /** Connect an external `window.midnight[key]` browser extension (Lace Midnight, etc.). */
  static async openExtension(
    key: string,
    target: RemoteNetworkTarget,
    proofServerUrlOverride?: string,
  ): Promise<LiveWalletSession> {
    const sdk = await loadMoonproofBrowserSdk();
    const win = globalThis as unknown as {
      midnight?: Record<
        string,
        {
          name?: string;
          connect: (networkId: string) => Promise<Record<string, unknown>>;
        }
      >;
    };
    const provider = win.midnight?.[key];
    if (!provider || typeof provider.connect !== "function") {
      throw new Error(`Midnight wallet extension "${key}" not found on window.midnight.`);
    }
    const api = await provider.connect(target.networkId);
    let cfgProver: string | undefined;
    if (typeof api.getConfiguration === "function") {
      const cfg = (await (api.getConfiguration as () => Promise<Record<string, unknown>>)().catch(
        () => ({}),
      )) as Record<string, unknown>;
      if (typeof cfg.proverServerUri === "string" && cfg.proverServerUri) {
        cfgProver = cfg.proverServerUri;
      }
    }
    const proofServerUrl =
      proofServerUrlOverride?.trim() ||
      cfgProver ||
      target.proofServerUrl ||
      LOCAL_PROOF_SERVER_URL;

    return new LiveWalletSession({
      source: "extension",
      walletId: `ext:${key}`,
      name: provider.name ?? key,
      target,
      proofServerUrl,
      walletHandle: api,
      sdk,
    });
  }

  /** Fold latest chain blocks from the Indexer (non-blocking inside Web Worker for in-app wallet). */
  async sync(): Promise<LiveWalletSnapshot> {
    if (this.workerClient) {
      const snap = await this.workerClient.call<LiveWalletSnapshot>("sync");
      this.cachedSnapshot = snap;
      return snap;
    }
    return this.snapshot();
  }

  /** Read live addresses, NIGHT/shielded/DUST balances, and tx history. */
  async snapshot(): Promise<LiveWalletSnapshot> {
    if (this.workerClient) {
      const snap = await this.workerClient.call<LiveWalletSnapshot>("snapshot");
      this.cachedSnapshot = snap;
      return snap;
    }

    const rawUnshielded = await this.walletHandle.getUnshieldedAddress();
    const unshieldedAddress =
      typeof rawUnshielded === "string"
        ? rawUnshielded
        : String(rawUnshielded?.unshieldedAddress ?? "");

    const shielded = (await this.walletHandle.getShieldedAddresses()) ?? {};
    let dustAddress = "";
    if (typeof this.walletHandle.getDustAddress === "function") {
      const rawDust = await this.walletHandle.getDustAddress();
      dustAddress = typeof rawDust === "string" ? rawDust : String(rawDust?.dustAddress ?? "");
    }

    const unshieldedMap = parseBigIntMap(
      typeof this.walletHandle.getUnshieldedBalances === "function"
        ? await this.walletHandle.getUnshieldedBalances().catch(() => ({}))
        : {},
    );
    const shieldedBalances = parseBigIntMap(
      typeof this.walletHandle.getShieldedBalances === "function"
        ? await this.walletHandle.getShieldedBalances().catch(() => ({}))
        : {},
    );
    const dustRaw =
      typeof this.walletHandle.getDustBalance === "function"
        ? await this.walletHandle.getDustBalance().catch(() => ({ balance: 0n, cap: 0n }))
        : { balance: 0n, cap: 0n };

    const nightKey = "0".repeat(64);
    const nightBalance = unshieldedMap[nightKey] ?? unshieldedMap.native ?? 0n;
    const dustBalance =
      typeof dustRaw.balance === "bigint" ? dustRaw.balance : BigInt(String(dustRaw.balance ?? "0"));
    const dustCap =
      typeof dustRaw.cap === "bigint" ? dustRaw.cap : BigInt(String(dustRaw.cap ?? "0"));

    const txHistory: WalletTxHistoryEntry[] = [];
    if (typeof this.walletHandle.getTxHistory === "function") {
      const rawHistory = (await this.walletHandle.getTxHistory(0, 20).catch(() => [])) as Array<{
        txHash?: string;
        txStatus?: { status?: string };
      }>;
      for (const entry of rawHistory ?? []) {
        txHistory.push({
          txHash: String(entry.txHash ?? ""),
          status: String(entry.txStatus?.status ?? "unknown"),
        });
      }
    }

    const snap: LiveWalletSnapshot = {
      source: this.source,
      walletId: this.walletId,
      name: this.name,
      networkId: this.target.networkId,
      networkLabel: this.target.label,
      indexerUrl: this.target.indexerUrl,
      proofServerUrl: this.proofServerUrl,
      unshieldedAddress,
      shieldedAddress: String(shielded.shieldedAddress ?? ""),
      dustAddress,
      coinPublicKey: String(shielded.shieldedCoinPublicKey ?? ""),
      encryptionPublicKey: String(shielded.shieldedEncryptionPublicKey ?? ""),
      nightBalance,
      shieldedBalances,
      dustBalance,
      dustCap,
      txHistory,
      syncedAt: Date.now(),
    };
    this.cachedSnapshot = snap;
    return snap;
  }

  /** Send a REAL unshielded or shielded NIGHT transfer on-chain (non-blocking in worker!). */
  async sendTransfer(params: {
    kind: "unshielded" | "shielded";
    recipient: string;
    amount: bigint;
  }): Promise<string> {
    if (this.workerClient) {
      const res = await this.workerClient.call<{ txPrefix: string; snapshot: LiveWalletSnapshot }>(
        "sendTransfer",
        {
          kind: params.kind,
          recipient: params.recipient,
          amount: params.amount.toString(),
        },
      );
      this.cachedSnapshot = res.snapshot;
      return res.txPrefix;
    }

    const tokenType = "0".repeat(64);
    const desired = [
      {
        kind: params.kind,
        type: tokenType,
        value: params.amount,
        recipient: params.recipient.trim(),
      },
    ];
    const res = (await this.walletHandle.makeTransfer(desired, { payFees: true })) as
      | string
      | { tx: string };
    const txHex = typeof res === "string" ? res : res.tx;
    await this.walletHandle.submitTransaction(txHex);
    return txHex.slice(0, 64);
  }

  /** Connect a real `@moonproof/node/browser` `Chain` (for extension wallets or PreviewPane). */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async getChain(): Promise<any> {
    if (!this.chainPromise) {
      const indexerUrl = withProjectId(this.target.indexerUrl, this.target);
      this.chainPromise = this.sdk.connect(this.walletHandle, {
        indexerUrl,
        proofServerUrl: this.proofServerUrl,
        networkId: this.target.networkId,
        zkConfigUrl: (name: string) =>
          new URL(`${import.meta.env.BASE_URL}contracts/${name}`, globalThis.location.href).href,
        accountName: this.name,
        privateState: "localStorage",
      });
    }
    return this.chainPromise;
  }

  /** Deploy a real Midnight contract onto the active remote network (off main thread for in-app!). */
  async deployContract(
    surface: ContractSurface,
    options: {
      args?: readonly unknown[];
      privateState?: unknown;
      witnesses?: Record<string, unknown>;
    } = {},
  ): Promise<RemoteDeployedInstance> {
    if (this.workerClient) {
      const res = await this.workerClient.call<{
        address: string;
        ledger: Record<string, unknown>;
        snapshot: LiveWalletSnapshot;
      }>("deployContract", {
        surface,
        args: options.args ?? [],
        privateState: options.privateState ?? null,
        witnesses: options.witnesses ?? {},
      });
      this.cachedSnapshot = res.snapshot;
      return {
        networkId: this.target.networkId,
        contractName: surface.name,
        address: res.address,
        deployedAtBlock: 0,
        callCount: 0,
        ledger: res.ledger,
        surface,
      };
    }

    const chain = await this.getChain();
    const artifact = await this.sdk.load(`${import.meta.env.BASE_URL}contracts/${surface.name}`, surface.name);
    const deployOpts: Record<string, unknown> = {};
    if (options.args && options.args.length > 0) {
      deployOpts.args = options.args.length === 1 ? options.args[0] : [...options.args];
    }
    if (options.privateState !== undefined && options.privateState !== null) {
      deployOpts.privateState = options.privateState;
    }
    if (options.witnesses && Object.keys(options.witnesses).length > 0) {
      const wrapped: Record<string, (ps: unknown) => { observed: unknown; next: unknown }> = {};
      for (const [k, v] of Object.entries(options.witnesses)) {
        wrapped[k] = typeof v === "function"
          ? (v as (ps: unknown) => { observed: unknown; next: unknown })
          : (ps: unknown) => ({ observed: v, next: ps });
      }
      deployOpts.witnesses = wrapped;
    }

    const contract = await chain.deploy(artifact, deployOpts);
    const rawState = await contract.state().catch(() => ({}));
    const ledger = (normalizeSdkValue(rawState) as Record<string, unknown>) ?? {};

    return {
      networkId: this.target.networkId,
      contractName: surface.name,
      address: String(contract.address),
      deployedAtBlock: 0,
      callCount: 0,
      ledger,
      surface,
      handle: contract,
    };
  }

  /** Join an existing deployed contract on the live network by its hex address. */
  async joinContract(
    surface: ContractSurface,
    address: string,
    options: {
      privateState?: unknown;
      witnesses?: Record<string, unknown>;
    } = {},
  ): Promise<RemoteDeployedInstance> {
    if (this.workerClient) {
      const res = await this.workerClient.call<{
        address: string;
        ledger: Record<string, unknown>;
      }>("joinContract", {
        surface,
        address,
        privateState: options.privateState ?? null,
        witnesses: options.witnesses ?? {},
      });
      return {
        networkId: this.target.networkId,
        contractName: surface.name,
        address: res.address,
        deployedAtBlock: 0,
        callCount: 0,
        ledger: res.ledger,
        surface,
      };
    }

    const chain = await this.getChain();
    const artifact = await this.sdk.load(`${import.meta.env.BASE_URL}contracts/${surface.name}`, surface.name);
    const cleanAddr = address.trim().replace(/^0x/i, "");
    const joinOpts: Record<string, unknown> = {};
    if (options.privateState !== undefined && options.privateState !== null) {
      joinOpts.privateState = options.privateState;
    }
    if (options.witnesses && Object.keys(options.witnesses).length > 0) {
      const wrapped: Record<string, (ps: unknown) => { observed: unknown; next: unknown }> = {};
      for (const [k, v] of Object.entries(options.witnesses)) {
        wrapped[k] = typeof v === "function"
          ? (v as (ps: unknown) => { observed: unknown; next: unknown })
          : (ps: unknown) => ({ observed: v, next: ps });
      }
      joinOpts.witnesses = wrapped;
    }
    const contract = await chain.join(artifact, cleanAddr, joinOpts);
    const rawState = await contract.state().catch(() => ({}));
    const ledger = (normalizeSdkValue(rawState) as Record<string, unknown>) ?? {};
    return {
      networkId: this.target.networkId,
      contractName: surface.name,
      address: String(contract.address),
      deployedAtBlock: 0,
      callCount: 0,
      ledger,
      surface,
      handle: contract,
    };
  }

  /** Invoke a real proven circuit call on-chain (off main thread for in-app wallet!). */
  async callCircuit(
    inst: RemoteDeployedInstance,
    circuitName: string,
    args: readonly unknown[],
  ): Promise<{ outcome: CallOutcome; updated: RemoteDeployedInstance }> {
    if (this.workerClient) {
      const res = await this.workerClient.call<{
        outcome: CallOutcome;
        ledger: Record<string, unknown>;
        callCount: number;
        snapshot?: LiveWalletSnapshot;
      }>("callCircuit", {
        address: inst.address,
        circuitName,
        args,
      });
      if (res.snapshot) this.cachedSnapshot = res.snapshot;
      return {
        outcome: res.outcome,
        updated: {
          ...inst,
          ledger: res.ledger,
          callCount: res.callCount,
        },
      };
    }

    const t0 = performance.now();
    const ledgerBefore = inst.ledger;
    try {
      const txFn = inst.handle?.tx?.[circuitName];
      if (typeof txFn !== "function") {
        throw new Error(`Circuit "${circuitName}" not found on ${inst.contractName}`);
      }
      const receipt = await txFn(...args);
      const rawAfter = await inst.handle.state().catch(() => ({}));
      const ledgerAfter = (normalizeSdkValue(rawAfter) as Record<string, unknown>) ?? {};
      const durationMs = Math.max(1, Math.round(performance.now() - t0));

      const blockHeight = Number(receipt.blockHeight ?? 0);
      const txHash = receipt.txHash ? String(receipt.txHash) : undefined;
      const traceLines = [
        `[REMOTE ${this.target.label}] ${inst.contractName}.${circuitName}()`,
        `  Contract: 0x${inst.address}`,
        `  Sender:   ${this.name} (${this.source})`,
        ...(txHash ? [`  Tx Hash:  ${txHash}`] : []),
        ...(blockHeight ? [`  Block:    #${blockHeight}`] : []),
        `  Prover:   ${this.proofServerUrl}`,
        `  Duration: ${durationMs}ms`,
        `  Result:   ${JSON.stringify(normalizeSdkValue(receipt.result ?? null))}`,
      ];

      const outcome: CallOutcome = {
        ok: true,
        simulated: false,
        contractName: inst.contractName,
        address: inst.address,
        circuit: circuitName,
        sender: this.name,
        result: normalizeSdkValue(receipt.result),
        ledgerBefore,
        ledgerAfter,
        privateStateAfter: null,
        traceText: traceLines.join("\n"),
        traceEvents: [
          {
            index: 0,
            kind: "call",
            text: `${inst.contractName}.${circuitName}() → ${
              txHash ? `tx ${txHash.slice(0, 16)}… · block #${blockHeight}` : `block #${blockHeight}`
            }`,
          },
        ],
        dynamicLeaks: [],
        coverage: {
          circuitsHit: 1,
          circuitsTotal: inst.surface.circuits.length,
          branchesHit: 0,
          branchesTotal: 0,
          assertsPassed: 0,
          assertsReverted: 0,
          assertsTotal: 0,
          ledgerOpsHit: 0,
          ledgerOpsTotal: 0,
          emitsHit: 0,
          emitsTotal: 0,
          lcov: "",
        },
        blockHeight,
        blockTimeSecs: Math.floor(Date.now() / 1000),
        durationMs,
      };

      const updated: RemoteDeployedInstance = {
        ...inst,
        callCount: inst.callCount + 1,
        ledger: ledgerAfter,
      };
      return { outcome, updated };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      const durationMs = Math.max(1, Math.round(performance.now() - t0));
      const outcome: CallOutcome = {
        ok: false,
        simulated: false,
        contractName: inst.contractName,
        address: inst.address,
        circuit: circuitName,
        sender: this.name,
        error: msg,
        ledgerBefore,
        ledgerAfter: ledgerBefore,
        privateStateAfter: null,
        traceText: `[REMOTE ${this.target.label}] ${inst.contractName}.${circuitName}() FAILED\n  ${msg}`,
        traceEvents: [
          {
            index: 0,
            kind: "revert",
            text: `${inst.contractName}.${circuitName}() failed: ${msg}`,
          },
        ],
        dynamicLeaks: [],
        coverage: {
          circuitsHit: 0,
          circuitsTotal: inst.surface.circuits.length,
          branchesHit: 0,
          branchesTotal: 0,
          assertsPassed: 0,
          assertsReverted: 0,
          assertsTotal: 0,
          ledgerOpsHit: 0,
          ledgerOpsTotal: 0,
          emitsHit: 0,
          emitsTotal: 0,
          lcov: "",
        },
        blockHeight: 0,
        blockTimeSecs: Math.floor(Date.now() / 1000),
        durationMs,
      };
      return { outcome, updated: inst };
    }
  }

  /** Clean up worker / WASM handle immediately (cancels any active sync!). */
  dispose(): void {
    if (this.workerClient) {
      this.workerClient.terminate();
    }
  }
}

/** Format raw Midnight NIGHT base units (1 NIGHT = 10^6 STARs) into a clean human string. */
export function formatNightAmount(stars: bigint): string {
  const whole = Number(stars) / 1_000_000;
  if (!Number.isFinite(whole)) return stars.toLocaleString();
  if (whole >= 1_000_000_000) return `${(whole / 1_000_000_000).toFixed(2)}B`;
  if (whole >= 1_000_000) return `${(whole / 1_000_000).toFixed(2)}M`;
  if (whole >= 1_000) return `${(whole / 1_000).toFixed(2)}K`;
  if (whole === 0) return "0";
  return whole.toLocaleString(undefined, { maximumFractionDigits: 4 });
}

/** Format raw Midnight DUST base units (1 DUST = 10^15 SPECKs) into a clean human string. */
export function formatDustAmount(specks: bigint): string {
  const milliDust = specks / 1_000_000_000_000n;
  const whole = Number(milliDust) / 1_000;
  if (!Number.isFinite(whole)) return specks.toLocaleString();
  if (whole >= 1_000_000_000) return `${(whole / 1_000_000_000).toFixed(2)}B`;
  if (whole >= 1_000_000) return `${(whole / 1_000_000).toFixed(2)}M`;
  if (whole >= 1_000) return `${(whole / 1_000).toFixed(2)}K`;
  if (whole === 0 && specks > 0n) return "<0.001";
  if (whole === 0) return "0";
  return whole.toLocaleString(undefined, { maximumFractionDigits: 3 });
}

/** Convert a RemoteDeployedInstance to DeployedSummary for unified UI rendering. */
export function remoteInstanceToSummary(inst: RemoteDeployedInstance): DeployedSummary {
  return {
    address: inst.address,
    contractName: inst.contractName,
    deployer: "wallet",
    deployedAtBlock: inst.deployedAtBlock,
    deployedAtSecs: Math.floor(Date.now() / 1000),
    callCount: inst.callCount,
    ledger: inst.ledger,
    surface: inst.surface,
  };
}
