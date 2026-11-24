/**
 * Deep-link transport — opens `moonproof://rpc?...` URLs and waits
 * for the wallet to redirect back to the dApp's `callback` URL with
 * `?id=…&result=…` (or `&error=…`).
 *
 * The dApp must:
 * 1. Provide a callback URL it controls (`opts.deepLinkCallback`).
 * 2. Mount a route at that URL that calls
 *    `DeepLinkTransport.handleCallback(url)` with the incoming URL,
 *    so the in-flight Promise resolves.
 *
 * Web dApps use this with full-page redirects (`window.location =
 * url`) or `window.open(url)`. Native dApps use OS deep-link APIs
 * (Android `startActivity`, iOS `UIApplication.shared.open`, etc.)
 *
 * NOTE: this transport is **dApp-side**. The wallet-side handler
 * lives in `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs` —
 * this file is what the dApp imports.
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

const VERSION = "1";
const DEFAULT_TIMEOUT_MS = 5 * 60 * 1000;

interface PendingResolver {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export class DeepLinkTransport implements WalletTransport {
  readonly name = "deep-link" as const;

  private static readonly pending = new Map<string, PendingResolver>();
  private readonly origin: string;
  private readonly callback: string;
  /** How the transport actually opens the moonproof:// URL — defaults
   *  to `window.location.href = url` in browsers. Tests + native
   *  dApps inject their own. */
  private readonly opener: (url: string) => void;
  private idCounter = 0;

  constructor(opts: WalletProviderOptions = {}, opener?: (url: string) => void) {
    if (!opts.deepLinkCallback) {
      throw new Error(
        "deepLinkCallback URL required for the deep-link transport — " +
          "the wallet redirects there after each call.",
      );
    }
    this.callback = opts.deepLinkCallback;
    this.origin = opts.origin ?? defaultOrigin();
    this.opener = opener ?? defaultOpener;
  }

  async close(): Promise<void> {
    /* no-op */
  }

  /**
   * dApp-side: call this from the route mounted at the callback URL
   * with the incoming URL. Resolves / rejects the matching pending
   * Promise.
   *
   * Returns `true` if a matching pending request was resolved,
   * `false` otherwise (stale / unknown id).
   */
  static handleCallback(url: string): boolean {
    let parsed: URL;
    try {
      parsed = new URL(url);
    } catch {
      return false;
    }
    const id = parsed.searchParams.get("id");
    if (!id) return false;
    const slot = DeepLinkTransport.pending.get(id);
    if (!slot) return false;
    DeepLinkTransport.pending.delete(id);
    clearTimeout(slot.timer);
    const resultB64 = parsed.searchParams.get("result");
    const errorB64 = parsed.searchParams.get("error");
    if (resultB64) {
      try {
        slot.resolve(JSON.parse(decodeBase64Url(resultB64)));
      } catch (e) {
        slot.reject(asError(e));
      }
    } else if (errorB64) {
      try {
        const err = JSON.parse(decodeBase64Url(errorB64)) as {
          code: number;
          message: string;
          data?: unknown;
        };
        const e = new Error(`Moonproof rpc ${err.code}: ${err.message}`) as Error & {
          code: number;
          data?: unknown;
        };
        e.code = err.code;
        e.data = err.data;
        slot.reject(e);
      } catch (e) {
        slot.reject(asError(e));
      }
    } else {
      slot.reject(new Error("deep-link callback missing result/error"));
    }
    return true;
  }

  async connect(networkId = "undeployed"): Promise<{ networkId: string }> {
    return this.#call("connect", { networkId });
  }
  async getConfiguration(): Promise<ConnectedConfiguration> {
    return this.#call("getConfiguration", {});
  }
  async getConnectionStatus(): Promise<ConnectionStatus> {
    return this.#call("getConnectionStatus", {});
  }
  async getShieldedBalances(): Promise<Record<TokenType, bigint>> {
    return decodeBalances(await this.#call("getShieldedBalances", {}));
  }
  async getUnshieldedBalances(): Promise<Record<TokenType, bigint>> {
    return decodeBalances(await this.#call("getUnshieldedBalances", {}));
  }
  async getDustBalance(): Promise<{ cap: bigint; balance: bigint }> {
    const r = await this.#call<{ cap: string; balance: string }>(
      "getDustBalance",
      {},
    );
    return { cap: BigInt(r.cap), balance: BigInt(r.balance) };
  }
  async getShieldedAddresses(): Promise<{
    shieldedAddress: string;
    shieldedCoinPublicKey: string;
    shieldedEncryptionPublicKey: string;
  }> {
    return this.#call("getShieldedAddresses", {});
  }
  async getUnshieldedAddress(): Promise<{ unshieldedAddress: string }> {
    return this.#call("getUnshieldedAddress", {});
  }
  async getDustAddress(): Promise<{ dustAddress: string }> {
    return this.#call("getDustAddress", {});
  }
  async getTxHistory(pageNumber: number, pageSize: number): Promise<HistoryEntry[]> {
    return this.#call("getTxHistory", { pageNumber, pageSize });
  }

  async hintUsage(methodNames: WalletMethodName[]): Promise<void> {
    await this.#call("hintUsage", { methodNames });
  }

  async makeTransfer(
    desiredOutputs: DesiredOutput[],
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    return this.#call("makeTransfer", {
      desiredOutputs: desiredOutputs.map(encodeOutput),
      options,
    });
  }
  async makeIntent(
    desiredInputs: DesiredInput[],
    desiredOutputs: DesiredOutput[],
    options: { intentId: number | "random"; payFees: boolean },
  ): Promise<{ tx: string }> {
    return this.#call("makeIntent", {
      desiredInputs: desiredInputs.map(encodeInput),
      desiredOutputs: desiredOutputs.map(encodeOutput),
      options,
    });
  }
  async balanceUnsealedTransaction(
    tx: string,
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    return this.#call("balanceUnsealedTransaction", { tx, options });
  }
  async balanceSealedTransaction(
    tx: string,
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    return this.#call("balanceSealedTransaction", { tx, options });
  }
  async signData(data: string, options: SignDataOptions): Promise<Signature> {
    return this.#call("signData", { data, options });
  }
  async submitTransaction(tx: string): Promise<void> {
    await this.#call("submitTransaction", { tx });
  }
  async getProvingProvider(km: KeyMaterialProvider): Promise<ProvingProvider> {
    // Same shape as the loopback transport: each prove/check call
    // round-trips through the deep-link bridge with keys inlined.
    // Deep-link UX yanks the user to the wallet for every call,
    // so this is functionally correct but UX-painful for
    // proof-heavy flows. dApps that prove a lot should prefer
    // loopback or the in-process @moonproof/sdk path.
    await this.#call("getProvingProvider", {});
    const transport = this;
    return {
      async prove(
        serializedPreimage: Uint8Array,
        keyLocation: string,
        overwriteBindingInput?: bigint,
      ): Promise<Uint8Array> {
        const [proverKey, verifierKey, zkir] = await Promise.all([
          km.getProverKey(keyLocation),
          km.getVerifierKey(keyLocation),
          km.getZKIR(keyLocation),
        ]);
        const reply = await transport.#call<{ proof: string }>(
          "provingProviderProve",
          {
            preimage: bytesToBase64(serializedPreimage),
            keyLocation,
            proverKey: bytesToBase64(proverKey),
            verifierKey: bytesToBase64(verifierKey),
            zkir: bytesToBase64(zkir),
            ...(overwriteBindingInput !== undefined && {
              overwriteBindingInput: frToLeHex(overwriteBindingInput),
            }),
          },
        );
        return base64ToBytes(reply.proof);
      },
      async check(
        serializedPreimage: Uint8Array,
        keyLocation: string,
      ): Promise<(bigint | undefined)[]> {
        const [proverKey, verifierKey, zkir] = await Promise.all([
          km.getProverKey(keyLocation),
          km.getVerifierKey(keyLocation),
          km.getZKIR(keyLocation),
        ]);
        const reply = await transport.#call<(string | null)[]>(
          "provingProviderCheck",
          {
            preimage: bytesToBase64(serializedPreimage),
            keyLocation,
            proverKey: bytesToBase64(proverKey),
            verifierKey: bytesToBase64(verifierKey),
            zkir: bytesToBase64(zkir),
          },
        );
        return reply.map((s) => (s === null ? undefined : BigInt(s)));
      },
    };
  }

  async #call<T>(method: string, params: unknown): Promise<T> {
    this.idCounter += 1;
    const id = `dl-${this.idCounter}-${Date.now()}`;
    const url = buildDeepLinkUrl({
      id,
      method,
      params,
      origin: this.origin,
      callback: this.callback,
    });
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        DeepLinkTransport.pending.delete(id);
        reject(new Error(`deep-link request ${id} timed out`));
      }, DEFAULT_TIMEOUT_MS);
      DeepLinkTransport.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
        timer,
      });
      try {
        this.opener(url);
      } catch (e) {
        DeepLinkTransport.pending.delete(id);
        clearTimeout(timer);
        reject(asError(e));
      }
    });
  }
}

