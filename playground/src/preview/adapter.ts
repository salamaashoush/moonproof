import { PREVIEW_BRIDGE_KEY, type PreviewAdapter } from "@barqjs/arc-playground";
import type { WalletTransport } from "@moonproof/wallet";

import type { MoonproofBridgeHost } from "../compact/moonproof-shim.ts";
import {
  type CallRequest,
  type DeployRequest,
  PLAYGROUND_STATE_KEY,
  type PlaygroundState,
} from "../compact/preview-sdk.ts";
import type { CallOutcome, DeployedSummary } from "../compact/protocol.ts";
import { SIGNING_METHODS, approveConnection, approveSigning } from "./approval.tsx";

/** What the preview reaches of the playground, beyond its simulator. */
export interface PreviewHost {
  /** The simulator, as tests and the preview's `@moonproof/wasm` see it. */
  readonly simulator: MoonproofBridgeHost;
  /** Reactive: what the preview reads without asking. */
  state(): PlaygroundState;
  /** Reactive: the network the dApp should connect to, as `virtual:moonproof/network` gives it. */
  network(): PreviewNetwork;
  /** A contract deployed on the live network through the playground's wallet session. */
  deployLive(request: DeployRequest): Promise<DeployedSummary>;
  callLive(request: CallRequest): Promise<CallOutcome>;
  ledgerLive(address: string): Promise<Record<string, unknown>>;
  /** The playground's own wallet, connected on `networkId`. */
  wallet(networkId: string): Promise<WalletTransport>;
  /** The name the reader knows the signing wallet by: an account, an in-app wallet. */
  walletName(): string;
  /** Where the preview runs, as a request names its page. */
  readonly origin: string;
  /** A compiled contract's artifact as the playground serves it: `/contracts/counter/contract.mpir`. */
  artifact(path: string): Promise<Response>;
}

export interface PreviewNetwork {
  /** `simulator`, or the live network's id: `preview`, `preprod`. */
  id: string;
  label: string;
}

/** The key the playground's wallet is announced under on `window.midnight`, as an extension would be. */
export const PLAYGROUND_WALLET_KEY = "moonproof-playground";

/**
 * The page's wallet: a DApp Connector provider on `window.midnight`, put there
 * as a browser extension does, whose connected API forwards every method to
 * the playground's wallet. Approvals stay in the playground, out of the
 * page's reach.
 */
const WALLET_PROVIDER = `const bridge = globalThis[Symbol.for(${JSON.stringify(PREVIEW_BRIDGE_KEY)})];

const provider = {
  name: "Moonproof Playground Wallet",
  rdns: "com.moonproof.playground",
  apiVersion: "4.1.0",
  async connect(networkId: string) {
    const methods = (await bridge.call("wallet.connect", networkId)) as string[];
    return Object.fromEntries(
      methods.map((method) => [method, (...args: unknown[]) => bridge.call("wallet.call", { method, args })]),
    );
  },
};
const scope = window as unknown as { midnight?: Record<string, unknown> };
scope.midnight = { ...scope.midnight, ${JSON.stringify(PLAYGROUND_WALLET_KEY)}: provider };
`;

function stateProvider(state: PlaygroundState): string {
  const json = JSON.stringify(state, (_key, value: unknown) =>
    typeof value === "bigint" ? value.toString() : value,
  );
  return `globalThis[Symbol.for(${JSON.stringify(PLAYGROUND_STATE_KEY)})] = ${json};
import.meta.hot?.accept();
`;
}

function networkModule(network: PreviewNetwork): string {
  return `export const network: { id: string; label: string } = ${JSON.stringify(network)};\n`;
}

/**
 * The Moonproof playground's bridges into its dApp preview. The dApp's
 * `@moonproof/wasm` (a host package) deploys and calls through `moonproof.*`
 * services into the playground's simulator, or its live wallet session; a
 * state provider keeps what the SDK reads synchronously on the page and is
 * updated in place when it changes; the wallet provider puts the playground's
 * wallet on `window.midnight`; and `/contracts/` is the playground's own
 * compiled artifacts.
 */
export function moonproofPreviewAdapter(host: PreviewHost): PreviewAdapter {
  const sim = host.simulator;
  let transport: WalletTransport | undefined;
  let connectedOn: string | undefined;

  function context() {
    return { origin: host.origin, network: host.network().label, wallet: host.walletName() };
  }

  function connected(): WalletTransport {
    if (transport === undefined) throw new Error("The dApp has not connected the wallet.");
    return transport;
  }

  return {
    providers: ["virtual:moonproof/state", "virtual:moonproof/wallet"],
    env: () => ({
      "virtual:moonproof/state": stateProvider(host.state()),
      "virtual:moonproof/wallet": WALLET_PROVIDER,
      "virtual:moonproof/network": networkModule(host.network()),
    }),
    routes: [{ prefix: "/contracts/", handle: (request) => host.artifact(new URL(request.url).pathname) }],
    services: {
      "moonproof.deploy": (args) => {
        const request = args as DeployRequest;
        return request.live
          ? host.deployLive(request)
          : sim.deploy(
              request.contractName,
              request.sender,
              request.args,
              request.privateState,
              request.witnesses,
            );
      },
      "moonproof.call": (args) => {
        const request = args as CallRequest;
        if (request.live) return host.callLive(request);
        return sim.callCircuit(request.address, request.circuitName, request.sender, request.args, {
          ...(request.witnesses === undefined ? {} : { witnesses: request.witnesses }),
          ...(request.privateState === undefined ? {} : { privateState: request.privateState }),
          ...(request.simulate === undefined ? {} : { simulate: request.simulate }),
        });
      },
      "moonproof.ledger": (args) => {
        const { live, address } = args as { live: boolean; address: string };
        return live ? host.ledgerLive(address) : sim.readLedger(address);
      },
      "moonproof.privateState": (args) => {
        const { address, account } = args as { address: string; account: string };
        return sim.readPrivateState(address, account);
      },
      "moonproof.fund": (args) => {
        const { name, night, dust } = args as { name: string; night: number; dust: number };
        return sim.fundAccount(name, night, dust);
      },
      "moonproof.warp": (args) => sim.warp(args as number),
      "moonproof.snapshot": (args) => sim.snapshot(args as string | undefined),
      "moonproof.revert": (args) => sim.revertSnapshot(args as number),
      "wallet.connect": async (args) => {
        const networkId = String(args);
        if (connectedOn !== networkId && !(await approveConnection(context()))) {
          throw new Error("The connection was refused.");
        }
        transport = await host.wallet(networkId);
        connectedOn = networkId;
        const methods: string[] = [];
        for (const [name, value] of Object.entries(transport)) {
          if (typeof value === "function" && name !== "close") methods.push(name);
        }
        return methods;
      },
      "wallet.call": async (args) => {
        const { method, args: params } = args as { method: string; args: unknown[] };
        const wallet = connected();
        const target = wallet as unknown as Record<string, (...given: unknown[]) => unknown>;
        const run = target[method];
        if (typeof run !== "function") throw new Error(`The wallet has no method ${method}().`);
        if (SIGNING_METHODS.has(method)) {
          const dust = method.startsWith("balance")
            ? await wallet.getDustBalance().then((d) => d.balance, () => undefined)
            : undefined;
          if (!(await approveSigning(context(), method, params, dust))) {
            throw new Error(`${method}() was refused.`);
          }
        }
        return run.apply(target, params);
      },
    },
  };
}
