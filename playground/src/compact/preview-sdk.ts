/**
 * `@moonproof/wasm` as a dApp in the playground's preview imports it: the
 * simulator module of `moonproof-shim.ts`, run inside the preview, whose
 * state-changing calls are services of the playground, so deploys and calls
 * land in the playground's own simulator, ledger and run log. What it reads
 * synchronously (accounts, compiled contracts, the network) is the snapshot
 * the playground's state provider keeps on the page.
 *
 * This file and the shim are served into the preview as they are, so they
 * import nothing at run time.
 */
import type { PreviewBridge } from "@barqjs/arc-playground";

import { type MoonproofBridgeHost, createMoonproofNodeModule } from "./moonproof-shim.ts";
import type {
  CallOutcome,
  ContractSurface,
  DeployedSummary,
  DevAccount,
  NetworkStateInfo,
} from "./protocol.ts";

/** The global the state provider keeps `PlaygroundState` under: `Symbol.for(PLAYGROUND_STATE_KEY)`. */
export const PLAYGROUND_STATE_KEY = "moonproof:playground-state";

/** What the preview reads of the playground without asking it. */
export interface PlaygroundState {
  /** `local` for the in-browser simulator, `remote` for a live network through the wallet. */
  readonly kind: "local" | "remote";
  readonly activeAccount: string;
  readonly accounts: readonly DevAccount[];
  readonly network: NetworkStateInfo | undefined;
  readonly compiled: readonly ContractSurface[];
}

/** The arguments of the `moonproof.deploy` service. */
export interface DeployRequest {
  live: boolean;
  contractName: string;
  sender: string;
  args: readonly unknown[];
  privateState: unknown;
  witnesses: Record<string, unknown>;
}

/** The arguments of the `moonproof.call` service. */
export interface CallRequest {
  live: boolean;
  address: string;
  circuitName: string;
  sender: string;
  args: readonly unknown[];
  witnesses?: Record<string, unknown>;
  privateState?: unknown;
  simulate?: boolean;
}

const scope = globalThis as unknown as Record<symbol, unknown>;
const bridge = scope[Symbol.for("barq-preview:bridge")] as PreviewBridge | undefined;

function state(): PlaygroundState {
  const found = scope[Symbol.for(PLAYGROUND_STATE_KEY)] as PlaygroundState | undefined;
  if (found === undefined) {
    throw new Error("@moonproof/wasm runs here only in a Moonproof playground's preview.");
  }
  return found;
}

function call<T>(service: string, args?: unknown): Promise<T> {
  if (bridge === undefined) {
    return Promise.reject(new Error("This page is not connected to a Moonproof playground."));
  }
  return bridge.call(service, args) as Promise<T>;
}

function hostOf(live: boolean): MoonproofBridgeHost {
  return {
    getActiveAccount: () => state().activeAccount,
    getAccounts: () => state().accounts,
    getNetwork: () => state().network,
    getCompiled: () => state().compiled,
    deploy: (contractName, sender, args, privateState, witnesses) =>
      call<DeployedSummary>("moonproof.deploy", {
        live,
        contractName,
        sender,
        args,
        privateState,
        witnesses,
      } satisfies DeployRequest),
    callCircuit: (address, circuitName, sender, args, options) =>
      call<CallOutcome>("moonproof.call", {
        live,
        address,
        circuitName,
        sender,
        args,
        ...options,
      } satisfies CallRequest),
    readLedger: (address) => call("moonproof.ledger", { live, address }),
    readPrivateState: (address, account) => call("moonproof.privateState", { address, account }),
    fundAccount: (name, night, dust) => call("moonproof.fund", { name, night, dust }),
    warp: (deltaSecs) => call("moonproof.warp", deltaSecs),
    snapshot: (label) => call("moonproof.snapshot", label),
    revertSnapshot: (id) => call("moonproof.revert", id),
  };
}

const simulated = createMoonproofNodeModule(hostOf(false));
const live = createMoonproofNodeModule(hostOf(true));

export const { NIGHT, Artifact, Contract, Receipt, Chain, load, simulator } = simulated;

/**
 * The chain the connected wallet is on: the playground's simulator, or the
 * live network it is connected to, where the playground proves and submits
 * through its own wallet session.
 */
export function connect(): ReturnType<typeof simulated.simulator> {
  return state().kind === "local" ? simulated.simulator() : live.simulator();
}
