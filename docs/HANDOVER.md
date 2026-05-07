# Handover — current state

> **Read [RULES.md](RULES.md) and [VISION.md](VISION.md) first.** RULES are non-negotiable. VISION is the big picture. This file is the live "where are we right now" snapshot — updated continuously during a session, finalized at session end.

**Last updated**: 2026-05-08 — `@moonproof/runtime` exposes the full `moonproof_runtime` crate via napi (Node) + wasm (browser). TS codegen rewritten to depend only on this package; every fixture's emitted TypeScript validates against the real `index.d.ts` via `tsc --noEmit`. Generated `Contract<PS, W>.circuits.increment(ctx)` runs end-to-end through napi on the counter fixture (0n → 1n).

**Pending — next session**: **Audit the `moonproof-host` crate FIRST**, refactor its public API so it composes cleanly with codegen-emitted `Contract<W>` (from the new `@moonproof/runtime` shape) and the underlying `moonproof_runtime::IrExecutable<W>`. Only AFTER the host API is ergonomic do you write the napi wrapper in `@moonproof/node`. See **"Pending — host crate audit + node bindings"** below for the full prompt.

## Recent committed history (this session)

```
5302a10 chore: rename packages/native-* to packages/node-*
8f5caff refactor(packages/node): drop runtime-API duplication; host-only surface
f41ea2d perf,docs: size-optimize release profile + binary-size + handover docs
21466bd feat(packages/runtime,codegen/ts): full moonproof_runtime exposure + TS codegen rewrite
97f12f3 chore: remove legacy @moonproof/codegen-ts-rt package
b4bbfdc refactor(codegen/rust): emit pure-compute Contract — match upstream compactc TS shape
778fe45 chore(packages/node): rename native-runtime to node, drop wasi-browser path
384e47f feat(packages/runtime): scaffold @moonproof/runtime with napi + wasm-bindgen dual-cdylib
031d0bf refactor: split runtime crate into wasm-friendly core + host orchestration
```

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
- All `@moonproof/node` / `@moonproof/codegen-ts-rt` references purged from doc comments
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

## Pending — host crate audit + node bindings

> **Sequencing matters**: audit + refactor `moonproof-host` BEFORE writing the napi bindings. The bindings are a thin shell over the host crate; if the host shape is awkward, the bindings inherit that awkwardness and ossify it across an FFI seam where breaking changes are expensive. Get the Rust API right first — let codegen-emitted Rust contracts use it directly via `cargo` (they already depend on `moonproof-host` via the `templates/rust/counter` scaffold) — and the napi bindings collapse to mechanical 1:1 wrappers.

### Background — the three layers and their integration points

```
┌─────────────────────────────────────────────────────────────────────┐
│ Generated user code (`crates/codegen` output)                       │
│   Rust:  Counter<W>::new(witnesses)? → c.executable() → on-chain    │
│   TS:    new Contract(witnesses) → contract.rawExecutable           │
└────────────────────────────────────┬────────────────────────────────┘
                                     │ uses
                ┌────────────────────┴─────────────────┐
                │                                      │
        ┌───────▼──────────┐               ┌───────────▼──────────┐
        │ moonproof_runtime │               │ moonproof_host       │
        │ ─────────────────│               │ ────────────────────│
        │ IrExecutable<W>  │  ←── feeds ── │ deploy_contract      │
        │  ::initialize    │               │ find_deployed_contract│
        │  ::execute_circuit               │ submit_call_tx       │
        │  pure compute    │               │ submit_*_vk_tx       │
        │  off-chain       │               │ ledger_readers::*    │
        │                  │               │ sync::Watcher        │
        │                  │               │ state_fold::*        │
        │                  │               │ providers::*         │
        │ wasm-friendly    │               │ tokio + reqwest +    │
        │ no I/O           │               │ wallet + node-client │
        └──────────────────┘               └──────────────────────┘
                                                       │
                                          exposed via napi as
                                                       ▼
                                          ┌──────────────────────┐
                                          │ @moonproof/node      │
                                          │ (packages/node)      │
                                          └──────────────────────┘
```

The runtime side is **done** — `@moonproof/runtime` mirrors `moonproof_runtime`'s pub surface 1:1 via napi + wasm-bindgen. Generated TS uses it. The integration point between the two layers is `IrExecutable<W>`: the runtime owns the executor, the host orchestrator threads it through deploy/call/find pipelines.

