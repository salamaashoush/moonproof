# Handover — current state

> **Read [RULES.md](RULES.md) and [VISION.md](VISION.md) first.** RULES are non-negotiable. VISION is the big picture. This file is the live "where are we right now" snapshot — updated continuously during a session, finalized at session end.

**Last updated**: 2026-05-08 — `@moonproof/runtime` exposes the full `moonproof_runtime` crate via napi (Node) + wasm (browser). TS codegen rewritten to depend only on this package; every fixture's emitted TypeScript validates against the real `index.d.ts` via `tsc --noEmit`. Generated `Contract<PS, W>.circuits.increment(ctx)` runs end-to-end through napi on the counter fixture (0n → 1n).

## Latest — TS codegen rewrite + dual-backend `@moonproof/runtime`

### Test status

| Suite | Result |
|---|---|
| `cargo test --workspace --lib` | **1081 passing, 0 failed** |
| `cargo test -p moonproof-codegen` | 9 unit + 3 dump + 8 golden snapshot tests pass |
| `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` | 4/4 fixtures (Rust) |
| `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored` | 4/4 fixtures (TS via real `tsc --noEmit`) |
| `cd packages/runtime && bun test` | 6/6 (5 napi smoke + 1 generated-contract) |

### `@moonproof/runtime` shape

Mirrors `crates/runtime/src/lib.rs` 1:1 — every public item exposed via napi + wasm. Same JS-visible class names, methods camelCased identically (`#[napi]` + `#[wasm_bindgen(js_name = ...)]`).

- `IrExecutable` — `fromCborSlice` / `fromPath` / `setVerifierKeys` / `provableCircuitIds` / `circuitNames` / `witnessNames` / `ledgerFieldNames` / `initialize` / `executeCircuit`
- `ContractStateHandle` — `fromHex` / `fromBytes` / `toHex` / `toBytes` + sync ledger readers (`readCounterField` / `readCellField` / `readMapField` / `readSetField` / `readListField` / `readMerkleTreeField` / `readHistoricMerkleTreeField` / `projectFieldAsRuntimeValue`)
- `RuntimeIrHandle` — IR introspection (`compilerVersion` / `circuitNames` / `circuitSignatures` / `witnessSignatures` / `nativeSignatures` / `ledgerFields` / `descriptorEntries` / `descriptorByName` / `constructorJson` / `constructorArguments`)
- `Witnesses` — JS sync callback bridge (`new Witnesses(({ witnessName, args, privateState }) => { observed, nextPrivateState })`)
- `StateValueHandle` — opaque `StateValue<InMemoryDB>` wrapper (`kind()` discriminant + `as*` family)
- `ContractRuntimeState` — indexer-driven state holder with `applyObserved`
- `walker.*` free fns — `walkCounter` / `walkCell` / `walkSet` / `walkList` / `walkMerkleTree` / `walkHistoricMerkleTree` + `encodeLiteral` / `encodeDefault` / `encodeUint` / `encodeField` / `encodeBytes` / `encodeBool` + `decodeAlignedValueFull` / `atomBufferToAligned` / `jsonAsU128`
- `ledger.*` free fns — `fieldAt` / `projectAtomsAsJson`
- `state.*` free fns — `decodeContractStateHex` / `encodeContractStateHex` / `addressToHex` / `contractAddressToHex` / `decodeContractAddress`
- `compact_types.*` records — `CompactMap` / `CompactSet` / `CompactList` / `CompactMerkleTreeView` / `CompactHistoricMerkleTreeView` / `JubjubPoint` / `MerkleTreeDigest` / `MerkleTreePathEntry` / `MerkleTreePath` / `Compact{ZswapCoinPublicKey,ContractAddress,ShieldedCoinInfo,Recipient,ShieldedCoinRecipient}`
- `zswap_local.*` — `emptyCompactZswapLocalState` + `CompactZswapLocalStateData` / `CompactZswapOutputData` records
- `RuntimeValue` type alias — injected via `dts-header.d.ts` so napi auto-emit references resolve

### Binary sizes (release profile + `wasm-opt -Oz`)

| Artifact | Raw | Stripped | gzip -9 |
|---|---|---|---|
| napi `.so` | 11 MB → **2.8 MB** (-74 %) | (auto) | **1.1 MB** |
| wasm | 6.4 MB → **1.7 MB** (-73 %) | (auto) | **532 KB** |

See `docs/BINARY_SIZE.md` for the full breakdown, the workspace `[profile.release]` config (`lto = "fat"` + `codegen-units = 1` + `opt-level = "z"` + `strip = "symbols"` + `panic = "abort"`), companion `[profile.release-fast]` for benches, and reproduction commands.

### TS codegen (rewritten)

`crates/codegen/src/ts.rs` emits a single `<name>.ts` file matching upstream compactc shape exactly:

- `class Contract<PS, W extends Witnesses<PS>>` with `witnesses` / `circuits` / `impureCircuits` / `provableCircuits` fields + async `initialState(ctx)` method
- free `function ledger(state): Ledger` with one sync getter per ledger field (decoded native-side via `ContractStateHandle.read*Field`)
- `pureCircuits` const + `contractReferenceLocations` const
- type aliases `Witnesses<PS>` / `Circuits<PS>` / `ImpureCircuits<PS>` / `ProvableCircuits<PS>` / `PureCircuits` / `Ledger` / `CircuitContext<PS>` / `CircuitResults<PS, R>` / `ConstructorContext<PS>` / `ConstructorResult<PS>`
- inlined runtime-ir CBOR (base64) so generated source is self-contained — no sibling files, no bundler config needed

