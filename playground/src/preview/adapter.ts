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
  /**
   * Reactive: the network the dApp should connect to, as
   * `import.meta.env.VITE_MIDNIGHT_NETWORK`: a dApp `moonproof init` made
   * reads it there, from its `.env` under Vite.
   */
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


/** The tests' service answering what the state provider gives a page: `PlaygroundState`. */
export const TEST_STATE = "moonproof.testState";

/**
 * `@moonproof/node/test` as a test in the preview imports it, on the
 * preview's runner: each test gets the playground's simulator as `chain`,
 * taken back to where it was once the test is over, `deploy` from it, the
 * development accounts `alice` to `eve`, and the Midnight matchers.
 * `@moonproof/test` is that module again, as the published package is.
 *
 * The state `@moonproof/wasm` reads is asked for as each test starts rather
 * than imported from the state provider: that module changes with every
 * deploy, and a worker that loaded it starts over instead of taking the change.
 */
const TEST_MODULE = `import { NIGHT, simulator } from "@moonproof/wasm";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test as base } from "vitest";

interface Bridge { call(service: string, args?: unknown): Promise<unknown> }

const scope = globalThis as unknown as Record<symbol, unknown>;
const bridge = scope[Symbol.for(${JSON.stringify(PREVIEW_BRIDGE_KEY)})] as Bridge;

interface Receipt {
  exposes?: (secret: unknown) => boolean | Promise<boolean>;
  emitted?: (kind: string | number) => boolean;
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

expect.extend({
  async toRevert(received: unknown, reason?: string | RegExp) {
    let thrown: unknown;
    let reverted = false;
    try {
      await (typeof received === "function" ? (received as () => unknown)() : received);
    } catch (error) {
      reverted = true;
      thrown = error;
    }
    const said = reverted ? messageOf(thrown) : "";
    const matched =
      reason === undefined || (typeof reason === "string" ? said.includes(reason) : reason.test(said));
    return {
      pass: reverted && matched,
      message: () =>
        !reverted
          ? \`expected the call to revert\${reason === undefined ? "" : \` with \${String(reason)}\`}, but it succeeded\`
          : \`expected the call \${this.isNot ? "not " : ""}to revert with \${String(reason)}, but it reverted with "\${said}"\`,
    };
  },
  async toExpose(received: unknown, secret: unknown) {
    const target = (await received) as Receipt | undefined;
    if (typeof target?.exposes !== "function") {
      return { pass: false, message: () => "toExpose() takes a receipt or a contract" };
    }
    const exposed = await target.exposes(secret);
    return {
      pass: exposed,
      message: () => \`expected the public state or output \${this.isNot ? "not " : ""}to expose \${String(secret)}\`,
    };
  },
  async toEmit(received: unknown, kind: string | number) {
    const target = (await received) as Receipt | undefined;
    if (typeof target?.emitted !== "function") {
      return { pass: false, message: () => "toEmit() takes a receipt" };
    }
    return {
      pass: target.emitted(kind),
      message: () => \`expected the receipt \${this.isNot ? "not " : ""}to emit \${String(kind)}\`,
    };
  },
});

type Use = (value: unknown) => Promise<void>;
type Chain = ReturnType<typeof simulator>;

export const test = base.extend({
  chain: async (_context: unknown, use: Use) => {
    scope[Symbol.for(${JSON.stringify(PLAYGROUND_STATE_KEY)})] = await bridge.call(${JSON.stringify(TEST_STATE)});
    const chain = simulator();
    const snapshot = await chain.snapshot();
    try {
      await use(chain);
    } finally {
      await chain.revert(snapshot);
    }
  },
  deploy: async ({ chain }: { chain: Chain }, use: Use) => use(chain.deploy),
  alice: async ({ chain }: { chain: Chain }, use: Use) => use(chain.account("alice")),
  bob: async ({ chain }: { chain: Chain }, use: Use) => use(chain.account("bob")),
  carol: async ({ chain }: { chain: Chain }, use: Use) => use(chain.account("carol")),
  dave: async ({ chain }: { chain: Chain }, use: Use) => use(chain.account("dave")),
  eve: async ({ chain }: { chain: Chain }, use: Use) => use(chain.account("eve")),
});
export const it = test;
export { NIGHT, afterAll, afterEach, beforeAll, beforeEach, describe, expect };
`;

/**
 * The Moonproof playground's bridges into its dApp preview. The dApp's
 * `@moonproof/wasm` (a host package) deploys and calls through `moonproof.*`
 * services into the playground's simulator, or its live wallet session; a
 * state provider keeps what the SDK reads synchronously on the page and is
 * updated in place when it changes; the wallet provider puts the playground's
 * wallet on `window.midnight`; and `/contracts/` is the playground's own
 * compiled artifacts.
 */
export function moonproofPreviewAdapter(given: () => PreviewHost): PreviewAdapter {
  let transport: WalletTransport | undefined;
  let connectedOn: string | undefined;

  function context() {
    const host = given();
    return { origin: host.origin, network: host.network().label, wallet: host.walletName() };
  }

  function connected(): WalletTransport {
    if (transport === undefined) throw new Error("The dApp has not connected the wallet.");
    return transport;
  }

  return {
    providers: ["virtual:moonproof/state", "virtual:moonproof/wallet"],
    env: () => ({
      "virtual:moonproof/state": stateProvider(given().state()),
      "virtual:moonproof/wallet": WALLET_PROVIDER,
      "@moonproof/node/test": TEST_MODULE,
      "@moonproof/test": 'export * from "@moonproof/node/test";\n',
      // The specifier `moonproof test` binds for a project's tests.
      "moonproof/test": 'export * from "@moonproof/node/test";\n',
    }),
    importMetaEnv: () => ({ VITE_MIDNIGHT_NETWORK: given().network().id }),
    routes: [{ prefix: "/contracts/", handle: (request) => given().artifact(new URL(request.url).pathname) }],
    services: {
      "moonproof.deploy": (args) => {
        const request = args as DeployRequest;
        return request.live
          ? given().deployLive(request)
          : given().simulator.deploy(
              request.contractName,
              request.sender,
              request.args,
              request.privateState,
              request.witnesses,
            );
      },
      "moonproof.call": (args) => {
        const request = args as CallRequest;
        if (request.live) return given().callLive(request);
        return given().simulator.callCircuit(request.address, request.circuitName, request.sender, request.args, {
          ...(request.witnesses === undefined ? {} : { witnesses: request.witnesses }),
          ...(request.privateState === undefined ? {} : { privateState: request.privateState }),
          ...(request.simulate === undefined ? {} : { simulate: request.simulate }),
        });
      },
      "moonproof.ledger": (args) => {
        const { live, address } = args as { live: boolean; address: string };
        return live ? given().ledgerLive(address) : given().simulator.readLedger(address);
      },
      "moonproof.privateState": (args) => {
        const { address, account } = args as { address: string; account: string };
        return given().simulator.readPrivateState(address, account);
      },
      "moonproof.fund": (args) => {
        const { name, night, dust } = args as { name: string; night: number; dust: number };
        return given().simulator.fundAccount(name, night, dust);
      },
      "moonproof.warp": (args) => given().simulator.warp(args as number),
      "moonproof.snapshot": (args) => given().simulator.snapshot(args as string | undefined),
      "moonproof.revert": (args) => given().simulator.revertSnapshot(args as number),
      "wallet.connect": async (args) => {
        const networkId = String(args);
        if (connectedOn !== networkId && !(await approveConnection(context()))) {
          throw new Error("The connection was refused.");
        }
        transport = await given().wallet(networkId);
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
