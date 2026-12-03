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
| **`@moonproof/runtime`** | Browser & Node | Lightweight Compact runtime imported by generated TypeScript bindings — strictly isolated from toolchain crates and kept under an **800 KB gzipped** WASM budget. |
| **`@moonproof/sdk`** | Node / Bun / Browser | Drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` plus local native proving, CLI proving, `FallbackProofProvider`, and `connectWallet`. |
| **`@moonproof/midnight-js-provider`** | Node / Browser | Bridges Moonproof's local/remote prover and wallet providers into `@midnightntwrk/midnight-js` 5 contract call pipelines. |
| **`@moonproof/wallet`** | Universal (zero `node:*`) | Headless CAIP-372 `window.midnight` discovery, `MidnightWalletRegistry`, and `InjectedTransport` / `LoopbackTransport` / `DeepLinkTransport`. |
| **`@moonproof/wallet-ui`** | Browser | Framework-agnostic Shadow DOM `ConnectDialog`, `AccountPicker`, and theme presets. |
| **`@moonproof/react`** | React 18/19 | `MoonproofProvider`, `useWallet`, `useWallets`, `useBalances`, `ConnectButton`, and `ConnectModal`. |

## Simulator Testing with `@moonproof/test`

Scaffolded TypeScript projects (`moonproof init my-app --language typescript`) run Bun Test or Vitest automatically through `moonproof test` with typed fixtures generated from your compiled `contract.mpir` (`MoonIr`). `@moonproof/test` re-exports `@moonproof/node/test` and is auto-injected under the `moonproof/test` specifier when running via `moonproof test`.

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

## Drop-In Midnight Proof Provider (`@moonproof/sdk`)

Swap a single import to use Moonproof's HTTP proof server, local native Rust prover, or resilient fallback composition:

```ts title="src/prover.ts"
import {
  FallbackProofProvider,
  httpClientProvingProvider,
  localProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

// Local native Rust Halo2 prover first, automatic fallback to remote HTTP proof server.
const provingProvider = new FallbackProofProvider(
  localProvingProvider(zkConfigProvider),
  httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider),
);
const proofProvider = createProofProvider(provingProvider);
```

## Browser, Web Worker, Deno & React Ecosystem

### In-Browser Simulator & Contracts (`@moonproof/wasm` & `@moonproof/runtime`)

`@moonproof/wasm` runs the Midnight simulator, contract execution, indexer client, and HD wallet directly in browsers, Web Workers, and Deno with zero native Node addons:

```ts title="src/browser-sim.ts"
import { load, simulator } from "@moonproof/wasm";

const sim = simulator();
const artifact = await load("/contracts/counter");
const counter = await sim.deploy(artifact);
await counter.tx.increment();
console.log(await counter.ledger.round()); // 1n
```

Generated TypeScript contract bindings import `@moonproof/runtime`, compiled under `[profile.wasm]` + `wasm-opt -Oz` with CI-enforced NAPI/WASM parity and an **800 KB gzipped** bundle ceiling.

### Headless Wallet Discovery (`@moonproof/wallet`)

`@moonproof/wallet` has zero `node:*` imports and implements CAIP-372 `window.midnight` provider discovery, `MidnightWalletRegistry`, and automatic transport selection (`InjectedTransport` -> `LoopbackTransport` -> `DeepLinkTransport`):

```ts title="src/wallet.ts"
import { connectWallet, MidnightWalletRegistry, builtinMidnightWallets } from "@moonproof/wallet";

// One-liner auto-transport connection (Moonproof Extension, Lace Midnight, or Desktop loopback).
const transport = await connectWallet();

// Or manage multiple discovered wallets reactively.
const registry = new MidnightWalletRegistry(builtinMidnightWallets());
const detected = await registry.detect();
```

### Prebuilt Wallet UI (`@moonproof/wallet-ui`) & React Hooks (`@moonproof/react`)

`@moonproof/wallet-ui` renders Shadow DOM–isolated `ConnectDialog` and `AccountPicker` components with theme presets (`createWalletTheme`, `WALLET_THEME_PRESETS`). `@moonproof/react` exposes `MoonproofProvider`, `ConnectButton`, `useWallet`, and `useBalances` on top of `@moonproof/wallet` and `@moonproof/wallet-ui`:

```tsx title="src/App.tsx"
import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletStatus() {
  const { isConnected, address, openConnectModal, disconnect } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  if (!isConnected) {
    return <button onClick={openConnectModal}>Connect Midnight Wallet</button>;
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
    <MoonproofProvider networkId="preprod" autoReconnect theme="midnight">
      <ConnectButton />
      <WalletStatus />
    </MoonproofProvider>
  );
}
```

See [Wallets, Faucet & Networks](/guides/wallets-and-networks) for CLI keystore commands, faucet funding, and Chrome MV3 extension transport details.
