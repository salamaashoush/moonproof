---
title: TypeScript, Node & Browser WASM
description: Test Midnight contracts with @moonproof/node and @moonproof/test (Bun & Vitest), run live ZKIR v3.2 checks, ES await using witness scopes, state diffs, privacy audits, invariant fuzzing, and build web dApps with @moonproof/wasm, @moonproof/wallet, @moonproof/wallet-ui, and @moonproof/react.
---

# TypeScript, Node & Browser WASM

Moonproof ships a modular npm ecosystem covering native Bun/Node execution, declarative contract testing, browser WebAssembly, local/remote proving, headless wallet discovery, and React UI bindings.

## Package Ecosystem

| Package | Runtime | Purpose |
| --- | --- | --- |
| **`@moonproof/node`** | Bun / Node.js | Native NAPI-RS addon exposing `simulator()`, `connect()`, `load()`, `Artifact`, `Chain`, `Contract`, dynamic witnesses, state diffs, privacy audit, 5D profiler, and `beginInvariants`. |
| **`@moonproof/test`** *(also `moonproof/test`)* | Bun Test / Vitest | Typed test fixtures (`chain`, `deploy`, `alice`..`eve`), scoped helpers (`withSnapshot`, `withWitness`, `scopedWitness`, `withPrank`), fluent `invariants(chain)`, and custom matchers. |
| **`@moonproof/wasm`** | Browsers, Web Workers, Deno | Zero-native-addon WebAssembly bindings for contracts, in-browser simulator, indexer client, and HD wallet. |
| **`@moonproof/runtime`** | Browser & Node | Lightweight Compact runtime imported by generated TypeScript bindings (dual NAPI-RS + `./wasm` exports: `IrExecutable`, `ContractStateHandle`, `ContractRuntimeState`, `Witnesses`) — strictly isolated from toolchain crates and kept under an **800 KiB gzipped** WASM budget. |
| **`@moonproof/sdk`** | Node / Bun / Browser | Drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` (`httpClientProofProvider`, `httpClientProvingProvider`, `localProofProvider`, `localProvingProvider`, `cliProofProvider`, `appProofProvider`, `FallbackProofProvider`, `LocalProofProvider`) plus `connectWallet`. |
| **`@moonproof/midnight-js-provider`** | Browser / Node | CAIP-372 / `@midnight-ntwrk/dapp-connector-api` **v4.1.0** wallet shim (`API_VERSION`, `moonproofMidnightProvider()`, `connectedAPI()`, `installWindowMidnight()`) adapting Moonproof Wallet transports for existing Midnight.js apps. |
| **`@moonproof/wallet`** | Universal (zero `node:*`) | Headless CAIP-372 `window.midnight` discovery, `MidnightWalletRegistry` (9 built-in adapters by default), and `InjectedTransport` / `LoopbackTransport` / `DeepLinkTransport`. |
| **`@moonproof/wallet-ui`** | Browser | Framework-agnostic Shadow DOM `ConnectDialog`, `AccountPicker`, `mountConnectDialog`, `mountAccountPicker`, and theme presets. |
| **`@moonproof/react`** | React 18/19 | `MoonproofProvider`, `useMoonproof`, `useWallet`, `useWallets`, `useBalances`, `ConnectButton`, and `ConnectModal`. |

## Simulator Testing with `@moonproof/test`

Scaffolded TypeScript projects (`moonproof init my-app --language typescript`) run Bun Test or Vitest automatically through `moonproof test` with typed fixtures generated from your compiled `contract.mpir` (`MoonIr`). `@moonproof/test` re-exports `@moonproof/node/test` and is auto-injected under the `moonproof/test` specifier when running via `moonproof test`. For a ready-to-run React + Vite + Wallet + WASM web dApp, pass `--template react` (`moonproof init my-dapp --language typescript --template react`).

### Basic Fixture & Account Impersonation

```ts title="tests/counter.test.ts"
import { test, expect } from "@moonproof/test";

test("increment advances the round", async ({ deploy, bob }) => {
  const counter = await deploy("counter");
  expect(await counter.ledger.round()).toBe(0n);

  await counter.as(bob).increment();
  expect(await counter.ledger.round()).toBe(1n);
});
```

Run with deep IR coverage, privacy auditing, or a live network without changing test code:

```bash title="Terminal"
moonproof test --coverage --privacy-audit=fail
moonproof test --chain localdev --wallet dev
```

### Live ZKIR v3.2 Verification

Enable live ZKIR v3.2 constraint checking on the simulator and assert with `toPassZkirCheck()`:

```ts title="tests/zkir.test.ts"
import { test, expect } from "@moonproof/test";

