# @moonproof/node

The moonproof addon for Node and Bun: one native module over the Rust
core.

- Chains and contracts: `simulator()`, `connect(network?)`, `load(path)`,
  deploys, joins, calls, batches, maintenance, receipts and ledger reads.
- The session: `wallet`, `network`, `tx`, `rng`, `address` and
  `contracts`, resolved from `moonproof.toml` and the `MOONPROOF_*`
  environment.
- Wallet: `HdWallet`, the Bech32m address family, key material, the
  sub-wallet state machines and transfer, swap and dust recipes.
- Prover: `MoonproofProver`.
- Indexer: `IndexerClient` and the GraphQL subscriptions.
- Tests: `@moonproof/node/test` binds the contract fixtures and matchers
  to `bun:test`, or to vitest under Node.

Code that `moonproof codegen` generates depends on `@moonproof/runtime`
alone; this package is the host side.

## Install

```sh
bun add @moonproof/node
# or
npm install @moonproof/node
```

## Usage

```ts
import { load, simulator } from "@moonproof/node";

const chain = simulator();
const counter = await chain.deploy(load("contracts/counter.compact"));
await counter.increment();
console.log(await counter.ledger.round()); // 1n
```

Inside a moonproof project, `moonproof run`, `moonproof console` and
`moonproof test` bind this package as the `moonproof` module.

## In a browser

The same package resolves, under a bundler's `browser` condition, to a
WebAssembly build of the chain API: load a contract from where
`moonproof build` output is served, and deploy and call it on an
in-page simulator.

```ts
import { load, simulator } from "@moonproof/node";

const counter = await load("/contracts/counter");
const chain = simulator();
const c = await chain.deploy(counter);
await c.increment();
console.log(await c.ledger.round()); // 1n
```

## Build

```sh
bun run build        # native, release
bun run build:debug  # native, debug
bun run build:wasm   # browser (needs `rustup component add llvm-tools`)
bun test
```

## License

MIT