What's NOT yet figured out: the **host-side ergonomics**. `moonproof-host`'s public API was shaped before the codegen revision and the `@moonproof/runtime` split. It needs an audit pass against the new shape:

- Does `deploy_contract(rng, executable, providers, options)` flow naturally from a generated `Counter<W>::new(witnesses)?` instance?
- Does `find_deployed_contract` need the same arguments?
- Should `DeployedContract<W>` and `FoundContract<W>` collapse to one shape?
- How do scoped tx contexts (`with_contract_scoped_transaction`) interop with codegen-emitted typed circuit calls?
- How do `ledger_readers::read_*_atoms` interop with `ContractStateHandle.readCounterField` (which decodes against an in-memory state) — should the host-side functions return `ContractStateHandle`s + delegate decoding to the runtime layer?
- Is `CircuitCallTx<W>` the right shape, or should the codegen-emitted `Counter<W>` itself expose `.deploy(...)` / `.find(...)` / `.call_<circuit>(...)` methods that wrap the host fns? Upstream compactc's TS does NOT — it keeps the contract pure-compute and lets `@midnight-ntwrk/midnight-js-contracts` orchestrate. Mirroring upstream is the default but worth re-confirming.

### Sequencing for next session

#### Phase A — audit `moonproof-host` (no code changes yet)

1. Read `crates/host/src/lib.rs`'s pub re-exports list. Make a checklist of every entry point (deploy_contract / find_deployed_contract / submit_call_tx / submit_deploy_tx / submit_*_vk_tx / fold_contract_actions / Watcher / TransactionContextImpl / CircuitCallTx / etc.).
2. For each entry point, walk through the call chain end-to-end. Note:
   - What types it accepts (concrete vs generic)
   - What types it returns
   - How a codegen-emitted `Counter<W>` (Rust template) would use it
   - Where the JS side will need to bridge (this informs the napi shape later)
