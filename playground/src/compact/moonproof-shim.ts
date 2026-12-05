import type {
  CallOutcome,
  ContractSurface,
  DeployedSummary,
  DevAccount,
  NetworkStateInfo,
} from "./protocol.ts";
import type { Transaction } from "./transactions.ts";

/** NIGHT, the native Midnight unshielded token (64 zero hex digits). */
export const NIGHT = "0".repeat(64);

export interface MoonproofBridgeHost {
  getActiveAccount(): string;
  getAccounts(): readonly DevAccount[];
  getNetwork(): NetworkStateInfo | undefined;
  getCompiled(): readonly ContractSurface[];
  getDeployed(): readonly DeployedSummary[];
  getTransactions(): readonly Transaction[];
  deploy(
    contractName: string,
    sender: string,
    args: readonly unknown[],
    privateState: unknown,
    witnesses: Record<string, unknown>,
  ): Promise<DeployedSummary>;
  callCircuit(
    address: string,
    circuitName: string,
    sender: string,
    args: readonly unknown[],
    options: { witnesses?: Record<string, unknown>; privateState?: unknown; simulate?: boolean },
  ): Promise<CallOutcome>;
  readLedger(address: string): Promise<Record<string, unknown>>;
  readPrivateState(address: string, account: string): Promise<unknown>;
  fundAccount(name: string, night: number, dust: number): Promise<DevAccount>;
  warp(deltaSecs: number): Promise<NetworkStateInfo>;
  snapshot(label?: string): Promise<{ id: number }>;
  revertSnapshot(id: number): Promise<NetworkStateInfo>;
}

/** What the simulator module needs of the playground: everything but its run history. */
export type MoonproofNodeHost = Omit<MoonproofBridgeHost, "getDeployed" | "getTransactions">;

export interface MoonproofAccount {
  readonly name: string;
  readonly userAddress: string;
  readonly address: string;
  readonly coinPublicKey: string;
}

export interface CompiledArtifact {
  readonly name: string;
  readonly circuits: string[];
  readonly ledger: string[];
  readonly witnesses: string[];
  readonly url?: string;
  readonly contractDir: string;
}

function normalizeContractName(input: string | CompiledArtifact): string {
  if (typeof input !== "string") return input.name;
  const trimmed = input.trim().replace(/\/+$/, "");
  const last = trimmed.split("/").pop() ?? trimmed;
  return last.replace(/\.compact$/, "").replace(/\.cbor$/, "");
}

function toJsonSafe(value: unknown): unknown {
  if (typeof value === "bigint") {
    const maxSafe = BigInt(Number.MAX_SAFE_INTEGER);
    return value >= -maxSafe && value <= maxSafe ? Number(value) : value.toString();
  }
  if (value instanceof Uint8Array) {
    let hex = "0x";
    for (let i = 0; i < value.length; i++) {
      hex += value[i]!.toString(16).padStart(2, "0");
    }
    return hex;
  }
  if (Array.isArray(value)) return value.map(toJsonSafe);
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value)) {
      out[k] = toJsonSafe(v);
    }
    return out;
  }
  return value;
}

function secretToken(secret: unknown): string {
  if (secret instanceof Uint8Array) {
    let hex = "0x";
    for (let i = 0; i < secret.length; i++) {
      hex += secret[i]!.toString(16).padStart(2, "0");
    }
    return hex.toLowerCase();
  }
  if (typeof secret === "bigint" || typeof secret === "number") {
    return secret.toString();
  }
  return String(secret);
}

/**
 * Evaluate scripted witness callbacks `(privateState, ...args) => { observed, next }`
 * into a witness override map consumable by the WASM simulator.
 */
