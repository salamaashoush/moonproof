/**
 * Browser injected wallet transport — wraps any `@midnight-ntwrk/dapp-connector-api`
 * v4.x provider exposed on `globalThis.midnight` (e.g., Lace Midnight `mnLace`,
 * Moonproof Extension `moonproof`, or Playground's built-in Moonproof Wallet).
 */

import type {
  ConnectedConfiguration,
  ConnectionStatus,
  DesiredInput,
  DesiredOutput,
  HistoryEntry,
  KeyMaterialProvider,
  ProvingProvider,
  SignDataOptions,
  Signature,
  TokenType,
  WalletMethodName,
  WalletProviderOptions,
  WalletTransport,
} from "../types.js";

export interface InjectedInitialAPI {
  readonly name?: string;
  readonly rdns?: string;
  readonly apiVersion?: string;
  connect(networkId: string): Promise<Record<string, unknown>>;
}

function getInjectedProviders(): Record<string, InjectedInitialAPI> {
  const g = globalThis as unknown as { midnight?: Record<string, InjectedInitialAPI> };
  if (!g.midnight || typeof g.midnight !== "object") return {};
  return g.midnight;
}

function toBigIntMap(raw: unknown): Record<TokenType, bigint> {
  if (!raw || typeof raw !== "object") return {};
  const out: Record<TokenType, bigint> = {};
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    out[k] = typeof v === "bigint" ? v : BigInt(String(v ?? "0"));
  }
  return out;
}

export class InjectedTransport implements WalletTransport {
  readonly name = "injected" as const;
  readonly providerKey: string;
  #closed = false;

  private constructor(
    providerKey: string,
    private readonly api: Record<string, unknown>,
    private readonly networkId: string,
  ) {
    this.providerKey = providerKey;
  }

  /** Detect available `window.midnight` providers in browser environments. */
  static discover(): Array<{ key: string; name: string; apiVersion: string }> {
    const out: Array<{ key: string; name: string; apiVersion: string }> = [];
    for (const [key, provider] of Object.entries(getInjectedProviders())) {
      if (provider && typeof provider === "object" && typeof provider.connect === "function") {
        out.push({
          key,
          name: provider.name ?? key,
          apiVersion: provider.apiVersion ?? "4.x",
        });
      }
    }
    return out;
  }

  static hasProvider(preferredKey?: string): boolean {
    const providers = getInjectedProviders();
    if (preferredKey) {
      return typeof providers[preferredKey]?.connect === "function";
    }
    return InjectedTransport.discover().length > 0;
  }

  static async open(opts: WalletProviderOptions = {}): Promise<InjectedTransport> {
    const providers = getInjectedProviders();
    const discovered = InjectedTransport.discover();
    const preferred = opts.injectedKey;
    const key =
      (preferred && typeof providers[preferred]?.connect === "function" ? preferred : undefined) ??
      (typeof providers.moonproof?.connect === "function" ? "moonproof" : undefined) ??
      (typeof providers.mnLace?.connect === "function" ? "mnLace" : undefined) ??
      discovered[0]?.key;

    if (!key || !providers[key]) {
      throw new Error(
        "No injected Midnight wallet detected on window.midnight (e.g. Moonproof Wallet or Lace Midnight).",
      );
    }

    const networkId = opts.networkId ?? "undeployed";
    const api = await providers[key]!.connect(networkId);
    return new InjectedTransport(key, api, networkId);
  }

  #call<T>(method: string, ...args: unknown[]): Promise<T> {
    if (this.#closed) return Promise.reject(new Error("InjectedTransport is closed"));
    const fn = this.api[method];
    if (typeof fn !== "function") {
      return Promise.reject(
        new Error(`Injected wallet "${this.providerKey}" does not implement ${method}()`),
      );
    }
    return Promise.resolve((fn as (...a: unknown[]) => T | Promise<T>).apply(this.api, args));
  }

  async getConfiguration(): Promise<ConnectedConfiguration> {
    const cfg = await this.#call<Record<string, unknown>>("getConfiguration");
    return {
      indexerUri: String(cfg.indexerUri ?? ""),
      indexerWsUri: String(cfg.indexerWsUri ?? ""),
      proverServerUri:
        typeof cfg.proverServerUri === "string" ? cfg.proverServerUri : undefined,
      substrateNodeUri: String(cfg.substrateNodeUri ?? ""),
      networkId: String(cfg.networkId ?? this.networkId),
    };
  }