3. Cross-reference with `templates/rust/counter/` — what does the generated `main.rs` / test code currently look like? Does the integration friction surface naturally?
4. Cross-reference with the existing CLI consumer at `crates/cli/src/commands/contract/{deploy,call,read}.rs` — these drive `moonproof-host` from real production code. What's awkward today?
5. Cross-reference with the snapshot of the codegen-emitted Rust source at `crates/codegen/tests/snapshots/counter_rs.snap` — that's the public surface generated code presents.
6. Output: a written audit report (in this file's "Pending" section, NOT a separate doc) listing concrete API issues + proposed fixes ranked by impact.

#### Phase B — refactor `moonproof-host` (only after audit OK'd by user)

Apply the audit findings. Likely directions (do NOT pre-decide; let the audit drive):

- Collapse `DeployedContract<W>` + `FoundContract<W>` → one `DeployedContract<W>` enum or one struct with the union of fields.
- Have `Counter<W>` (codegen-emitted) gain `.deploy(providers, options).await?` / `.find(addr, providers, options).await?` methods, since users overwhelmingly call these in pairs with the contract instance.
- Move `ledger_readers::read_*_atoms` into a wrapper that returns a `ContractStateHandle` (from runtime) instead of raw `AtomBuffer`s, eliminating the JS-side double round-trip.
- Tighten `CallOptions<C>` — currently 4-5 optional fields (current_time, network_id, fee_balancing, initial_private_state, ...). Default everything sensibly + use `bon` builder for the few cases that need explicit overrides.
- Decide whether host-side fns take `Arc<IrExecutable<W>>` or just `IrExecutable<W>` (today: Arc; the codegen wrapper already produces Arc, but maybe `&IrExecutable<W>` would do).
- Rationalize the tx-phase types: `UnprovenTx` / `ProvenTx` / `FinalizedTx` already wrap `Transaction<...>` cleanly per RFC 0006; check whether `tx_phase::Transaction*` aliases in `tx_model.rs` are redundant.
- Rationalize options structs: `DeployContractOptions` vs `UnprovenDeployTxOptions` vs `SubmitDeployTxOptions` — three layers of options for one path, often duplicating fields. Consolidate.

Workspace tests must stay green at every commit boundary; only the tip needs to build.

#### Phase C — write the napi bindings (`packages/node`)

Now that the Rust API is clean, the napi wrappers are mechanical. For each pub host item:

- Free fn → `#[napi]` free fn
- Class with methods → `#[napi]` struct + `#[napi] impl`
- Generic `<W: Witnesses>` → concrete `<WitnessesAdapter>` where the adapter is a private bridge to a JS callback
- `Arc<IrExecutable<W>>` → accept either CBOR bytes (parse internally) OR an opaque `IrExecutableHandle` napi class (unlikely if cross-binary class identity stays an issue — see open question below)
- `RuntimeValue` ↔ JS native types — needs marshaling helpers (200 lines copied from `packages/runtime/src/napi/runtime_value.rs` OR extracted into a shared lib crate `crates/napi-runtime-value/`)

Three architectural decisions worth deciding upfront:

- **Q1**: How does `@moonproof/node` accept witnesses?
  - **(a)** A JS callback `(args: { witnessName, args, privateState }) => { observed, nextPrivateState }` — same shape as `@moonproof/runtime`'s `Witnesses`. Zero class-identity issues. Codegen-emitted TS provides the dispatcher.
  - **(b)** Cross-binary `Witnesses` class instance from `@moonproof/runtime`. Needs an `WitnessesIn`-style extractor (pattern in existing `packages/node/src/callbacks.rs::ProvenTxIn`). Tighter ergonomics but more napi-rs internals.
  - **Lean**: (a). Generated TS already has the dispatcher logic and exposes it cleanly.

- **Q2**: How does `@moonproof/node` accept the IR / contract identity?
  - **(a)** Take `Uint8Array` of runtime-ir.cbor + the witness callback. Construct executable internally. Loses ergonomic pass-through if user already has a `Contract` instance.
  - **(b)** Take a structurally-typed `{ runtimeIrCborBytes, witnessesCallback }` shape. Generated `Contract<PS, W>` exposes both as readonly fields. TS structural typing makes the call site `await deployContract(contract, providers, options)`.
  - **Lean**: (b). Update codegen-emitted Contract<W> to expose `runtimeIrCborBytes` (already encoded as base64 — just decode once) + `witnessesCallback` (the dispatcher from current `Contract` constructor).

- **Q3**: Should `DeployedContract` / `FoundContract` napi class own the `IrExecutable` (and therefore the witness adapter)? Yes — needed for subsequent `.call("circuit", ...)` invocations. Internal ownership; JS side sees just the contract handle.

#### Phase D — codegen-ts updates

Once the napi shape is set, update `crates/codegen/src/ts.rs` to expose the fields `@moonproof/node`'s lifecycle helpers structurally consume:

```ts
export class Contract<PS, W extends Witnesses<PS>> {
  // existing
  readonly witnesses: W;
  readonly circuits: Circuits<PS>;
  readonly impureCircuits: ImpureCircuits<PS>;
  readonly provableCircuits: ProvableCircuits<PS>;
  // NEW (for deployContract / findDeployedContract from @moonproof/node)
  readonly runtimeIrCborBytes: Uint8Array;     // decoded once from RUNTIME_IR_CBOR_BASE64
  readonly witnessesCallback: WitnessCallback; // dispatcher fn already built in constructor
}
```

Refresh snapshots: `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

#### Phase E — codegen-rust updates (if Phase B touched the host API)

If Phase B added methods like `Counter<W>::deploy(...)` / `.find(...)`, mirror them in the Rust codegen emitter at `crates/codegen/src/rust/`. Snapshot tests under `crates/codegen/tests/snapshots/{counter,registry,mint,vault}_rs.snap` will change — refresh.

#### Phase F — verify end-to-end

- `cargo test --workspace --lib` (must stay ≥ 1081)
- `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` (Rust emit-and-compile, 4/4)
- `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored` (TS emit-and-tsc, 4/4)
- `cd packages/runtime && bun test` (6/6)
- `cd packages/node && bun run build` (napi build clean)
- New `packages/node/__test__/lifecycle.test.ts` — drives a generated counter through deploy → call → read end-to-end against `moonproof dev` harness (gated `if (!process.env.MOONPROOF_LIVE) return;`)

### Files to read first (next session)

```
crates/host/src/lib.rs                      # pub re-exports — the shopping list
crates/host/src/deploy_contract.rs          # deploy orchestrator
crates/host/src/find_deployed_contract.rs   # find orchestrator
crates/host/src/submit_call_tx.rs           # call submission
crates/host/src/submit_*_vk_tx.rs           # 3 maintenance flows
crates/host/src/tx_interfaces.rs            # CircuitCallTx<W> + CallOptions
crates/host/src/tx_model.rs                 # FinalizedDeployTxData / FinalizedCallTxData / etc.
crates/host/src/tx_phase.rs                 # UnprovenTx / ProvenTx / FinalizedTx
crates/host/src/providers/mod.rs            # ContractProviders + builder
crates/host/src/ledger_readers.rs           # async ledger reads (currently raw AtomBuffer)
crates/host/src/sync.rs                     # Watcher + spawn_sync
crates/host/src/state_fold.rs               # fold_contract_actions
crates/host/src/transaction.rs              # with_contract_scoped_transaction

crates/codegen/tests/snapshots/counter_rs.snap   # what generated Rust looks like today
crates/codegen/src/rust/                          # Rust emitter source

crates/runtime/src/lib.rs                   # for the IrExecutable<W> + Witnesses surface
crates/runtime/src/ir_executable.rs         # the executor that host fns drive

crates/cli/src/commands/contract/deploy.rs  # an in-tree consumer driving moonproof-host
crates/cli/src/commands/contract/call.rs
crates/cli/src/commands/contract/read.rs

templates/rust/counter/                     # what the user's scaffolded project looks like

packages/runtime/src/napi/                  # patterns for napi-rs class wrappers + RuntimeValue marshaling (copy/learn for the node bindings)
packages/runtime/index.d.ts                 # the TS surface generated code consumes
packages/runtime/dts-header.d.ts            # the RuntimeValue type alias header pattern

packages/node/src/lib.rs                    # current host-only surface
packages/node/src/callbacks.rs              # provider adapters + tx-phase handles + the *In extractor pattern (lines 178+)
packages/node/src/providers.rs              # ContractProviders builder
packages/node/src/maintenance.rs            # existing mechanical wrappers (good template for new ones)
packages/node/src/types.rs                  # napi-side type wrappers

docs/RULES.md                               # workspace-level rules
docs/BINARY_SIZE.md                         # release profile + wasm-opt config
docs/rfcs/0005-providers-ergonomics-refactor.md   # context for current providers shape
docs/rfcs/0006-cross-ecosystem-ffi-ergonomics.md  # context for FFI seam (typed tx phases, builder)
```

### Hard constraints (carry forward from this session)

- **Audit before deciding**: enumerate alternatives + trade-offs in writing before modifying code. The host crate's API has 50+ public items — a refactor that "feels right" but isn't grounded in the actual call-graph of users (CLI, generated Rust contracts, planned napi binding) will produce churn.
- **No half-finished APIs**: don't ship a `DeployedContract` napi class without a working `.call(...)` method. Don't ship `deployContract` without a paired `findDeployedContract`. Each lifecycle entry point is incomplete on its own.
- **Discuss architecture trade-offs the moment a question surfaces**: if Q1/Q2/Q3 above feel ambiguous, propose 2–3 alternatives with trade-offs and ask. Don't pre-commit to a path that breaks the codegen contract.
- **Logical commits, only the tip needs to build**: split into chunks like `refactor(host): collapse DeployedContract + FoundContract` → `refactor(host): consolidate options structs` → `feat(packages/node): lifecycle wrappers (deploy/find/call)` → `feat(codegen/ts): expose runtimeIrCborBytes + witnessesCallback on Contract`.
- **No silent scope cuts**: if the audit reveals the refactor is bigger than expected, say so and ask before trimming.
- **Use bun, not npm**.
- **Codegen depends on runtime ONLY** — never `@moonproof/node` or `@moonproof/sdk`.
- **Generated code matches upstream compactc shape** — `Contract<PS, W>` + `circuits` + `initialState` + free `ledger()` only; lifecycle wrappers (`deploy` / `find` / `call` / `submit`) must NOT be emitted into the contract module.
- **`moonproof_host` is the canonical Rust orchestrator** — `@moonproof/node` is a thin wrapper. Don't add JS-only logic that should live in the host crate.

### Use-this-prompt-verbatim to start the next session

```
Continue moonproof — Phase A audit of `moonproof-host`'s public API
+ Phase B refactor for ergonomics + Phase C napi bindings in
`packages/node`. Read the "Pending — host crate audit + node
bindings" section of docs/HANDOVER.md FIRST — it has the full
sequencing, files to study, and architectural questions to answer.

Workflow:

1. Phase A — audit only (no code). Read every file in the "Files to
   read first" list. Walk through every host entry point. Note
   awkward shapes. Write the audit findings into a new "Audit
   results" subsection inside the "Pending" section of HANDOVER.md.
   Stop and present the audit to me.

2. After I OK the audit, Phase B — refactor moonproof-host. One
   logical commit per refactor topic (collapse DeployedContract /
   FoundContract; consolidate options; etc.). Workspace tests
   stay ≥ 1081 at the tip of every commit.

3. Then Phase C — napi bindings in packages/node. Mechanical
   wrappers over the cleaned host API. Decide Q1 / Q2 / Q3
   architectural questions (see HANDOVER) before writing — propose
   options, get OK.

4. Phase D — update crates/codegen/src/ts.rs to expose the new
   fields the napi lifecycle helpers structurally consume. Refresh
   snapshots.

5. Phase E — update crates/codegen/src/rust/ if Phase B touched the
   host API surface. Refresh snapshots.

6. Phase F — end-to-end verify. New packages/node/__test__/
   lifecycle.test.ts driving a generated counter through deploy →
   call → read.

Hard rules (in HANDOVER + memory):
- Audit before deciding; enumerate alternatives + trade-offs in writing
- No half-finished APIs (every lifecycle entry point complete)
- Discuss architecture trade-offs the moment a question surfaces
- Logical commits, only tip needs to build
- No silent scope cuts
- bun, not npm
- Codegen depends on runtime ONLY
- Generated code matches upstream compactc shape (no lifecycle
  wrappers in emitted Contract module)
- moonproof_host is the canonical Rust orchestrator;
  @moonproof/node is a thin wrapper
- Workspace tests ≥ 1081

What's done (don't redo):
- @moonproof/runtime full surface (napi + wasm) — 1:1 mirror of
  moonproof_runtime's pub items