function resolveWitnessMap(
  witnesses: Record<string, unknown> | undefined,
  privateState: unknown,
): { map: Record<string, unknown>; nextPrivateState: unknown } {
  const map: Record<string, unknown> = {};
  let currentPs = privateState;
  if (!witnesses) return { map, nextPrivateState: currentPs };

  for (const [name, handler] of Object.entries(witnesses)) {
    if (typeof handler === "function") {
      try {
        const res = (handler as (ps: unknown) => unknown)(currentPs);
        if (res && typeof res === "object" && "observed" in res) {
          const r = res as { observed: unknown; next?: unknown };
          map[name] = toJsonSafe(r.observed);
          if ("next" in r) currentPs = r.next;
        } else if (Array.isArray(res) && res.length === 2) {
          currentPs = res[0];
          map[name] = toJsonSafe(res[1]);
        } else {
          map[name] = toJsonSafe(res);
        }
      } catch {
        // Witness expects runtime arguments; let simulator fallback handle it.
      }
    } else {
      map[name] = toJsonSafe(handler);
    }
  }
  return { map, nextPrivateState: currentPs };
}

/** Decode a Counter / integer ledger value matching `@moonproof/node`'s `bigint` return type. */
function decodeLedgerField(value: unknown, kind?: string): unknown {
  if (kind === "Counter" && (typeof value === "number" || typeof value === "string")) {
    try {
      return BigInt(value);
    } catch {
      return value;
    }
  }
  return value;
}

function decodeReturnValue(value: unknown, typeLabel?: string): unknown {
  if (
    typeLabel &&
    /^Uint<64>|^Uint<128>|^Uint<0\.\./.test(typeLabel) &&
    (typeof value === "number" || typeof value === "string")
  ) {
    // Match @moonproof/node: Uint<64> / wider ints ride as bigint.
    const bits = /^Uint<(\d+)>/.exec(typeLabel);
    if (!bits || Number(bits[1]) >= 64) {
      try {
        return BigInt(value);
      } catch {
        return value;
      }
    }
  }
  return value;
}

export class Contract {}
export class Receipt {}
export class Chain {}
export class Artifact {}

/**
 * Create the live browser `@moonproof/node` module bound to the active Playground
 * WASM simulator session.
 */