test("live zkirCheck verifies direct and cross-contract calls", async ({ chain, deploy }) => {
  chain.setZkirCheck(true);

  const adder = await deploy("adder");
  const caller = await deploy("adder_caller", { args: adder });

  const direct = await adder.tx.add(5);
  await expect(direct).toPassZkirCheck();
  expect(direct.zkirReports).toHaveLength(1);

  // Verifies both `adder_caller::add` and callee `adder::add`.
  const cross = await caller.tx.add(7);
  await expect(cross).toPassZkirCheck();
  expect(cross.zkirReports).toHaveLength(2);
});
```

### Layered Dynamic Witnesses (`withWitness` & ES `await using`)

Override witnesses dynamically per call, script FIFO sequences, rotate private state, inspect `witnessCalls()`, or use native ES Explicit Resource Management (`Symbol.asyncDispose`) with `scopedWitness`:

```ts title="tests/witnesses.test.ts"
import { test, expect, withWitness, scopedWitness } from "@moonproof/test";

test("layered witnesses with closure and await using scopes", async ({ deploy }) => {
  const localCount = (count: number) => ({ observed: count, next: count + 1 });
  const reg = await deploy("registry", { privateState: 10, witnesses: { localCount } });

  // Fallback host callback runs and is logged.
  expect(await reg.incrementBy(2)).toBe(10n);
  expect((await reg.witnessCalls())[0].observed).toBe(10n);

  // Explicit override, state rotation, and FIFO sequence.
  await reg.setWitnessWithState("localCount", 888, 50);
  await reg.setWitnessSequence("localCount", [100, 200]);
  await reg.removeWitness("localCount");

  // Closure-scoped override (always reverts in `finally`).
  const inside = await withWitness(reg, { localCount: 4242 }, async () => reg.incrementBy(1));
  expect(inside).toBe(4242n);

  // ES `await using` guard (`Symbol.asyncDispose`) reverts automatically on block exit.
  {
    await using _guard = await scopedWitness(reg, { localCount: 9001 });
    expect(await reg.incrementBy(1)).toBe(9001n);
  }

  // Back to fallback callback using rotated private state (50 -> 51).
  expect(await reg.incrementBy(1)).toBe(50n);
});
```

### Structured State Diffs, Privacy Audits, Cheatcodes & 5D Profiling

```ts title="tests/simulator-suite.test.ts"
import { test, expect, withPrank, withSnapshot } from "@moonproof/test";
import { NIGHT } from "@moonproof/node";

test("state diffs, privacy audit, cheatcodes, and 5D profiler", async ({ chain, deploy, bob }) => {
  const baseline = await chain.snapshot();

  const counter = await deploy("counter");
  const incRes = await counter.txWithDiff.increment();
  await expect(incRes).toChangeState("round", { kind: "modified", before: "0", after: "1" });

  // Diff across a snapshot window and inspect every deployed ledger.
  const since = await chain.diffSince(baseline);
  await expect(since).toChangeState("round", { kind: "added", after: 1n });
  const ledgers = await chain.inspectAllLedgers();
  expect(ledgers.find((l) => l.contractName === "counter")?.fields.round).toBe("1");

  // Static MP001-MP005 privacy audit on artifacts or deployed contracts.
  const report = await counter.audit();
  expect(report.clean).toBe(true);
  await counter.assertPrivacyClean();
  await expect(counter).toPassPrivacyAudit();

  // Cheatcodes: warp, deal, prank, withPrank, and withSnapshot.
  const unlockAt = (await chain.now()) + 3600;
  await chain.warp(BigInt(unlockAt + 1));
  await chain.deal(bob, 300n, NIGHT);

  await withPrank(chain, bob, async () => {
    // All calls in this scope execute with `bob` as the caller.
  });

  const roundInside = await withSnapshot(chain, async () => {
    await counter.increment();
    return await counter.ledger.round();
  });
  expect(roundInside).toBe(2n);
  expect(await counter.ledger.round()).toBe(1n);

  // 5D profiler summary, Markdown table, JSON, and reset.
  console.log(await chain.profilerTable());
  const summary = await chain.profilerSummary();
  expect(summary.length).toBeGreaterThan(0);
  await chain.resetProfiler();
});
```

### Stateful Invariant Fuzzing

```ts title="tests/invariants.test.ts"
import { test, expect, invariants } from "@moonproof/test";