- TS codegen rewritten to depend only on @moonproof/runtime; emits
  upstream-shape Contract<PS, W> + circuits + initialState + free
  ledger() + pureCircuits
- Generated TS validated against the real index.d.ts via tsc
  --noEmit (4/4 fixtures)
- Generated Rust + Rust emit-and-compile gate (4/4 fixtures)
- `packages/native-*` renamed to `packages/node-*` (chore commit
  5302a10)
- `packages/node` cleaned of runtime-API duplicates (commit
  8f5caff) — currently has providers + tx-phase + maintenance only;
  the lifecycle orchestrators are MISSING (intentionally — they
  need the host audit done first)
- Workspace [profile.release] size-optimized; napi 11M → 2.8M, wasm
  6.4M → 1.7M / 532K gzip; documented in docs/BINARY_SIZE.md

Audit findings will inform: should DeployedContract / FoundContract
collapse? should ledger_readers return ContractStateHandle?
should Counter<W> gain .deploy() / .find() methods? should
CircuitCallTx<W> shape change? Don't pre-decide; let the audit
surface the answers from the actual call sites (CLI consumers,
generated Rust template, planned napi consumers).
```

## Open follow-ups (deferred — out of "host audit + node bindings" scope)

- **TS template scaffold** — `templates/typescript/counter/` for `moonproof init --language typescript`. Mirrors `templates/rust/counter`; package.json with `@moonproof/runtime` dep + `@moonproof/sdk` / `@moonproof/node` dev-deps.
- **Cross-binary `Witnesses` class identity** — if Q1 above resolves to "(b) accept @moonproof/runtime's `Witnesses` class via napi", implement the `WitnessesIn` extractor (pattern in `packages/node/src/callbacks.rs::ProvenTxIn`).
- **`@moonproof/sdk` integration** — single ergonomic API that bridges generated `Contract<W>` (from @moonproof/runtime) to lifecycle helpers (from @moonproof/node). Lands AFTER the node bindings.
- **Sync watcher + state fold** in `@moonproof/node` — `Watcher` class wrapping `moonproof_host::sync::Watcher`, `fold_contract_actions` napi free fn. Useful for indexer-driven dapps; ship after deploy/call/find core.

## Cross-references

- [RULES.md](RULES.md) — non-negotiable rules.
- [VISION.md](VISION.md) — what's being built.
- [BINARY_SIZE.md](BINARY_SIZE.md) — runtime binary size optimization layers + reproduction.
- [`packages/runtime/README.md`](../packages/runtime/README.md) — `@moonproof/runtime` surface + dual-backend resolution.