export function createMoonproofNodeModule(host: MoonproofNodeHost) {
  function accountOf(name: string): MoonproofAccount {
    const found = host.getAccounts().find((a) => a.name === name);
    if (found) {
      return {
        name: found.name,
        address: found.unshieldedAddress,
        userAddress: found.coinPublicKey.replace(/^0x/, ""),
        coinPublicKey: found.coinPublicKey.replace(/^0x/, ""),
      };
    }
    return {
      name,
      address: `mn_addr_undeployed1${name}`,
      userAddress: name.padEnd(64, "0").slice(0, 64),
      coinPublicKey: name.padEnd(64, "0").slice(0, 64),
    };
  }

  function makeReceipt(out: CallOutcome, returnTypeLabel?: string) {
    const result = decodeReturnValue(out.result, returnTypeLabel);
    const serialized = JSON.stringify({
      result: out.result,
      ledgerAfter: out.ledgerAfter,
      trace: out.traceText,
    });
    const publicData = new TextEncoder().encode(serialized);

    const receipt = Object.create(Receipt.prototype) as Record<string, unknown>;
    receipt.result = result;
    receipt.blockHeight = out.blockHeight;
    receipt.txHash = `0x${out.address.slice(0, 16)}${out.blockHeight.toString(16).padStart(8, "0")}`;
    receipt.publicData = publicData;
    receipt.events = [];
    receipt.balanceChanges = [];
    receipt.calls = [];
    receipt.effects = {
      claimedNullifiers: [],
      claimedShieldedReceives: [],
      claimedShieldedSpends: [],
      claimedContractCalls: [],
      shieldedMints: [],
      unshieldedMints: [],
      unshieldedInputs: [],
      unshieldedOutputs: [],
      claimedUnshieldedSpends: [],
    };
    receipt.dynamicLeaks = out.dynamicLeaks;
    receipt.circuitProfile = out.circuitProfile;
    receipt.balanceChange = () => 0n;
    receipt.emitted = () => false;
    receipt.exposes = (secret: unknown): boolean => {
      const needle = secretToken(secret);
      if (!needle) return false;
      const resultStr = JSON.stringify(out.result ?? null).toLowerCase();
      const ledgerStr = JSON.stringify(out.ledgerAfter ?? {}).toLowerCase();
      if (resultStr.includes(needle.toLowerCase()) || ledgerStr.includes(needle.toLowerCase())) {
        return true;
      }
      return out.dynamicLeaks.some((l) => l.message.toLowerCase().includes(needle.toLowerCase()));
    };
    return receipt;
  }

  function makeContractHandle(
    surface: ContractSurface,
    address: string,
    callerName: string,
    witnesses?: Record<string, unknown>,
    initialPs?: unknown,
  ) {
    let localPs = initialPs;

    const invoke = async (circuitName: string, args: unknown[], wantReceipt: boolean) => {
      const { map, nextPrivateState } = resolveWitnessMap(witnesses, localPs);
      const out = await host.callCircuit(
        address,
        circuitName,
        callerName,
        args.map(toJsonSafe),
        {
          witnesses: Object.keys(map).length > 0 ? map : undefined,
          privateState: nextPrivateState,
          simulate: false,
        },
      );
      if (!out.ok) {
        const err = new Error(out.error ?? `circuit ${surface.name}.${circuitName} reverted`) as Error & {
          reason?: string;
          contract?: string;
          circuit?: string;
        };
        err.reason = out.error ?? "reverted";
        err.contract = surface.name;
        err.circuit = circuitName;
        throw err;
      }
      localPs = out.privateStateAfter;
      const spec = surface.circuits.find((c) => c.name === circuitName);
      if (wantReceipt) {
        return makeReceipt(out, spec?.returnType);
      }
      return decodeReturnValue(out.result, spec?.returnType);
    };

    const ledgerObj: Record<string, () => Promise<unknown>> = {};
    for (const field of surface.ledger) {
      ledgerObj[field.name] = async () => {
        const state = await host.readLedger(address);
        return decodeLedgerField(state[field.name], field.kind);
      };
    }

    const txObj: Record<string, (...args: unknown[]) => Promise<unknown>> = {};
    const handle = Object.create(Contract.prototype) as Record<string, unknown>;
    handle.name = surface.name;
    handle.address = address;
    handle.account = accountOf(callerName);
    handle.ledger = ledgerObj;
    handle.tx = txObj;
    handle.as = (acct: MoonproofAccount | string) =>
      makeContractHandle(
        surface,
        address,
        typeof acct === "string" ? acct : acct.name,
        witnesses,
        localPs,
      );
    handle.call = (circuit: string, ...args: unknown[]) => invoke(circuit, args, false);
    handle.state = async () => {
      const raw = await host.readLedger(address);
      const decoded: Record<string, unknown> = {};
      for (const field of surface.ledger) {
        decoded[field.name] = decodeLedgerField(raw[field.name], field.kind);
      }
      return decoded;
    };
    handle.privateState = () => host.readPrivateState(address, callerName);
    handle.publicState = async () =>
      new TextEncoder().encode(JSON.stringify(await host.readLedger(address)));
    handle.exposes = async (secret: unknown) => {
      const needle = secretToken(secret).toLowerCase();
      if (!needle) return false;
      const ledgerStr = JSON.stringify(await host.readLedger(address)).toLowerCase();
      return ledgerStr.includes(needle);
    };

    for (const circuit of surface.circuits.filter((c) => c.exported)) {
      txObj[circuit.name] = (...args: unknown[]) => invoke(circuit.name, args, true);
      if (!(circuit.name in handle)) {
        handle[circuit.name] = (...args: unknown[]) => invoke(circuit.name, args, false);
      }
    }

    return handle;
  }

  function resolveSurface(contractOrName: string | CompiledArtifact): ContractSurface {
    const name = normalizeContractName(contractOrName);
    const found = host.getCompiled().find((c) => c.name === name);
    if (!found) {
      throw new Error(
        `Contract "${name}" is not compiled in this workspace. Available: ${host
          .getCompiled()
          .map((c) => c.name)
          .join(", ")}`,
      );
    }
    return found;
  }

  async function load(urlOrPath: string | URL, name?: string): Promise<CompiledArtifact> {
    const raw = typeof urlOrPath === "string" ? urlOrPath : urlOrPath.pathname;
    const resolvedName = name ?? normalizeContractName(raw);
    const surface = resolveSurface(resolvedName);
    return {
      name: surface.name,
      circuits: surface.circuits.filter((c) => c.exported).map((c) => c.name),
      ledger: surface.ledger.map((l) => l.name),
      witnesses: surface.witnesses.map((w) => w.name),
      url: raw,
      contractDir: raw,
    };
  }

  function makeChain() {
    const chain = Object.create(Chain.prototype) as Record<string, unknown>;
    chain.kind = "simulator";
    chain.account = (name: string) => accountOf(name);
    chain.deploy = async (
      contractOrName: string | CompiledArtifact,
      options?: {
        as?: MoonproofAccount | string;
        args?: unknown;
        witnesses?: Record<string, unknown>;
        privateState?: unknown;
      },
    ) => {
      const surface = resolveSurface(contractOrName);
      const sender =
        typeof options?.as === "string"
          ? options.as
          : options?.as?.name ?? host.getActiveAccount();
      const rawArgs = options?.args;
      const argsArr =
        rawArgs === undefined
          ? []
          : Array.isArray(rawArgs)
            ? rawArgs.map(toJsonSafe)
            : [toJsonSafe(rawArgs)];
      const { map, nextPrivateState } = resolveWitnessMap(
        options?.witnesses,
        options?.privateState ?? null,
      );
      const deployed = await host.deploy(
        surface.name,
        sender,
        argsArr,
        toJsonSafe(nextPrivateState ?? null),
        map,
      );
      return makeContractHandle(
        deployed.surface,
        deployed.address,
        sender,
        options?.witnesses,
        nextPrivateState ?? null,
      );
    };

    chain.join = async (
      contractOrName: string | CompiledArtifact,
      address: string,
      options?: {
        as?: MoonproofAccount | string;
        witnesses?: Record<string, unknown>;
        privateState?: unknown;
      },
    ) => {
      const surface = resolveSurface(contractOrName);
      const sender =
        typeof options?.as === "string"
          ? options.as
          : options?.as?.name ?? host.getActiveAccount();
      const cleanAddr = address.replace(/^0x/, "");
      return makeContractHandle(
        surface,
        cleanAddr,
        sender,
        options?.witnesses,
        options?.privateState ?? null,
      );
    };

    chain.now = async () => host.getNetwork()?.blockTimeSecs ?? Math.floor(Date.now() / 1000);
    chain.advance = async (seconds: number) => {
      await host.warp(seconds);
    };
    chain.snapshot = async () => (await host.snapshot()).id;
    chain.revert = async (id: number) => {
      await host.revertSnapshot(id);
    };
    chain.fund = async (who: MoonproofAccount | { name?: string }, amount: number | bigint) => {
      const name = who?.name ?? host.getActiveAccount();
      await host.fundAccount(name, Number(amount), 0);
    };
    chain.balance = async (who: MoonproofAccount | { name?: string }) => {
      const name = who?.name ?? host.getActiveAccount();
      const acct = host.getAccounts().find((a) => a.name === name);
      return BigInt(acct?.nightBalance ?? 0);
    };
    chain.batch = async (body: () => unknown | Promise<unknown>) => {
      const snap = (await host.snapshot("batch")).id;
      try {
        await body();
        return undefined;
      } catch (err) {
        await host.revertSnapshot(snap);
        throw err;
      }
    };
    return chain;
  }

  return {
    NIGHT,
    Artifact,
    Contract,
    Receipt,
    Chain,
    load,
    simulator: makeChain,
    connect: async () => makeChain(),
  };
}