  async getConnectionStatus(): Promise<ConnectionStatus> {
    if (typeof this.api.getConnectionStatus === "function") {
      return this.#call<ConnectionStatus>("getConnectionStatus");
    }
    return { status: "connected", networkId: this.networkId };
  }

  async getShieldedBalances(): Promise<Record<TokenType, bigint>> {
    return toBigIntMap(await this.#call("getShieldedBalances"));
  }

  async getUnshieldedBalances(): Promise<Record<TokenType, bigint>> {
    return toBigIntMap(await this.#call("getUnshieldedBalances"));
  }

  async getDustBalance(): Promise<{ cap: bigint; balance: bigint }> {
    const raw = await this.#call<{ cap?: bigint | string; balance?: bigint | string }>(
      "getDustBalance",
    );
    return {
      cap: typeof raw.cap === "bigint" ? raw.cap : BigInt(String(raw.cap ?? "0")),
      balance: typeof raw.balance === "bigint" ? raw.balance : BigInt(String(raw.balance ?? "0")),
    };
  }

  async getShieldedAddresses(): Promise<{
    shieldedAddress: string;
    shieldedCoinPublicKey: string;
    shieldedEncryptionPublicKey: string;
  }> {
    const raw = await this.#call<Record<string, string>>("getShieldedAddresses");
    return {
      shieldedAddress: raw.shieldedAddress ?? "",
      shieldedCoinPublicKey: raw.shieldedCoinPublicKey ?? "",
      shieldedEncryptionPublicKey: raw.shieldedEncryptionPublicKey ?? "",
    };
  }

  async getUnshieldedAddress(): Promise<{ unshieldedAddress: string }> {
    const raw = await this.#call<string | { unshieldedAddress: string }>("getUnshieldedAddress");
    return typeof raw === "string" ? { unshieldedAddress: raw } : raw;
  }

  async getDustAddress(): Promise<{ dustAddress: string }> {
    const raw = await this.#call<string | { dustAddress: string }>("getDustAddress");
    return typeof raw === "string" ? { dustAddress: raw } : raw;
  }

  async getTxHistory(pageNumber: number, pageSize: number): Promise<HistoryEntry[]> {
    if (typeof this.api.getTxHistory !== "function") return [];
    return this.#call<HistoryEntry[]>("getTxHistory", pageNumber, pageSize);
  }

  async hintUsage(methodNames: WalletMethodName[]): Promise<void> {
    if (typeof this.api.hintUsage === "function") {
      await this.#call("hintUsage", methodNames);
    }
  }

  async makeTransfer(
    desiredOutputs: DesiredOutput[],
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }> {
    const res = await this.#call<string | { tx: string }>("makeTransfer", desiredOutputs, options);
    return typeof res === "string" ? { tx: res } : res;
  }

  async makeIntent(
    desiredInputs: DesiredInput[],
    desiredOutputs: DesiredOutput[],
    options: { intentId: number | "random"; payFees: boolean },
  ): Promise<{ tx: string }> {
    const res = await this.#call<string | { tx: string }>(
      "makeIntent",
      desiredInputs,
      desiredOutputs,
      options,
    );
    return typeof res === "string" ? { tx: res } : res;
  }

  async balanceUnsealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }> {
    const res = await this.#call<string | { tx: string }>(
      "balanceUnsealedTransaction",
      tx,
      options ?? { payFees: true },
    );
    return typeof res === "string" ? { tx: res } : res;
  }

  async balanceSealedTransaction(
    tx: string,
    options?: { payFees?: boolean },
  ): Promise<{ tx: string }> {
    const res = await this.#call<string | { tx: string }>(
      "balanceSealedTransaction",
      tx,
      options ?? { payFees: true },
    );
    return typeof res === "string" ? { tx: res } : res;
  }

  async signData(data: string, options: SignDataOptions): Promise<Signature> {
    return this.#call<Signature>("signData", data, options);
  }

  async submitTransaction(tx: string): Promise<void> {
    await this.#call("submitTransaction", tx);
  }

  async getProvingProvider(keyMaterialProvider: KeyMaterialProvider): Promise<ProvingProvider> {
    return this.#call<ProvingProvider>("getProvingProvider", keyMaterialProvider);
  }

  async close(): Promise<void> {
    this.#closed = true;
  }
}
