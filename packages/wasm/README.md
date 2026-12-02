# `@moonproof/wasm`

Browser, Web Worker, and Deno WebAssembly bindings for Moonproof — Midnight contracts, in-page simulator, indexer client, and HD wallet with zero native Node addons.

```ts
import { connect, load, simulator } from "@moonproof/wasm";

const sim = simulator();
const artifact = await load("/contracts/counter");
const counter = await sim.deploy(artifact);
await counter.tx.increment();
console.log(await counter.ledger.round()); // 1n
```

For Node.js / Bun native execution and in-process Rust Halo2 proving, use `@moonproof/node`.