interface BuildArgs {
  id: string;
  method: string;
  params: unknown;
  origin: string;
  callback: string;
}

export function buildDeepLinkUrl(args: BuildArgs): string {
  const params = encodeBase64Url(JSON.stringify(args.params ?? {}));
  const callback = encodeBase64Url(args.callback);
  const qs = new URLSearchParams({
    v: VERSION,
    id: args.id,
    method: args.method,
    origin: args.origin,
    params,
    callback,
  });
  return `moonproof://rpc?${qs.toString()}`;
}

function encodeBase64Url(s: string): string {
  // RFC 4648 §5 (URL-safe base64, no padding).
  const b64 = typeof btoa !== "undefined"
    ? btoa(unescape(encodeURIComponent(s)))
    : Buffer.from(s, "utf8").toString("base64");
  return b64.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function decodeBase64Url(s: string): string {
  const padded = s.replace(/-/g, "+").replace(/_/g, "/");
  const padding = padded.length % 4 === 0 ? "" : "=".repeat(4 - (padded.length % 4));
  const b64 = padded + padding;
  if (typeof atob !== "undefined") {
    return decodeURIComponent(escape(atob(b64)));
  }
  return Buffer.from(b64, "base64").toString("utf8");
}

function defaultOrigin(): string {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const w = globalThis as any;
  if (w?.location?.origin) return String(w.location.origin);
  return "moonproof-sdk";
}

function defaultOpener(url: string): void {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const w = globalThis as any;
  if (w?.location) {
    w.location.href = url;
    return;
  }
  throw new Error(
    "default deep-link opener requires a browser; supply a custom opener for native dApps",
  );
}

function decodeBalances(raw: Record<string, string>): Record<TokenType, bigint> {
  const out: Record<TokenType, bigint> = {};
  for (const [k, v] of Object.entries(raw)) out[k] = BigInt(v);
  return out;
}

function bytesToBase64(b: Uint8Array): string {
  if (typeof Buffer !== "undefined") return Buffer.from(b).toString("base64");
  let s = "";
  for (let i = 0; i < b.length; i += 1) s += String.fromCharCode(b[i]!);
  return btoa(s);
}

function base64ToBytes(s: string): Uint8Array {
  if (typeof Buffer !== "undefined") return Uint8Array.from(Buffer.from(s, "base64"));
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
}

function frToLeHex(value: bigint): string {
  const out = new Uint8Array(32);
  let v = value;
  for (let i = 0; i < 32; i += 1) {
    out[i] = Number(v & 0xffn);
    v >>= 8n;
  }
  let hex = "";
  for (let i = 0; i < 32; i += 1) hex += out[i]!.toString(16).padStart(2, "0");
  return hex;
}

function encodeOutput(o: DesiredOutput): {
  kind: string;
  type: string;
  value: string;
  recipient: string;
} {
  return { kind: o.kind, type: o.type, value: o.value.toString(), recipient: o.recipient };
}

function encodeInput(i: DesiredInput): { kind: string; type: string; value: string } {
  return { kind: i.kind, type: i.type, value: i.value.toString() };
}

function asError(e: unknown): Error {
  return e instanceof Error ? e : new Error(String(e));
}
