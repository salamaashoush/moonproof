# `@moonproof/runtime`

Pure-compute Compact contract runtime — IR-driven circuit executor,
RuntimeValue marshaling, contract state introspection, sync ledger
readers — with two backends behind one JS package:

- **napi-rs** (Node + Bun) — `.node` binary, ~2.8 MB per platform
- **wasm-bindgen** (browsers + workers + Deno) — `.wasm` ~1.7 MB
  raw / ~530 KB gzipped

Both backends expose the same TypeScript surface (same class names,
same method names, same record shapes). Generated code emitted by
`moonproof codegen --lang ts` imports from `@moonproof/runtime` and
runs unmodified on either backend.

## How dual-backend works

### `package.json` exports map

```json
"exports": {
  ".": {
    "types": "./index.d.ts",
    "browser": {
      "types": "./index.d.ts",
      "default": "./browser.js"
    },
    "import": "./index.mjs",
    "require": "./index.js",
    "default": "./index.js"
  },
  "./wasm": {
    "types": "./wasm/moonproof_runtime_bindings.d.ts",
    "default": "./wasm/moonproof_runtime_bindings.js"
  },
  "./package.json": "./package.json"
}
```

Resolution order (Node + bundlers all follow [the same condition
algorithm][exports]):

| Environment | Picks | Result |
|---|---|---|
| TypeScript compiler | `types` | `./index.d.ts` (napi types — strictest, used as canonical type source) |
| Bundler with `browser=true` | `browser.default` | `./browser.js` → re-exports `./wasm/moonproof_runtime_bindings.js` |
| Node ESM (`import`) | `import` | `./index.mjs` → loads `.node` per platform |
| Node CJS (`require`) | `require` | `./index.js` → loads `.node` per platform |
| Bun / Deno default | `default` | `./index.js` (napi via Bun's Node-compat) |

Direct wasm import (force browser backend in any environment):
```ts
import * as runtime from "@moonproof/runtime/wasm";
```

[exports]: https://nodejs.org/api/packages.html#conditional-exports

### `browser.js` shim

```js
export * from './wasm/moonproof_runtime_bindings.js';
```

Bundlers (esbuild, vite, rollup, webpack, parcel) walk the wasm-pack
output and inline the `.wasm` bytes via `URL` / `import.meta.url` so
the final browser bundle ships ~1.7 MB compressed to ~530 KB by
default brotli on a CDN.

### Same TS surface, two implementations

Generated code uses the same import line on both backends:

```ts
import { IrExecutable, ContractStateHandle, Witnesses, type RuntimeValue }
  from "@moonproof/runtime";
```

Behind the scenes:

| Surface | napi (Rust → `.node`) | wasm (Rust → `.wasm`) |
|---|---|---|
| `Witnesses` constructor | `ThreadsafeFunction` JS callback (sync) | `js_sys::Function` (sync) |
| `Witnesses::invoke` adapter | `tokio::task::block_in_place` to call JS thread | direct sync call (single-threaded wasm) |
| `Buffer` ↔ JS | `Uint8Array` (napi-rs configured) | `Uint8Array` (wasm-bindgen native) |
| `BigInt` ↔ JS | napi `BigInt { sign_bit, words }` | `js_sys::BigInt::new(decimal_str)` |
| Async fn | `Promise` via napi tokio runtime | `Promise` via wasm-bindgen-futures |
| Memory cleanup | napi-rs auto (Rust drop on JS GC) | manual `free()` / `Symbol.dispose` (also auto-via FinalizationRegistry by wasm-bindgen) |

The JS-visible API is identical — every method name (camelCased via
`#[napi]` and `#[wasm_bindgen(js_name = ...)]`) matches across both,
so generated TS code that calls `state.readCounterField(0)` works
the same in Node and in the browser.

## Building

```bash
# napi (Node) — produces moonproof-runtime.<platform>.node + index.d.ts
bun run build

# wasm — produces wasm/*.{js,d.ts,wasm} via wasm-pack + wasm-opt -Oz
bun run build:wasm

# both
bun run build && bun run build:wasm
```

See `docs/BINARY_SIZE.md` at the workspace root for size-optimization
details (release profile, `wasm-opt -Oz`, gzip ratios).

## Testing

```bash
bun test
```

Five smoke tests + one generated-contract test exercise:
1. `IrExecutable.fromCborSlice` from `crates/test-fixtures/contracts/counter/runtime-ir.cbor`
2. `initialize → executeCircuit("increment") → ContractStateHandle.readCounterField` returning `1n`
3. round-trip through `toBytes` / `toHex` / `fromBytes` / `fromHex`
4. the codegen-emitted `Contract<PS, W>` class running off-chain via the same surface

For the cross-language type-check gate (validates TS codegen output
against the actual napi `.d.ts`), run from the workspace root:

```bash
cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored
```

## Public surface

Everything `moonproof_runtime` (the underlying Rust crate) marks
`pub` is exposed via napi + wasm with the same names. See
`index.d.ts` for the full API. Highlights:

- `IrExecutable.fromCborSlice(cbor, witnesses)` — parse a
  `runtime-ir.cbor` + bind a JS witnesses dispatcher
- `executable.initialize(ctx, args)` / `.executeCircuit(name, ctx, stateBytes, args)`
- `ContractStateHandle.fromBytes(bytes)` / `.fromHex(hex)` — opaque
  state handle with `read{Counter,Cell,Map,Set,List,MerkleTree,HistoricMerkleTree}Field`
- `RuntimeIrHandle.fromCbor(bytes)` — IR introspection
  (circuit / witness / native / ledger field signatures)
- `walker.*` free fns — typed encoders / decoders against
  `TypeDescriptor` JSON
- `ledger.*` free fns — raw atom decoders + `StateValueHandle` for
  custom walkers
- `compact_types.*` records — `CompactMap` / `CompactSet` /
  `CompactList` / `CompactMerkleTreeView` / `CompactHistoricMerkleTreeView`
  + named scalar shapes (`JubjubPoint`, `MerkleTreeDigest`,
  `MerkleTreePath`, `Compact{ZswapCoinPublicKey,ContractAddress,
  ShieldedCoinInfo,Recipient,ShieldedCoinRecipient}`)
- `state.*` free fns — `decodeContractStateHex`, `encodeContractStateHex`,
  `addressToHex`, `contractAddressToHex`, `decodeContractAddress`
- `Witnesses` napi/wasm class — sync JS callback bridge
- `RuntimeValue` type alias (injected via `dts-header.d.ts`)

## Cleanup of legacy paths

The previous TypeScript runtime helper package
`@moonproof/codegen-ts-rt` is gone — its `AtomCursor` /
`CompactMap` / `CompactSet` / `CompactList` / `CompactMerkleTreeView`
helpers are subsumed by `ContractStateHandle.read*Field` (typed
decoders that run native-side) and by the wider
`compact_types.*` records exposed from this package. Generated TS
imports only `@moonproof/runtime`; lifecycle (`deploy` / `find` /
`call` / `submit`) lives in `@moonproof/sdk` + `@moonproof/node-contracts`
and is invoked separately against `contract.rawExecutable`.