Generated source imports ONLY from `@moonproof/runtime`. Lifecycle (deploy / find / call / submit) lives in `@moonproof/sdk` + `@moonproof/node` and is invoked separately against `contract.rawExecutable`.

Divergence from upstream: `circuits.<name>(ctx)` returns `Promise<CircuitResults<PS, R>>` (async). Upstream is sync because its bodies inline VM instructions; ours dispatch through `IrExecutable.executeCircuit` which awaits the witness callback so the JS contract is identical between napi (tokio thread-hop) and wasm (single-threaded sync).

Snapshots: `crates/codegen/tests/snapshots/{counter,mint,vault,registry}_{rs,ts}.snap` (8 total — 4 Rust + 4 TS). Refresh via `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

### End-to-end smoke (`packages/runtime/__test__/`)

- `runtime.test.ts` — 5 napi tests covering `RuntimeIrHandle.fromCbor`, `IrExecutable.{fromCborSlice,initialize,executeCircuit}`, `ContractStateHandle.{fromHex,fromBytes,readCounterField,toHex,toBytes}` round-trips
- `generated-contract.test.ts` — drives the codegen-emitted counter `Contract<PS, W>` end-to-end: `new Contract(witnesses)` → `initialState()` → `ledger(state).round === 0n` → `circuits.increment()` → `ledger(nextState).round === 1n`

### Dual-backend resolution

`packages/runtime/package.json` exports map:

| Resolution | Picks | Loads |
|---|---|---|
| TypeScript | `types` → `./index.d.ts` | napi types (canonical, strictest) |
| Bundlers (esbuild/vite/rollup/webpack) | `browser.default` → `./browser.js` | re-exports `./wasm/*.js` |
| Node ESM (`import`) | `./index.mjs` | `.node` per platform via `optionalDependencies` |
| Node CJS (`require`) | `./index.js` | `.node` per platform |
| Force wasm in any env | `@moonproof/runtime/wasm` | `./wasm/*.js` |

Same TypeScript surface either way — class names + method names + record fields all match. Generated TS code runs on either backend without modification.

See `packages/runtime/README.md` for the full dual-backend rundown.

### Cleanup

- `packages/codegen-ts-rt/` deleted — subsumed by `ContractStateHandle.read*Field` typed decoders + `compact_types.*` records exposed from `@moonproof/runtime`
- `crates/codegen/src/ts_atom_walker.rs` deleted — atom walking happens native-side now
- `packages/runtime` napi types renamed `NapiRuntimeValue` → `RuntimeValue` for cleaner JS API
- All napi `Buffer` types switched to `Uint8Array` so generated TS works on both Node and browsers without per-platform casts
- All `@moonproof/native-runtime` / `@moonproof/codegen-ts-rt` references purged from doc comments
- Workspace `package.json` `workspaces` updated (`packages/runtime`, `packages/node` added; stale entries removed)

### Recent committed history

```
b4bbfdc refactor(codegen/rust): emit pure-compute Contract — match upstream compactc TS shape
cb1f4db fix(codegen/rust): emit moonproof-host paths for moved lifecycle types
778fe45 chore(packages/node): rename native-runtime to node, drop wasi-browser path
384e47f feat(packages/runtime): scaffold @moonproof/runtime with napi + wasm-bindgen dual-cdylib
031d0bf refactor: split runtime crate into wasm-friendly core + host orchestration
```

The TS codegen rewrite + dual-backend wiring + size optimizations + cleanup described above are uncommitted; commit at session boundary when the user gives the green light.

## Open follow-ups

- **TS template scaffold** — `templates/typescript/counter/` for `moonproof init --language typescript`. Mirrors `templates/rust/counter`; package.json with `@moonproof/runtime` dep + `@moonproof/sdk` / `@moonproof/node` dev-deps for the integration tests.
- **Deprecate `DeployedFromIr` in `packages/node`** — the legacy `entry_points.rs::DeployedFromIr` wraps an on-chain lifecycle that read raw atoms over FFI for JS-side decoding. New flow goes through codegen-emitted `Contract<W>` + `@moonproof/sdk` / `@moonproof/node` lifecycle helpers + `ContractStateHandle.read*Field` (native decoding). Remove once CLI / examples migrate.
- **`Witnesses` napi class identity** — the JS wrapper class lives in BOTH `packages/runtime` and `packages/node` independently (each `.node` binary has its own ClassFinder). Cross-binary handoff needs a `WitnessesIn` extractor pattern (mirrors the existing `ProvenTxIn` / `FinalizedTxIn` in `packages/node/src/callbacks.rs`) when `@moonproof/node`'s lifecycle helpers want to accept a `Witnesses` constructed from `@moonproof/runtime`.

## Cross-references

- [RULES.md](RULES.md) — non-negotiable rules.
- [VISION.md](VISION.md) — what's being built.
- [BINARY_SIZE.md](BINARY_SIZE.md) — runtime binary size optimization layers + reproduction.
- [`packages/runtime/README.md`](../packages/runtime/README.md) — `@moonproof/runtime` surface + dual-backend resolution.
