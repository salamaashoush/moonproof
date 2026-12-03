/// <reference lib="webworker" />
/**
 * Dedicated Web Worker running `@moonproof/node/browser` WASM (`ConnectedWallet`,
 * `connect`, `load`, contract deploy/join/call, and live Indexer chain sync)
 * completely off the UI main thread so syncing 360k+ Midnight Preview blocks
 * or proving transactions NEVER freezes the browser UI.
 */
declare const self: DedicatedWorkerGlobalScope;

import type { CallOutcome, ContractSurface } from "../compact/protocol.ts";
import type { RemoteNetworkTarget } from "../compact/remote.ts";

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type BrowserSdk = Record<string, any>;

let sdkPromise: Promise<BrowserSdk> | undefined;
let sdkRef: BrowserSdk | undefined;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let walletHandle: any;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let chainPromise: Promise<any> | undefined;
let activeTarget: RemoteNetworkTarget | undefined;
let activeProofServerUrl = "http://127.0.0.1:6300";
let activeOrigin = "";
let activeWalletId = "";
let activeWalletName = "";
let activeProjectId = "";

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const contracts = new Map<string, { contractName: string; surface: ContractSurface; handle: any; ledger: Record<string, unknown>; callCount: number }>();

async function getSdk(): Promise<BrowserSdk> {
  if (!sdkPromise) {
    sdkPromise = (async () => {
      const mod = (await import("../../../packages/wasm/dist/index.js")) as BrowserSdk;
      if (mod.ready && typeof mod.ready.then === "function") {
        await mod.ready;
      }
      sdkRef = mod;
      return mod;
    })();
  }
  return sdkPromise;
}

function withProjectId(url: string, target: RemoteNetworkTarget, projectId: string): string {
  if (!target.requiresProjectId || !projectId) return url;
  try {
    const u = new URL(url);
    if (!u.searchParams.has("project_id")) {
      u.searchParams.set("project_id", projectId);
    }
    return u.toString();
  } catch {
    return url;
  }
}

