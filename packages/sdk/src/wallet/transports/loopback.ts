/**
 * Loopback HTTP transport — talks JSON-RPC to the wallet's
 * `127.0.0.1:6301/rpc` endpoint. Suits desktop native dApps and
 * (via the companion browser extension) browser dApps.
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

const ORIGIN_HEADER = "X-Moonproof-Origin";
const DEFAULT_URL = "http://127.0.0.1:6301";

interface RpcReply<T> {
  id: string;
  result?: T;
  error?: { code: number; message: string; data?: unknown };
}

export class LoopbackTransport implements WalletTransport {
  readonly name = "loopback" as const;
  private readonly url: string;
  private readonly origin: string;
  private idCounter = 0;

  constructor(opts: WalletProviderOptions = {}) {
    this.url = (opts.loopbackUrl ?? DEFAULT_URL).replace(/\/+$/, "");
    this.origin = opts.origin ?? defaultOrigin();
  }

  async close(): Promise<void> {
    /* no-op; HTTP fetches are stateless */
  }

  /**
   * Probe the loopback bridge's `/healthz` endpoint with a short
   * timeout so the auto-detector can fail fast.
   */
  static async probe(opts: WalletProviderOptions = {}): Promise<boolean> {
    const info = await LoopbackTransport.probeStatus(opts);
    return info !== null;
  }

  /**
   * Probe `/healthz` and return rich status (`locked`, `networkId`, `version`)
   * when Moonproof Desktop is running, or `null` when unreachable.
   */
  static async probeStatus(opts: WalletProviderOptions = {}): Promise<{
    readonly status: string;
    readonly name: string;
    readonly version: string;
    readonly locked: boolean;
    readonly networkId: string | null;
  } | null> {
    const url = (opts.loopbackUrl ?? DEFAULT_URL).replace(/\/+$/, "");
    const ac = new AbortController();
    const timer = setTimeout(() => ac.abort(), 750);
    try {
      const r = await fetch(`${url}/healthz`, { signal: ac.signal });
      if (!r.ok) return null;
      const body = (await r.json().catch(() => ({}))) as Record<string, unknown>;
      return {
        status: typeof body.status === "string" ? body.status : "ok",
        name: typeof body.name === "string" ? body.name : "Moonproof Wallet",
        version: typeof body.version === "string" ? body.version : "0.1.0",
        locked: body.locked === true,
        networkId: typeof body.networkId === "string" ? body.networkId : null,
      };
    } catch {
      return null;
    } finally {
      clearTimeout(timer);
    }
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

  async signData(
    data: string,
    options: SignDataOptions,
  ): Promise<Signature> {
    return this.#call("signData", { data, options });
  }

  async submitTransaction(tx: string): Promise<void> {
    await this.#call("submitTransaction", { tx });
  }

  async getProvingProvider(km: KeyMaterialProvider): Promise<ProvingProvider> {
    // Captures the dApp's KeyMaterialProvider in a closure and
    // returns a JS object whose `.prove()` / `.check()` methods
    // forward to the wallet's `provingProviderProve` /
    // `provingProviderCheck` IPC methods. Each call inlines the
    // matching prover/verifier/zkir bytes pulled from `km` so the
    // wallet doesn't need to call back to the dApp.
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
    const id = `lb-${this.idCounter}-${Date.now()}`;
    const body = { id, method, params, origin: this.origin };
    const r = await fetch(`${this.url}/rpc`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        [ORIGIN_HEADER]: this.origin,
      },
      body: JSON.stringify(body),
    });
    if (!r.ok && r.status !== 200) {
      throw new Error(`loopback http ${r.status}: ${await r.text()}`);
    }
    const reply = (await r.json()) as RpcReply<T>;
    if (reply.error) {
      const err = new Error(
        `Moonproof rpc ${reply.error.code}: ${reply.error.message}`,
      ) as Error & { code: number; data?: unknown };
      err.code = reply.error.code;
      err.data = reply.error.data;
      throw err;
    }
    if (reply.result === undefined) {
      throw new Error("loopback rpc reply missing both result and error");
    }
    return reply.result;
  }
}

function defaultOrigin(): string {
  // Browser tabs report their own origin; node packages have none —
  // fall back to a stable string.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const w = globalThis as any;
  if (w?.location?.origin) return String(w.location.origin);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  if (w?.process?.env?.npm_package_name)
    return `npm:${w.process.env.npm_package_name}`;
  return "moonproof-sdk";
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

/// 32-byte LE hex of a `bigint` Fr scalar — matches the wallet's
/// `Fr::from_le_bytes` decoder.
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