/**
 * Create the live browser `@moonproof/sdk` + `@moonproof/midnight-js-provider`
 * wallet connector mirroring `@midnight-ntwrk/dapp-connector-api` v4.1.
 */
export function createMoonproofSdkModule(host: MoonproofBridgeHost) {
  function activeDevAccount(): DevAccount {
    const name = host.getActiveAccount();
    return (
      host.getAccounts().find((a) => a.name === name) ??
      host.getAccounts()[0] ?? {
        name: "alice",
        label: "Genesis Account",
        coinPublicKey: "0x" + "00".repeat(32),
        encryptionPublicKey: "0x" + "00".repeat(32),
        shieldedAddress: "mn_shield-addr_undeployed1alice",
        unshieldedAddress: "mn_addr_undeployed1alice",
        nightBalance: 1_000_000,
        dustBalance: 50_000,
      }
    );
  }

  function makeConnectedApi() {
    return {
      async getConfiguration() {
        return {
          networkId: "undeployed",
          indexerUri: "https://localhost/indexer/graphql",
          indexerWsUri: "wss://localhost/indexer/graphql",
          proverServerUri: "http://127.0.0.1:6300",
          substrateNodeUri: "ws://127.0.0.1:9944",
        };
      },
      async getConnectionStatus() {
        return {
          status: "connected" as const,
          networkId: "undeployed",
        };
      },
      async getUnshieldedAddress() {
        return { unshieldedAddress: activeDevAccount().unshieldedAddress };
      },
      async getShieldedAddresses() {
        const acct = activeDevAccount();
        return {
          shieldedAddress: acct.shieldedAddress,
          shieldedCoinPublicKey: acct.coinPublicKey.replace(/^0x/, ""),
          shieldedEncryptionPublicKey: acct.encryptionPublicKey.replace(/^0x/, ""),
        };
      },
      async getUnshieldedBalances() {
        return { [NIGHT]: BigInt(activeDevAccount().nightBalance) };
      },
      async getShieldedBalances() {
        return {};
      },
      async getDustBalance() {
        const dust = BigInt(activeDevAccount().dustBalance);
        return { cap: dust * 2n, balance: dust };
      },
      async getDustAddress() {
        return { dustAddress: activeDevAccount().unshieldedAddress };
      },
      async getTxHistory(pageNumber = 0, pageSize = 20) {
        const start = pageNumber * pageSize;
        return host
          .getTransactions()
          .slice(start, start + pageSize)
          .map((tx) => ({
            txHash: tx.id,
            txStatus: {
              status: "finalized" as const,
              executionStatus: {
                0: tx.status === "passed" ? ("Success" as const) : ("Failure" as const),
              },
            },
          }));
      },
      async hintUsage() {
        return undefined;
      },
      async signData(data: string) {
        const acct = activeDevAccount();
        const bytes = new TextEncoder().encode(`${acct.name}:${data}`);
        let sig = "";
        for (let i = 0; i < 64; i++) {
          sig += ((bytes[i % bytes.length]! + i * 31) & 0xff).toString(16).padStart(2, "0");
        }
        return {
          data,
          signature: sig,
          verifyingKey: acct.coinPublicKey.replace(/^0x/, ""),
          scheme: "schnorr_bip340" as const,
        };
      },
    };
  }

  const initialApi = {
    rdns: "io.github.salamaashoush.moonproof",
    name: "Moonproof Dev Wallet",
    apiVersion: "4.1.0",
    connect: async () => makeConnectedApi(),
  };

  return {
    connectWallet: async () => makeConnectedApi(),
    moonproofMidnightProvider: async () => initialApi,
    initialApi,
  };
}
