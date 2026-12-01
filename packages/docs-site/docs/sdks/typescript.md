# TypeScript, Node & Browser WASM

Moonproof ships four complementary npm packages for Bun, Node.js, and browsers:

| Package | Purpose |
| --- | --- |
| **`@moonproof/sdk`** | Drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` plus local native proving, CLI proving, fallback composition, and dApp wallet connection (`connectWallet`). |
| **`@moonproof/midnight-js-provider`** | Bridges Moonproof's local/remote prover and wallet providers directly into `@midnightntwrk/midnight-js` 5 contract call pipelines. |
| **`@moonproof/node`** | Native NAPI addon (and browser `wasm-bindgen` build) exposing chains, contracts, simulator, wallet, prover, and indexer to Bun/Node/browsers. |
| **`@moonproof/runtime`** | Lightweight Compact contract runtime imported by generated TypeScript bindings — strictly isolated from toolchain crates and kept under an **800 KB gzipped** WASM budget. |

## Testing contracts with `moonproof/test`

In TypeScript projects scaffolded with `moonproof init my-app --language typescript`, `moonproof test` runs Bun Test or Vitest with the typed `moonproof/test` fixture harness:

```ts
import { test, expect } from "moonproof/test";

test("a new counter starts at zero", async ({ deploy }) => {
  const counter = await deploy("counter");
  expect(await counter.ledger.round()).toBe(0n);
});

test("increment advances the round", async ({ deploy }) => {
  const counter = await deploy("counter");
  await counter.increment();
  await counter.increment();
  expect(await counter.ledger.round()).toBe(2n);
});

test("anyone may increment", async ({ deploy, bob }) => {
  const counter = await deploy("counter");
  await counter.as(bob).increment();
  expect(await counter.ledger.round()).toBe(1n);
});
```

Run with deep IR coverage and dynamic privacy auditing:

```bash
moonproof test --coverage --privacy-audit=fail
moonproof test --chain localdev --wallet dev
```

## Drop-in Midnight Proof Provider (`@moonproof/sdk`)

Swap a single import to use Moonproof's HTTP proof server, local native Rust prover, CLI subprocess prover, or resilient fallback composition:

### Remote HTTP proof provider

```ts
// Drop-in replacement for @midnightntwrk/midnight-js-http-client-proof-provider
import { httpClientProofProvider, httpClientProvingProvider } from "@moonproof/sdk";

const proofProvider = httpClientProofProvider("http://127.0.0.1:6300", zkConfigProvider);
const provenTx = await proofProvider.proveTx(unprovenTx);

// Or circuit-level proving
const provingProvider = httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider);
const proof = await provingProvider.prove(serializedPreimage, "circuit-id");
```

### Local native proving (no HTTP server required)

```ts
import { localProofProvider, localProvingProvider } from "@moonproof/sdk";

const proofProvider = localProofProvider(zkConfigProvider);
const provingProvider = localProvingProvider(zkConfigProvider);
```

### Fallback mode (local first, remote fallback)

```ts
import {
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

const provingProvider = new FallbackProofProvider(
  localProvingProvider(zkConfigProvider),
  httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider),
);
const proofProvider = createProofProvider(provingProvider);
```

### dApp Wallet Connector (`connectWallet`)

`@moonproof/sdk` also exports a dApp-facing wallet provider mirroring `@midnightntwrk/dapp-connector-api`'s `WalletConnectedAPI` with automatic transport selection (`LoopbackTransport`, `DeepLinkTransport`, `InProcessTransport`):

```ts
import { connectWallet } from "@moonproof/sdk";

const wallet = await connectWallet();
```

## Browser WASM

`@moonproof/runtime` and `@moonproof/node` compile to WebAssembly under `[profile.wasm]` + `wasm-opt -Oz` with automated NAPI/WASM parity tests (`packages/runtime/__test__/parity.test.ts`). The runtime boundary is enforced in CI by `cargo xtask check-runtime-boundary`, keeping the gzipped runtime bundle under 800 KB.