test("counter invariant fuzzing with shrinking", async ({ chain, deploy }) => {
  const counter = await deploy("counter");

  const report = await invariants(chain)
    .action("increment", 4, async (seed) => {
      await counter.increment();
      return `seed=${seed}`;
    })
    .invariant("round_bounded", async () => {
      const round = await counter.ledger.round();
      if (round > 500n) {
        return `unexpected round ${round}`;
      }
    })
    .run({ runs: 32, depth: 16, seed: 0xcafe_0001n, shrinkBudget: 64 });

  await expect(report).toHoldAllInvariants();
});
```

### Custom Matchers Reference (`@moonproof/test`)

All matchers work on both Bun Test and Vitest with `.not` negation support:

| Matcher | Accepted Input | What It Asserts |
| --- | --- | --- |
| `toPassZkirCheck()` | `Receipt`, `{ receipt, diffs }`, or `ZkirCheckReport[]` | At least one live ZKIR v3.2 verification report exists and every frame passed with valid `k` and `instructionCount`. |
| `toPassPrivacyAudit()` | `Contract`, `Artifact`, or `StaticAuditReport` | Static `MP001`–`MP005` privacy audit returned `clean === true` with zero medium/high findings. |
| `toChangeState(field, expected?)` | `Receipt`, `{ receipt, diffs }`, or `ContractStateDiff[]` | Ledger `field` changed (optionally matching exact value, `RegExp`, or `{ kind, before, after }`). |
| `toHoldAllInvariants()` | `InvariantReport` | Stateful invariant campaign passed across every run and step; prints the shrunk counterexample and state diffs on failure. |
| `toRevert(reason?)` | Circuit call `Promise` | Call rejected, optionally matching assertion `reason` string or `RegExp`. |
| `toChangeBalance(holder, delta, token?)` | `Receipt` | Holder's balance of `token` (`NIGHT` by default) moved by `delta`. |
| `toExpose(secret)` | `Contract` or `Receipt` | `secret` bytes/string/integer appeared in public ledger state or on-chain transcript. |
| `toEmit(kindOrTag)` | `Receipt` | Call emitted an event of the given standard-library kind or numeric tag. |

## Drop-In Proving Providers (`@moonproof/sdk`) & Wallet Connector Shim (`@moonproof/midnight-js-provider`)

### Proving Factories (`@moonproof/sdk`)

`@moonproof/sdk` provides drop-in proving factories covering remote HTTP proof servers, native in-process Rust Halo2 proving, CLI subprocess proving, deep-link app proving, and resilient fallback composition.

- **HTTP proof server:** `httpClientProofProvider(url, zkConfigProvider)` and `httpClientProvingProvider(url, zkConfigProvider)`.
- **Local native Rust Halo2 prover:** `localProofProvider(zkConfigProvider)`, `localProvingProvider(zkConfigProvider)`, and `LocalProofProvider` (with `fetchSrs(k)`, `getCircuitInfo(zkirJson)`, and `getCircuitK(zkirJson)` for SRS pre-fetching and circuit inspection).
- **CLI subprocess & desktop app provers:** `cliProofProvider(zkConfigProvider, options?)` shells out to `moonproof` with no NAPI link required, and `appProofProvider(zkConfigProvider, options?)` launches Moonproof Wallet via deep link.
- **Fallback composition:** `new FallbackProofProvider(primary, fallback)` tries `primary` first and falls back to `fallback` on failure (compose nested `FallbackProofProvider` instances if you need more than two providers).

```ts title="src/prover.ts"
import {
  FallbackProofProvider,
  LocalProofProvider,
  appProofProvider,
  cliProofProvider,
  createProofProvider,
  httpClientProofProvider,
  httpClientProvingProvider,
  localProofProvider,
  localProvingProvider,
} from "@moonproof/sdk";

// Pre-fetch SRS parameters or inspect circuit k before proving locally.
const local = new LocalProofProvider({ zkConfigProvider });
await local.fetchSrs(14);
const k = local.getCircuitK(zkirJson);
const info = local.getCircuitInfo(zkirJson);

// Local native Rust Halo2 prover first, automatic fallback to remote HTTP proof server.
const provingProvider = new FallbackProofProvider(
  localProvingProvider(zkConfigProvider),
  httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider),
);
const proofProvider = createProofProvider(provingProvider);