function resolveNetworkIdObj(sdk: BrowserSdk, networkId: string): unknown {
  switch (networkId.toLowerCase()) {
    case "undeployed":
    case "localdev":
      return sdk.networkIdUndeployed();
    case "preview":
      return sdk.networkIdPreview();
    case "preprod":
      return sdk.networkIdPreProd();
    case "mainnet":
      return sdk.networkIdMainNet();
    default:
      return sdk.networkIdCustom(networkId);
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

function normalizeSdkValue(value: unknown): unknown {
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

async function readSnapshot() {
  if (!walletHandle || !activeTarget) {
    throw new Error("In-app wallet is not open in worker.");
  }
  const rawUnshielded = await walletHandle.getUnshieldedAddress();
  const unshieldedAddress =
    typeof rawUnshielded === "string"
      ? rawUnshielded
      : String(rawUnshielded?.unshieldedAddress ?? "");
  const shielded = (await walletHandle.getShieldedAddresses()) ?? {};
  const rawDust =
    typeof walletHandle.getDustAddress === "function"
      ? await walletHandle.getDustAddress()
      : "";
  const dustAddress = typeof rawDust === "string" ? rawDust : String(rawDust?.dustAddress ?? "");

  const unshieldedMap = parseBigIntMap(
    await walletHandle.getUnshieldedBalances().catch(() => ({})),
  );
  const shieldedBalances = parseBigIntMap(
    await walletHandle.getShieldedBalances().catch(() => ({})),
  );
  const dustRaw = await walletHandle.getDustBalance().catch(() => ({ balance: 0n, cap: 0n }));

  const nightKey = "0".repeat(64);
  const nightBalance = unshieldedMap[nightKey] ?? unshieldedMap.native ?? 0n;
  const dustBalance =
    typeof dustRaw.balance === "bigint" ? dustRaw.balance : BigInt(String(dustRaw.balance ?? "0"));
  const dustCap =
    typeof dustRaw.cap === "bigint" ? dustRaw.cap : BigInt(String(dustRaw.cap ?? "0"));

  const txHistory: Array<{ txHash: string; status: string }> = [];
  if (typeof walletHandle.getTxHistory === "function") {
    const rawHistory = (await walletHandle.getTxHistory(0, 20).catch(() => [])) as Array<{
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

  return {
    source: "in-app" as const,
    walletId: activeWalletId,
    name: activeWalletName,
    networkId: activeTarget.networkId,
    networkLabel: activeTarget.label,
    indexerUrl: activeTarget.indexerUrl,
    proofServerUrl: activeProofServerUrl,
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
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
async function getChain(): Promise<any> {
  if (!chainPromise) {
    const sdk = await getSdk();
    if (!walletHandle || !activeTarget) throw new Error("Wallet not connected.");
    const indexerUrl = withProjectId(activeTarget.indexerUrl, activeTarget, activeProjectId);
    chainPromise = sdk.connect(walletHandle, {
      indexerUrl,
      proofServerUrl: activeProofServerUrl,
      networkId: activeTarget.networkId,
      zkConfigUrl: (name: string) => `${activeOrigin}${import.meta.env.BASE_URL}contracts/${name}`,
      accountName: activeWalletName,
      privateState: "memory",
    });
  }
  return chainPromise;
}

function wrapWitnesses(witnesses?: Record<string, unknown>) {
  if (!witnesses || Object.keys(witnesses).length === 0) return undefined;
  const wrapped: Record<string, (ps: unknown) => { observed: unknown; next: unknown }> = {};
  for (const [k, v] of Object.entries(witnesses)) {
    wrapped[k] = (ps: unknown) => ({ observed: v, next: ps });
  }
  return wrapped;
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
async function handleRpc(method: string, params: any): Promise<unknown> {
  if (method === "openInApp") {
    const sdk = await getSdk();
    const target = params.target as RemoteNetworkTarget;
    const profile = params.profile as {
      id: string;
      name: string;
      kind: "seed" | "mnemonic";
      secret: string;
    };
    activeOrigin = String(params.origin ?? "").replace(/\/$/, "");
    activeProjectId = String(params.projectId ?? "");
    activeTarget = target;
    activeWalletId = profile.id;
    activeWalletName = profile.name;
    activeProofServerUrl =
      String(params.proofServerUrl ?? "").trim() ||
      target.proofServerUrl ||
      "http://127.0.0.1:6300";

    chainPromise = undefined;
    contracts.clear();
    if (walletHandle && typeof walletHandle.free === "function") {
      try {
        walletHandle.free();
      } catch {
        // ignore
      }
    }

    const presetName =
      target.id === "localdev" ||
      target.id === "preview" ||
      target.id === "preprod" ||
      target.id === "mainnet"
        ? target.id
        : undefined;
    const base = presetName ? sdk.networkPreset(presetName) : null;
    const indexerHttp = withProjectId(target.indexerUrl, target, activeProjectId);
    const nodeWs = withProjectId(target.nodeWsUrl, target, activeProjectId);

    const network = {
      ...(base ?? {}),
      name: target.id,
      indexerHttp,
      nodeWs,
      proofServerUrl: activeProofServerUrl,
      proofServerRemoteUrl: target.proofServerUrl ?? null,
      networkId: base?.networkId ?? resolveNetworkIdObj(sdk, target.networkId),
      chainKind: target.id,
    };

    const openOpts: Record<string, unknown> = {
      network,
      proofServerUrl: activeProofServerUrl,
    };
    if (profile.kind === "mnemonic") {
      openOpts.mnemonic = profile.secret.trim();
    } else {
      openOpts.seedHex = profile.secret.trim().replace(/^0x/i, "");
    }

    walletHandle = await sdk.ConnectedWallet.open(openOpts);
    return readSnapshot();
  }

  if (method === "sync") {
    if (!walletHandle) throw new Error("Wallet not connected.");
    await walletHandle.sync();
    return readSnapshot();
  }

  if (method === "snapshot") {
    return readSnapshot();
  }

  if (method === "sendTransfer") {
    if (!walletHandle) throw new Error("Wallet not connected.");
    const desired = [
      {
        kind: params.kind,
        type: "0".repeat(64),
        value: String(params.amount),
        recipient: String(params.recipient).trim(),
      },
    ];
    const txHex = (await walletHandle.makeTransfer(desired, true)) as string;
    await walletHandle.submitTransaction(txHex);
    await walletHandle.sync();
    return {
      txPrefix: txHex.slice(0, 64),
      snapshot: await readSnapshot(),
    };
  }

  if (method === "balanceUnsealedTransaction") {
    if (!walletHandle) throw new Error("Wallet not connected.");
    return await walletHandle.balanceUnsealedTransaction(params.txHex, params.payFees ?? true);
  }

  if (method === "submitTransaction") {
    if (!walletHandle) throw new Error("Wallet not connected.");
    await walletHandle.submitTransaction(params.txHex);
    return true;
  }

  if (method === "deployContract") {
    const sdk = await getSdk();
    const chain = await getChain();
    const surface = params.surface as ContractSurface;
    const artifact = await sdk.load(`${activeOrigin}${import.meta.env.BASE_URL}contracts/${surface.name}`, surface.name);
    const deployOpts: Record<string, unknown> = {};
    if (Array.isArray(params.args) && params.args.length > 0) {
      deployOpts.args = params.args.length === 1 ? params.args[0] : [...params.args];
    }
    if (params.privateState !== undefined && params.privateState !== null) {
      deployOpts.privateState = params.privateState;
    }
    const wits = wrapWitnesses(params.witnesses);
    if (wits) deployOpts.witnesses = wits;

    const handle = await chain.deploy(artifact, deployOpts);
    const rawState = await handle.state().catch(() => ({}));
    const ledger = (normalizeSdkValue(rawState) as Record<string, unknown>) ?? {};
    const address = String(handle.address);

    contracts.set(address, {
      contractName: surface.name,
      surface,
      handle,
      ledger,
      callCount: 0,
    });

    await walletHandle?.sync?.().catch(() => {});
    return {
      address,
      ledger,
      snapshot: await readSnapshot(),
    };
  }

  if (method === "joinContract") {
    const sdk = await getSdk();
    const chain = await getChain();
    const surface = params.surface as ContractSurface;
    const artifact = await sdk.load(`${activeOrigin}${import.meta.env.BASE_URL}contracts/${surface.name}`, surface.name);
    const cleanAddr = String(params.address).trim().replace(/^0x/i, "");
    const joinOpts: Record<string, unknown> = {};
    if (params.privateState !== undefined && params.privateState !== null) {
      joinOpts.privateState = params.privateState;
    }
    const wits = wrapWitnesses(params.witnesses);
    if (wits) joinOpts.witnesses = wits;

    const handle = await chain.join(artifact, cleanAddr, joinOpts);
    const rawState = await handle.state().catch(() => ({}));
    const ledger = (normalizeSdkValue(rawState) as Record<string, unknown>) ?? {};
    const address = String(handle.address);

    contracts.set(address, {
      contractName: surface.name,
      surface,
      handle,
      ledger,
      callCount: 0,
    });

    return { address, ledger };
  }

  if (method === "callCircuit") {
    const addr = String(params.address);
    const circuitName = String(params.circuitName);
    const args = Array.isArray(params.args) ? params.args : [];
    const entry = contracts.get(addr);
    if (!entry || !activeTarget) {
      throw new Error(`Contract ${addr} is not loaded in wallet worker.`);
    }

    const t0 = performance.now();
    const ledgerBefore = entry.ledger;
    try {
      const txFn = entry.handle.tx?.[circuitName];
      if (typeof txFn !== "function") {
        throw new Error(`Circuit "${circuitName}" not found on ${entry.contractName}`);
      }
      const receipt = await txFn(...args);
      const rawAfter = await entry.handle.state().catch(() => ({}));
      const ledgerAfter = (normalizeSdkValue(rawAfter) as Record<string, unknown>) ?? {};
      const durationMs = Math.max(1, Math.round(performance.now() - t0));

      await walletHandle?.sync?.().catch(() => {});
      entry.ledger = ledgerAfter;
      entry.callCount += 1;

      const blockHeight = Number(receipt.blockHeight ?? 0);
      const txHash = receipt.txHash ? String(receipt.txHash) : undefined;
      const traceLines = [
        `[REMOTE ${activeTarget.label}] ${entry.contractName}.${circuitName}()`,
        `  Contract: 0x${addr}`,
        `  Sender:   ${activeWalletName} (in-app worker)`,
        ...(txHash ? [`  Tx Hash:  ${txHash}`] : []),
        ...(blockHeight ? [`  Block:    #${blockHeight}`] : []),
        `  Prover:   ${activeProofServerUrl}`,
        `  Duration: ${durationMs}ms`,
        `  Result:   ${JSON.stringify(normalizeSdkValue(receipt.result ?? null))}`,
      ];

      const outcome: CallOutcome = {
        ok: true,
        simulated: false,
        contractName: entry.contractName,
        address: addr,
        circuit: circuitName,
        sender: activeWalletName,
        result: normalizeSdkValue(receipt.result),
        ledgerBefore,
        ledgerAfter,
        privateStateAfter: null,
        traceText: traceLines.join("\n"),
        traceEvents: [
          {
            index: 0,
            kind: "call",
            text: `${entry.contractName}.${circuitName}() → ${
              txHash ? `tx ${txHash.slice(0, 16)}… · block #${blockHeight}` : `block #${blockHeight}`
            }`,
          },
        ],
        dynamicLeaks: [],
        coverage: {
          circuitsHit: 1,
          circuitsTotal: entry.surface.circuits.length,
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

      return {
        outcome,
        ledger: ledgerAfter,
        callCount: entry.callCount,
        snapshot: await readSnapshot(),
      };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      const durationMs = Math.max(1, Math.round(performance.now() - t0));
      const outcome: CallOutcome = {
        ok: false,
        simulated: false,
        contractName: entry.contractName,
        address: addr,
        circuit: circuitName,
        sender: activeWalletName,
        error: msg,
        ledgerBefore,
        ledgerAfter: ledgerBefore,
        privateStateAfter: null,
        traceText: `[REMOTE ${activeTarget.label}] ${entry.contractName}.${circuitName}() FAILED\n  ${msg}`,
        traceEvents: [
          {
            index: 0,
            kind: "revert",
            text: `${entry.contractName}.${circuitName}() failed: ${msg}`,
          },
        ],
        dynamicLeaks: [],
        coverage: {
          circuitsHit: 0,
          circuitsTotal: entry.surface.circuits.length,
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
      return {
        outcome,
        ledger: ledgerBefore,
        callCount: entry.callCount,
        snapshot: await readSnapshot().catch(() => undefined),
      };
    }
  }

  if (method === "readState") {
    const entry = contracts.get(String(params.address));
    if (!entry) throw new Error("Contract not found in worker.");
    const raw = await entry.handle.state();
    entry.ledger = (normalizeSdkValue(raw) as Record<string, unknown>) ?? {};
    return entry.ledger;
  }

  if (method === "dispose") {
    contracts.clear();
    chainPromise = undefined;
    if (walletHandle && typeof walletHandle.free === "function") {
      try {
        walletHandle.free();
      } catch {
        // ignore
      }
    }
    walletHandle = undefined;
    return true;
  }

  throw new Error(`Unknown wallet worker method: ${method}`);
}

self.onmessage = (ev: MessageEvent<{ id: number; method: string; params: unknown }>) => {
  const { id, method, params } = ev.data;
  void handleRpc(method, params)
    .then((result) => {
      self.postMessage({ id, ok: true, result });
    })
    .catch((err: unknown) => {
      const message = err instanceof Error ? err.message : String(err);
      self.postMessage({ id, ok: false, error: message });
    });
};

export {};
