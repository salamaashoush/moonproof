# @moonproof/native-indexer

Native NAPI-RS bindings for [`moonproof-indexer-client`](../../crates/indexer-client)
— read-only HTTP queries against the Midnight indexer's GraphQL API.

## Surface

- `IndexerClient` — HTTP indexer client. Construct with the indexer's
  base URL.
  - `new IndexerClient(baseUrl)` — accepts `http://host:port` or full
    GraphQL URL.
  - `await client.blockJson(height?)` — fetch a block by height (or
    chain tip when `height` is omitted); returns the block as a JSON
    string for direct `JSON.parse` consumption.
  - `await client.latestBlockHeight()` — convenience for chain-tip
    height.

Subscriptions (websocket-based GraphQL streams) are out of scope for
this initial cut. Hosts that need them should use the UniFFI surface
in [`crates/ffi-uniffi`](../../crates/ffi-uniffi), which exposes nine
typed subscription Objects with polling-style `next()` methods.

## Install

```sh
npm install @moonproof/native-indexer
# or
bun add @moonproof/native-indexer
```

## Usage

```typescript
import { IndexerClient } from '@moonproof/native-indexer';

const client = new IndexerClient('http://localhost:8088');

// Latest tip height
const height = await client.latestBlockHeight();

// Specific block as a JSON object
const json = await client.blockJson(42);
const block = JSON.parse(json);
console.log(block.timestamp, block.zswapMerkleTreeRoot);
```

## Build

```sh
cd packages/native-indexer
bun run build
bun run build:wasm
```

## License

MIT