// Standalone transaction-level factories are also one-liners:
const httpOnly = httpClientProofProvider("http://127.0.0.1:6300", zkConfigProvider);
const localOnly = localProofProvider(zkConfigProvider);
const cliOnly = cliProofProvider(zkConfigProvider);
const appOnly = appProofProvider(zkConfigProvider);
```

### CAIP-372 / `@midnight-ntwrk/dapp-connector-api` v4.1.0 Wallet Shim (`@moonproof/midnight-js-provider`)

`@moonproof/midnight-js-provider` adapts any Moonproof `WalletTransport` into the standard `@midnight-ntwrk/dapp-connector-api` **v4.1.0** (`API_VERSION === "4.1.0"`) `InitialAPI` + `ConnectedAPI` surface (`moonproofMidnightProvider()`, `connectedAPI()`, and `installWindowMidnight()`), letting existing Midnight.js dApps plug in Moonproof Wallet with no contract-layer rewrite:

```ts title="src/midnight-js-wallet.ts"
import {
  API_VERSION,
  connectedAPI,
  installWindowMidnight,
  moonproofMidnightProvider,
} from "@moonproof/midnight-js-provider";

// Option 1: Replace `window.midnight["lace-mn"]` directly in an existing Midnight.js app.
const initial = await moonproofMidnightProvider({
  networkId: "preview",
  deepLinkCallback: "https://my-dapp.example/wallet-callback",
});
console.log(initial.apiVersion === API_VERSION); // "4.1.0"

const api = await initial.connect("preview");
const { unshieldedAddress } = await api.getUnshieldedAddress();

// Option 2: Register on `window.midnight["moonproof"]` per CAIP-372,
// or wrap an already-open `WalletTransport` with `connectedAPI(transport, "preview")`.
await installWindowMidnight({ networkId: "preview" });
```

## Browser, Web Worker, Deno & React Ecosystem

### In-Browser Simulator, Indexer Streams & HD Wallet (`@moonproof/wasm`)

`@moonproof/wasm` compiles Moonproof's core to WebAssembly for browsers, Web Workers, and Deno with zero native Node addons:

- **Initialization & Artifacts:** Await `ready` before synchronous calls if needed, load contracts from HTTP with `load(url)`, or construct in-memory artifacts directly with `Artifact.fromBytes(name, mpirBytes, verifierKeys)`.
- **Live Wallet Connection:** `connect(wallet, options)` connects any CAIP-372 wallet connector (or `ConnectedWallet`) to a live Midnight network with configurable `privateState` persistence (`"memory"`, `"localStorage"`, `"sessionStorage"`, or a custom Web Storage adapter).
- **Indexer Queries & 9 WebSocket Subscription Streams:** `IndexerClient` plus async-iterable (`for await`) streams covering `BlockStream`, `ContractActionStream`, `DustGenerationsStream`, `DustLedgerEventStream`, `DustNullifierStream`, `ShieldedNullifierStream`, `ShieldedTxStream`, `UnshieldedTxStream`, and `ZswapLedgerEventStream`.
- **In-Browser HD Wallet & Network Helpers:** Full client-side `HdWallet`, `Wallet`, `ConnectedWallet`, `MidnightBech32m`, and `networkPreset(...)` utilities.

```ts title="src/browser-app.ts"
import {
  Artifact,
  ConnectedWallet,
  HdWallet,
  IndexerClient,
  MidnightBech32m,
  Wallet,
  connect,
  load,
  networkPreset,
  openBlockSubscription,
  ready,
  simulator,
} from "@moonproof/wasm";

await ready;

// 1. In-page simulator (load over HTTP or construct from bytes).
const sim = simulator();
const artifact = await load("/contracts/counter");
const counter = await sim.deploy(artifact);
await counter.tx.increment();
console.log(await counter.ledger.round()); // 1n

// 2. Connect a browser wallet with `localStorage` private-state persistence.
const liveChain = await connect(walletConnector, {
  privateState: "localStorage",
  proofServerUrl: "http://127.0.0.1:6300",
});

