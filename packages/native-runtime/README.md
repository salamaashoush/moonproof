# @moonproof/native-runtime

Native NAPI-RS bindings for `moonproof-runtime-ir` — typed introspection
over Compact compiler `runtime-ir.cbor` artefacts.

## Surface

- `RuntimeIrHandle` — parses a `runtime-ir.cbor` and exposes typed
  accessors for the contract's metadata, named circuits, witnesses,
  and ledger fields.
  - `RuntimeIrHandle.fromPath(path)` / `RuntimeIrHandle.fromJson(json)`
  - `compilerVersion()` / `schemaVersion()` / `languageVersion()` /
    `runtimeVersion()`
  - `circuitNames()` / `witnessNames()` / `ledgerFieldNames()` /
    `nativeNames()`

The dynamic-loading primitive (`deploy_from_ir` /
`find_deployed_from_ir`) and the full contract-pipeline runtime
(proof / wallet / midnight / public-data providers) live in
[`crates/ffi-uniffi`](../../crates/ffi-uniffi). That surface
requires too many cross-concerns (callback interfaces for every
provider, a full Tokio runtime) to expose cleanly through a
node-only NAPI binding right now.

## Install

```sh
npm install @moonproof/native-runtime
# or
bun add @moonproof/native-runtime
```

## Usage

```typescript
import { RuntimeIrHandle } from '@moonproof/native-runtime';

const ir = RuntimeIrHandle.fromPath('contract/runtime-ir.cbor');
console.log('compiler:', ir.compilerVersion());
console.log('circuits:', ir.circuitNames());
console.log('witnesses:', ir.witnessNames());
console.log('ledger fields:', ir.ledgerFieldNames());
```

## Build

```sh
cd packages/native-runtime
bun run build
bun run build:wasm
```

## License

MIT
