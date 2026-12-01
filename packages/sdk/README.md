# `@moonproof/sdk`

Drop-in TypeScript proof provider for [Midnight](https://midnight.network) (`midnight-js` 5 / Ledger 9) supporting remote HTTP proving, local native Rust proving (via `@moonproof/node`), and automatic local-to-remote fallback.

## Install

```bash
npm install @moonproof/sdk
# or
bun add @moonproof/sdk
```

## Usage

```typescript
import {
  httpClientProofProvider,
  localProofProvider,
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

// Remote HTTP proof provider (drop-in replacement for @midnightntwrk/midnight-js-http-client-proof-provider)
const remote = httpClientProofProvider("http://localhost:6300", zkConfigProvider);

// Native local Rust proving (no proof-server container needed)
const local = localProofProvider(zkConfigProvider);

// Local first, fall back to HTTP proof server on error
const fallback = createProofProvider(
  new FallbackProofProvider(
    localProvingProvider(zkConfigProvider),
    httpClientProvingProvider("http://localhost:6300", zkConfigProvider),
  ),
);
```

## License

MIT