// 3. Query or stream live Midnight indexer events over WebSocket.
const preset = networkPreset("preview");
const indexer = new IndexerClient(preset.indexerHttp);
const blocks = await openBlockSubscription(preset.indexerHttp);
for await (const tick of blocks) {
  console.log("block", tick.height, tick.hash);
  break;
}
```

:::info Simulator Feature Parity Note (`@moonproof/node` vs `@moonproof/wasm`)
`@moonproof/wasm` supports core in-browser contract execution (`deploy`, `join`, `call`, `tx`, `ledger`, `batch`, `fund`, `balance`, `now`, `advance`, `snapshot`, `revert`). Advanced simulator testing extensions (`setZkirCheck`, `warp`, `deal`, `prank`, `diffSince`, `profiler*`, `beginInvariants`, dynamic witnesses, and `staticAudit`) are currently exposed on `@moonproof/node` (NAPI-RS).
:::

#### Vite Configuration

`@moonproof/wasm` uses top-level `await` for WebAssembly instantiation. In **Vite 6+**, set `build.target` to `"esnext"` and exclude `@moonproof/wasm` from dependency pre-bundling so Vite preserves the `.wasm` asset and top-level `await`:

```ts title="vite.config.ts"
import { defineConfig } from "vite";

export default defineConfig({
  build: { target: "esnext" },
  optimizeDeps: { exclude: ["@moonproof/wasm"] },
});
```

To scaffold a pre-configured React + Vite + Wallet + `@moonproof/wasm` project in one command, run:

```bash title="Terminal"
moonproof init my-dapp --language typescript --template react
```

### Compact Runtime Package (`@moonproof/runtime`)

Generated TypeScript contract bindings import `@moonproof/runtime`, which provides dual NAPI-RS (Node/Bun) and `./wasm` (browser) exports for `IrExecutable`, `ContractStateHandle`, `ContractRuntimeState`, and `Witnesses`. It is built under `[profile.wasm]` + `wasm-opt -Oz` with CI-enforced NAPI/WASM parity and an **`800 KiB` gzipped** WASM bundle ceiling (`819,200` bytes).

### Wallet Discovery, Shadow DOM UI & React Hooks (`@moonproof/wallet`, `@moonproof/wallet-ui`, `@moonproof/react`)

- **`@moonproof/wallet`** has zero `node:*` imports and implements CAIP-372 `window.midnight` discovery, `MidnightWalletRegistry` (all **9** built-in wallet adapters are registered by default via `new MidnightWalletRegistry()`), and automatic transport selection (`InjectedTransport` -> `LoopbackTransport` -> `DeepLinkTransport`).
- **`@moonproof/wallet-ui`** ships Shadow DOM–isolated `ConnectDialog` and `AccountPicker` components alongside imperative mounts (`mountConnectDialog`, `mountAccountPicker`) and theme presets (`createWalletTheme`, `WALLET_THEME_PRESETS`).
- **`@moonproof/react`** wraps both packages with `MoonproofProvider`, `useMoonproof`, `useWallet`, `useWallets`, `useBalances`, `ConnectButton`, and `ConnectModal`.

```tsx title="src/App.tsx"
import { MidnightWalletRegistry } from "@moonproof/wallet";
import {
  ConnectButton,
  MoonproofProvider,
  useBalances,
  useMoonproof,
  useWallet,
  useWallets,
} from "@moonproof/react";

// Headless discovery registers all 9 built-in Midnight wallet adapters by default.
const registry = new MidnightWalletRegistry();
const detected = await registry.detect();

function WalletStatus() {
  const { networkId } = useMoonproof();
  const { isConnected, address, openConnectModal, disconnect } = useWallet();
  const { wallets } = useWallets();
  const { formattedNight, formattedDust } = useBalances();

  if (!isConnected) {
    return (
      <button onClick={openConnectModal}>
        Connect Midnight Wallet ({wallets.length} available on {networkId})
      </button>
    );
  }
  return (
    <div>
      <p>{address}</p>
      <p>{formattedNight} · {formattedDust}</p>
      <button onClick={() => void disconnect()}>Disconnect</button>
    </div>
  );
}

export function App() {
  return (
    <MoonproofProvider networkId="preview" autoReconnect theme="midnight">
      {/* `<ConnectButton />` already mounts and manages the connect dialog. */}
      <ConnectButton />
      <WalletStatus />
    </MoonproofProvider>
  );
}
```

:::tip When to render `<ConnectModal />` directly
`<ConnectButton />` already mounts and controls the connect dialog (both in default Shadow DOM mode and render-prop mode), so you should **not** render `<ConnectModal />` alongside it. Only mount `<ConnectModal />` yourself when you omit `<ConnectButton />` and trigger `openConnectModal()` from your own custom UI.
:::

For full wallet discovery, Shadow DOM mounting (`mountConnectDialog` / `mountAccountPicker`), theme customization, and React hook documentation, see the [Web & React Wallet Guide](/wallet/web-and-react). See [Wallets, Faucet & Networks](/guides/wallets-and-networks) for CLI keystore commands and network configuration.
