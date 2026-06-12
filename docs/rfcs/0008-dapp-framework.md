# RFC 0008 — Compact dapp framework: simulator-first testing, deployment journal, REPL, multi-language codegen

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-05-03 |
| Supersedes | 0003 (dapp framework), 0004 (contract codegen) |

## Summary

The Compact dapp framework is no longer a thing to be built — large parts of it shipped while RFCs 0003 and 0004 were still draft. Those two RFCs assumed a workspace state that no longer exists (JSON IR, no UniFFI bindings, no IrExecutable unifier, no codegen pipeline) and proposed crates that the implementation skipped (`moonproof-app-sdk` with a `MoonproofClient` builder). The shipped surface — `crates/cli`, `crates/codegen-{core,rust,build}`, `crates/runtime-ir`, `crates/runtime` (with `IrExecutable` as the unifier), `crates/simulator`, `crates/harness`, `crates/keystore`, `crates/wallet`, `crates/dapp-bridge`, `packages/sdk` and friends — already covers most of what the framework was supposed to deliver. What it does not yet cover is what 2024–2026 ecosystems (Foundry v1.0, Hardhat 3, Aztec TXE, cw-orchestrator, Stellar CLI, Sui v1.68.1, Anchor 1.0) have made table stakes: **cheatcoded in-process testing, fuzz + coverage, REPL, environment-agnostic test/deploy code, deployment journal with reconciliation, address aliases as first-class concept, multi-language typed clients**.

This RFC supersedes 0003 and 0004, deletes them from the index, and replaces them with an audit of the shipped surface + a concrete punch list of the remaining DX work organized around how every other framework in this generation collapses the boilerplate. Nothing here is "rip out and replace" — every proposal extends an existing crate, never substitutes for it.

## Why this supersedes 0003 + 0004

| RFC | Drift |
|---|---|
| 0003 | Proposes a `moonproof-app-sdk` crate with `MoonproofClient<P=DefaultProviders>` builder. Crate does not exist. The role it imagined is filled by **codegen-emitted typed Rust surfaces** (`crates/codegen-rust`) calling `moonproof_runtime::deploy_contract` / `find_deployed_contract` directly, plus the CLI that constructs providers per command. Builder pattern was the wrong abstraction. |
| 0003 | Proposes CLI verbs `moonproof new / call / test / watch / migrate`. Reality: `moonproof init`, `moonproof contract call`, no top-level `test`, no top-level `watch`, no `migrate`. CLI is much wider than 0003 imagined and uses different verbs. |
| 0003 | Proposes config in `[package.metadata.moonproof]` in `Cargo.toml`. Reality: `moonproof.toml` is the single config schema in `crates/config`. |
| 0004 | Says `runtime-ir.json` (JSON) end-to-end. Reality: `runtime-ir.cbor` (RFC 8949) end-to-end. Loader, codegen, fixtures, CLI all CBOR-only. |
| 0004 | Says compactc fork branch is `feat/json-ir-emitter`. Reality: fork emits CBOR; the JSON-emitter branch was only a transient implementation phase. |
| 0004 | Proposes seven plugins (Rust, TS, Python, Kotlin, Swift, Go, .NET). Reality: only `crates/codegen-rust` exists. Plugin protocol (`CodeGenRequest`/`CodeGenResponse`) is reserved in `crates/codegen-core/src/protocol.rs` but no out-of-process plugin runs. |
| 0004 | Generated method shape `deployed.increment().await`. Reality: `deployed.increment(&mut rng, options).await -> Result<FinalizedCallTxData<Value, Value>, _>`. Args/results are still `serde_json::Value`. |
| 0004 | Generated `Counter` is a stateless ZST exposing `Counter::deploy(providers, args)`. Reality matches in spirit (`crates/codegen-rust/tests/snapshots/counter_rs.snap`) but signatures are uglier than the RFC sketches. |

The cumulative drift is large enough that incrementally patching either RFC produces a confusing artifact. Cleaner to delete both, write one consolidated RFC against the actual baseline, and use the ecosystem evidence below to set the bar for what "complete" means.

## Current state — factual baseline

What ships **today** (verified against the working tree, 2026-05-03):

### Crates

- `crates/runtime` — `deploy_contract`, `find_deployed_contract`, `IrExecutable<W>`, `ContractProviders` typestate bundle + `ErasedProviders` Arc-of-dyn alias, `tx_phase::{UnprovenTx, ProvenTx, FinalizedTx}`, `submit_*`, `unproven_*`, `sync::{spawn, Watcher}`. `IrExecutable` is the unifier — drives both typed-codegen and dynamic IR deploy.
- `crates/runtime-ir` — CBOR loader for `runtime-ir.cbor` (RFC 8949). `RuntimeIr`, `Statement`, `Expression`, `AdtOpInvocation`, `Constructor`, `TypeDescriptor`, `from_path`, `from_cbor_slice`. `SUPPORTED_SCHEMA_VERSION = 1`.
- `crates/codegen-core` — type-mapping + `ContentAddressedManifest` + `IrLock` structural-diff. `TypedContractIR` bundle. `PROTOCOL_VERSION` reserved for plugin protocol.
- `crates/codegen-rust` — in-process Rust emitter (`quote!` + `syn` + `prettyplease`). Emits `<name>.rs` + `<name>.runtime-ir.cbor` sibling.
- `crates/codegen-build` — `build.rs` helper. Single line `moonproof_codegen_build::run()` regenerates Rust on `.compact` / `runtime-ir.cbor` / `manifest.toml` change.
- `crates/cli` — single binary `moonproof`. ~50 verbs across `init / dev / prove / wallet / keystore / faucet / toolchain / doctor / config / codegen / contract / build / deploy / completions / version`. Embeds templates via `include_dir`.
- `crates/simulator` — pure-Rust offline ledger simulator. Two layers: `Simulator` (full ledger replay) + `CircuitSimulator` (single contract circuit replay). Runs against `IrExecutable` directly.
- `crates/harness` — programmatic Bollard-driven local-dev harness. `Sandbox` / `SandboxBuilder` with UUID-suffixed parallel-safe naming. Pinned images for proof-server, indexer, node.
- `crates/keystore` — Argon2id + AES-256-GCM. `Secret<T>` zeroize-on-drop wrapper. Per-OS keychain bridges.
- `crates/wallet` — native Rust port of `@midnight-ntwrk/wallet-sdk`. `WalletFacade`, three sub-wallet state machines, BIP32/BIP44 derivation. HD verified against test vector 1.
- `crates/dapp-bridge` — loopback JSON-RPC bridge implementing `WalletConnectedAPI`. Refuses non-127.0.0.1/[::1]. Per-origin allow-list.
- `crates/indexer-client`, `crates/node-client` — GraphQL + Substrate-RPC clients.
- `crates/proof-server`, `crates/proof-backend`, `crates/prover` — proof-server library + protocol-compatible HTTP impl + ZKIR prover engine.
- `crates/ffi` — UniFFI proc-macro multi-language binding (cdylib + staticlib). Six host smoke tests passing (Python, Kotlin, Swift, Go, .NET, TypeScript via napi-rs). Ruby blocked upstream.
- `crates/witness-adapters`, `crates/config`, `crates/utils`, `crates/test-fixtures` — supporting crates.

### Packages

- `@moonproof/sdk` — drop-in for `@midnight-ntwrk/midnight-js-http-client-proof-provider` plus `connectWallet` for dApp connector flow.
- `@moonproof/native-{proof,runtime,wallet,indexer}` — NAPI-RS v3 + WASM bindings.
- `@moonproof/midnight-js-provider` — `window.midnight['com.moonproof.wallet']` shim for midnight-js dApps.

### CLI verb tree (compact)

```
moonproof init <name>             — clone+render template (rust|typescript), counter only
moonproof dev {start,stop,status,reset,logs}
moonproof prove {preimage,tx,check,k,fetch-params,circuit-info,version,versions,health,serve}
moonproof wallet {new,import,list,show,rename,delete,unlock,lock,export-pubkeys,
                  address,balance,transfer,register-dust,deregister-dust,coins,
                  account {add,list,show,remove},sync,pending,history,
                  rotate-password,export-seed,sign,verify}
moonproof keystore {change-password,migrate,export-seed,verify,path}
moonproof faucet {--keystore|--account|--address|--batch}
moonproof toolchain {install,list,use,verify}
moonproof doctor {--deep harness|keychain|toolchain|languages|all}
moonproof config {get,set,unset,list,path,edit}
moonproof codegen [--lang rust] [--check] [--watch]
moonproof contract {new,call,read,list,submit}
moonproof build [--no-codegen] [--no-cargo]
moonproof deploy [<name>...] [--force] [--wait] [--dry-run]
moonproof completions <shell>
moonproof version
```

### What state lands on disk

- `moonproof.toml` (project), `~/.config/moonproof/config.toml` (user) — layered.
- `zk/<contract>/{compiler/runtime-ir.cbor, runtime-ir.cbor, keys/, zkir/, contract/}` from compactc.
- `src/contracts/<name>.{rs,runtime-ir.cbor,ir.lock.json}` (or `OUT_DIR` mirror via build.rs).
- `.moonproof/deployments/<network>.toml` — flat TOML deployment cache (one entry per contract per network).
- `.moonproof/private-state.redb` — private-state via redb.
- `~/.compact/versions/<v>/<triple>/compactc` from `moonproof toolchain install`.
- Per-OS keystore JSON envelopes.

This is roughly **80% of what RFC 0003 + 0004 envisaged**, organized differently and using better primitives (CBOR, IrExecutable, codegen-emitted typed surface) than the RFCs imagined.

## What ecosystems teach us — synthesis

(Full research at <https://github.com/sashaab/moonproof-research-2026-05/> — every claim below carries citation in the audit reports merged into this RFC's notes. Compressed for the proposal itself.)

### Universal verb set every modern framework ships

`init` / `build` / `test` / `deploy` / `call` are the universal verbs. `console` (REPL) is in **every winning framework** (Foundry chisel, Hardhat console, Anchor shell). `verify` (source verification) is universal in EVM and Stellar. `inspect` is everywhere with different names (Foundry `forge inspect`, ink! `cargo contract info/storage/decode`). `migrate` is mostly absent in the new generation (Anchor still ships it, nobody else does).

### Universal pain points

1. **Slow inner loop from spawning a real local node**. Solved everywhere by an in-process VM: LiteSVM (Solana, 25× faster than `solana-test-validator`), `drink` (ink!), `cw-multi-test` (CosmWasm), TXE (Aztec), Foundry's anvil. Moonproof has `crates/simulator` already — it is the equivalent — but it is not yet the *recommended* test path; the rust template runs both `circuit_simulation.rs` (simulator) and an `#[ignore]`-gated `sandbox_integration.rs` (harness).
2. **Codegen drift**. Solved by auto-codegen on every build (Hardhat 3 typed artifacts, Anchor `target/types/`, `aztec codegen`, Stellar `contract bindings`). Moonproof's `build.rs` covers this for Rust; non-Rust hosts have no equivalent.
3. **Deployment tracking is ad-hoc**. Hardhat Ignition (resumable journal + reconciliation), cw-orchestrator (typed environment enum), Stellar `--alias`. Moonproof has a flat TOML cache (`.moonproof/deployments/<network>.toml`) which is fine for the simple case but not resumable on partial failure.
4. **No REPL** in the moonproof CLI. Foundry chisel + Hardhat console + Anchor shell are the productivity multiplier here; Stellar/ink!/CosmWasm/Sui all cite this as a gap.
5. **No fuzz / coverage / cheatcodes** for circuits. Foundry has fuzz + invariant + coverage built in (`forge test`, `forge coverage`); snforge does the same for Cairo. Aztec TXE provides cheatcodes via JSON-RPC oracles (`call_private`, `call_public`, `view_*`, `simulate_utility`, `advance_block_to`). The closest privacy-chain analog to what moonproof needs.
6. **Aliases are everywhere or nowhere**. Stellar made `--alias` first-class for contracts, networks, identities; Sui v1.68.1 added it (`Move.lock` automated address management). Moonproof has `[contracts.<name>]` aliases for contracts but networks and wallets are inconsistently named (the CLI accepts `--network <name>` and `--keystore <name>` but they're not surfaced as a unified concept).
7. **Cold-start install pain**. One-liner installers (`foundryup`, `aztec-up`, `starkup`, `solana-install`) are the 2025 norm. Moonproof's `moonproof toolchain install` covers compactc; the moonproof binary itself has no installer beyond `cargo install` or release tarballs.

### What ZK frameworks specifically have to handle

The cross-cutting ZK concerns moonproof must cover that EVM/Solana don't:

1. **Proving cost**. Local + remote prover paths (Risc Zero's Bonsai pattern). Mock prover for fastest dev iteration (Aztec TXE). Moonproof has both local (`InProcessProofProvider` / `LocalProofProvider`) and remote (`HttpProofProvider`) and offers a CLI signing-only path (`cliProofProvider`). Mock-prover-via-simulator is supported (the simulator skips proving entirely) but is not advertised as the recommended fast-iteration loop.
2. **Key/circuit lifecycle management**. Moonproof's `MidnightDataProvider` covers SRS prefetch + SHA-256 verification. `manifest.toml` with content-addressed digests is shipped in `crates/codegen-core/src/manifest.rs`.
3. **Witness handling**. Moonproof's codegen-emitted `<Name>Witnesses` trait + `Default<Name>Witnesses` ZST + `Mock<Name>Witnesses` test helper covers this — the only privacy-chain framework I have evidence of with a Mock-witnesses-as-first-class shape.
4. **Public/private function split**. Aztec's TXE mirrors the split in the test API (`call_private` vs `call_public`). Compact's circuit/witness split is conceptually similar but not yet reflected in moonproof's test API surface.
5. **Time-to-first-proof on cold start**. Moonproof prefetches via `prove fetch-params <k>`; not surfaced as a project-level "warm" command.

The takeaway: **moonproof has the building blocks**. What is missing is the integration — a small set of CLI verbs and crate features that compose the existing pieces into the workflows that other ecosystems made canonical.

## Non-goals

- **A new compiler.** `compactc` (the patched `salamaashoush/compact` fork emitting `runtime-ir.cbor`) stays the source of truth. We consume its outputs.
- **A `MoonproofClient` Rust crate.** The role 0003 invented for this is filled today by codegen-emitted typed surfaces + raw `moonproof_runtime::deploy_contract` for callers that want primitives. Adding a builder on top would be a fourth way to do the same thing. Skip.
- **A new RPC layer or hosted service.** No `moonproof-cloud`. Local-first.
- **Mainnet-blessed defaults.** Until mainnet audit lands, mainnet preset emits a banner.
- **Replacing `cargo test`.** `moonproof test` (proposed below) is a thin orchestrator that wraps `cargo test` + invokes the simulator's circuit-fuzz harness + optionally spins up a sandbox; not a parallel test runner.
- **Schema migration tooling for existing dapps.** The framework is additive; existing `moonproof_runtime::deploy_contract` callers continue to work.
- **A standalone library for parsing `.compact` source.** We parse `compactc`'s outputs (CBOR IR), not the source.

## Design pillars

Seven pillars, derived from the audit + ecosystem research:

### 1. The IR-driven `IrExecutable` is the framework's unifier

Every moonproof contract execution path goes through `IrExecutable<W>`:
- Codegen-emitted typed surface (`Counter::deploy(rng, providers, args, options)`) constructs an `IrExecutable` from the embedded CBOR + the user's `Witnesses` impl, then calls `moonproof_runtime::deploy_contract`.
- Dynamic CLI path (`moonproof contract call <name> <circuit>`) loads the IR from disk, builds an `IrExecutable`, dispatches witness calls to script/in-process backends.
- Simulator (`crates/simulator`) drives `IrExecutable::execute_circuit` directly without proving for the fast inner loop.
- TS path (`@moonproof/node-contracts`'s `DeployedFromIr`) wraps the same `IrExecutable` over NAPI.

This is the cw-orchestrator pattern brought to Compact: **same code runs against the in-process simulator, the bollard sandbox, and the live network**, because the contract's behavioral abstraction is an `IrExecutable`, not a per-environment client. RFC 0003's `MoonproofClient` was the wrong abstraction; `IrExecutable` is the right one and it shipped.

### 2. The simulator is the recommended fast inner loop

`crates/simulator` is moonproof's TXE. Today it is one of two test paths in the rust template; tomorrow it should be **the** test path, with the bollard sandbox as a bigger-hammer integration check (in line with how Aztec splits TXE tests vs `aztec sandbox` tests). The simulator already handles full ledger state + multi-tx flows + per-circuit replay; it is missing only cheatcodes, fuzz, and coverage to reach Foundry/Aztec parity.

### 3. Codegen is a plugin protocol from day one, even though only Rust ships now

`crates/codegen-core/src/protocol.rs` reserves `CodeGenRequest` / `CodeGenResponse` / `SerializableTypedContractIR` / `PROTOCOL_VERSION`. New emitters slot in as out-of-process child processes (the `protoc` model: emitter in its native language using its native AST library — `ts-morph` for TS, Jinja2 + black for Python, `quote!` + `prettyplease` for Rust). This is the Foundry-Rust approach: native idioms per language, common request/response wire format. Adding TypeScript next does not require touching the Rust emitter.

### 4. Aliases everywhere — uniform UX

Following Stellar's lead, every long-lived identifier (contract, network, wallet, account) is an alias resolvable from the CLI by name. Today moonproof half-does this:
- Contracts via `[contracts.<name>]` ✓
- Networks via `[networks.<name>]` ✓
- Wallets via `[wallet] default_keystore` ✓ but no `--wallet <name>` flag (it's `--keystore <name>`).

Tightening: rename `--keystore` → `--wallet` everywhere in the CLI (keep `--keystore` as a hidden alias for one minor version), surface `moonproof wallet use <name>` and `moonproof network use <name>` as session-level defaults written to the user-scope config (mirroring Stellar's `stellar keys use` / `stellar network use`).

### 5. Witnesses are first-class testing seams

Codegen already emits `Default<Name>Witnesses` (refuses any witness invocation), `Mock<Name>Witnesses` (test-time `.with(name, fn).with_const(name, observed, next_state).with_fallback(fn)`), and the `<Name>Witnesses` trait. The simulator should adopt these directly so tests look like:

```rust
let witnesses = MockCounterWitnesses::new()
    .with_const("local_count", 42u64, 43u64);
let mut sim = CircuitSimulator::deploy(Counter, witnesses)?;
sim.call("increment", Value::Null)?;
```

No additional witness types per simulator; same trait the production runtime consumes.

### 6. Deploy is journal-based and resumable

Today's `.moonproof/deployments/<network>.toml` is a flat write-on-success cache. Hardhat Ignition's reconciliation engine + Sui v1.68.1's `Move.lock` automated address management both prove that **journal + reconciliation** is the modern shape: every deploy step is a typed entry in a journal; on resume, the framework compares the new module against the journal and skips unchanged steps. Cheap to add on top of the existing TOML cache: extend the schema with a `[journal]` section, add `--resume` / `--continue` flags to `moonproof deploy`. cw-orchestrator's typed environment enum is the second-source design here.

### 7. Same code runs vs simulator / sandbox / live

cw-orchestrator's biggest single differentiator. The Rust user writes one deployment script; the same script runs against `cw-multi-test` (in-process), Osmosis Test Tube, or a live chain — chosen by environment, not code change. Moonproof's existing crate split makes this nearly free: provider impls are pluggable behind the `Providers` trait family. What is missing is a typed `TestEnv` enum that bundles "(providers bundle, network preset, wallet impl)" so a generic test fn like `fn deploy_and_call<E: TestEnv>(env: &mut E) -> Result<()>` runs uniformly across environments. Phase plan below.

## Proposed work items

Eleven items, ordered by ecosystem-evidence-weighted ROI. Each names the concrete crate change and the existing primitive it builds on. None are speculative — every one has a working precedent in the ecosystems surveyed.

### A. `moonproof console` — Compact REPL via embedded QuickJS

A real Compact REPL: load a `.compact` source, deploy it, then call its
circuits as JS expressions. Hardhat-console / chisel-tier UX brought to
Midnight without a `bun` / `node` dependency at runtime.

**Engine**: [`rquickjs`](https://crates.io/crates/rquickjs) embeds
QuickJS-NG into the moonproof binary. ~1MB binary delta, MIT/BSD-licensed,
ES2023 support (async/await, classes, Proxy, BigInt), millisecond startup,
direct host-function injection from Rust without NAPI marshaling. Single
binary distribution — `moonproof console` works on a fresh box.

**CLI surface**: `moonproof console [--network <name>] [--wallet <name>]`.

**Session shape**:

```js
moonproof v0.1.0 — connected to localdev (chain ws://127.0.0.1:9944)
wallet: dev (unlocked, balance 50000 NIGHT, 1234 DUST)

moonproof> const ir = await load("contracts/counter.compact")
moonproof> const c = await deploy(ir)
counter: deployed at 0xabc...
moonproof> await c.increment()
ok (block 1234)
moonproof> await c.round()
1n
moonproof> for (let i = 0; i < 10; i++) await c.increment()
moonproof> await c.round()
11n
moonproof> .save session.js
```

**Host functions injected at startup** (from Rust into the QuickJS context):

| JS surface | Rust call site |
|---|---|
| `compactc(source: string \| Path): Promise<IrHandle>` | shell out to compactc (toolchain-resolved), parse output dir |
| `load(path: string): Promise<IrHandle>` | `RuntimeIrHandle::from_path` → wrap as JS class |
| `deploy(ir: IrHandle, args?: object): Promise<DeployedContract>` | `moonproof_runtime::deploy_contract` w/ existing providers + IR-driven `IrExecutable` |
| `join(ir: IrHandle, addr: string): Promise<DeployedContract>` | `moonproof_runtime::find_deployed_contract` |
| `wallet.balance() / address() / faucet(n)` | reuses `commands::wallet` machinery |
| `network.use(name) / current()` | session-scoped switch |
| `tx(hash): Promise<Tx>` | reuses `commands::tx` |
| `snapshot.{save,load,list,drop}(id)` | layer-1 `LedgerSnapshot` from RFC item D |
| `console.log/error/dir` | rquickjs shim → `tracing` |

**Typed `c.increment()` via Proxy** — when `deploy()` resolves, the
returned `DeployedContract` is a JS `Proxy` whose `get(target, prop)`
trap looks `prop` up in the IR's `circuits[]` / `ledger[]` and returns
an async fn calling `IrExecutable::execute_circuit(prop, json_args)` /
the indexer query path. **No codegen step** — Proxy resolves circuit
names at runtime against the loaded IR. `Object.keys(c)` enumerates
circuit + ledger field names for tab completion.

**Why QuickJS instead of bun-spawn or pure-Rust grammar**:
- vs `bun repl` w/ injected context: no external dep, ~100x faster
  startup, single-binary distribution. Sidesteps the
  `@moonproof/node-contracts` wallet/balancing gap entirely — REPL
  calls Rust directly, not through NAPI.
- vs custom mini-grammar (chumsky / winnow): same engineering effort
  (~2 weeks) but vastly more capable. Loops, async, Proxy, all of JS.
  Users write real scripts, not constrained DSL.

**Async bridge**: rquickjs supports `AsyncContext` + `Promise`. Each
host fn returns a JS `Promise` whose body is a `tokio::spawn` task
running real Rust async (proof / indexer / node). Single tokio runtime
per session.

**Persistence**:
- History: `~/.config/moonproof/repl_history`
- `.save <file>` dumps the current session's command list to a `.js`
  file the user can re-run via `bun run` or replay via
  `.load-session <file>`

**What it WON'T do (v1)**:
- No npm imports at runtime — host fns provide everything; no
  `import "left-pad"`. Users that want full npm spawn `bun repl`
  separately.
- No real chain fork — `snapshot.*` is layer-1 simulator state, not
  on-chain rewind.
- No mainnet (banner refuses).
- No DevTools / debugger (rquickjs has minimal hooks).

**Crate layout**: new `crates/console/` (~1500 LOC). Depends on
`rquickjs`, `tokio`, `moonproof-runtime`, `moonproof-runtime-ir`,
`moonproof-codegen-core`, `moonproof-cli` (re-exports the wallet /
network / chain helpers it needs). The CLI binary `moonproof console`
just calls `moonproof_console::run(args)`.

**Why this beats every other path the RFC considered**:
- Cited as "what would have kept me on Hardhat" in the Solidity
  Survey 2025 by Foundry-converts. Hardhat console + chisel are the
  tier-1 productivity verbs missing in every privacy-chain stack.
- Aztec / Mina / Aleo / StarkNet have nothing equivalent.
- moonproof gets it for free because the IR-driven `IrExecutable` is
  already runtime-loadable — no per-contract codegen needed inside
  the REPL.

### B. `moonproof test` — top-level test orchestrator

Today: tests run via `cargo test` (project root), with the rust template adding two test files (one simulator, one sandbox). Best-in-class: `forge test` runs everything fast; `aztec test` runs Noir TXE tests; `cargo contract test --features e2e-tests` runs ink_e2e. None of them require the user to know the underlying test runner.

`moonproof test` shells out to:

1. `cargo test --lib` — fast unit tests + simulator-based circuit tests.
2. **Optionally** (`--integration` flag) `cargo test --test '*' -- --ignored` after auto-spinning the sandbox via `crates/harness::Sandbox::start_with(...)` and tearing it down on exit. Mirror `anchor test`'s auto-validator pattern.
3. **Optionally** (`--coverage`) wire `cargo-llvm-cov` for lcov + simulator-coverage merge.
4. **Optionally** (`--fuzz`) trigger the fuzz path described in item D.

Args: `moonproof test [<filter>] [--integration] [--coverage] [--fuzz <runs>] [--watch]`.

Why: removes "do I run cargo test or this other thing" friction; auto-spins sandbox so devs don't accidentally test against stale local state.

### C. `moonproof watch` — top-level watch mode

Today: `moonproof codegen --watch` + `moonproof wallet sync --watch` exist. Best-in-class is a single watch verb that re-runs an arbitrary command on file changes (`cargo watch -x test`). Users know this verb already.

CLI surface: `moonproof watch [--filter <pattern>] [--debounce <duration>] -- <command>`.

Defaults (no `<command>`): `moonproof build && moonproof test --integration=false`. Watches `.compact`, `runtime-ir.cbor`, `manifest.toml`, `*.rs`, `Cargo.toml`. 300ms debounce, matching `codegen --watch`'s existing pattern.

Implementation reuses `notify-rs` already pulled in by `crates/cli`.

### D. Cheatcoded simulator — circuit-level fuzz, mock witnesses, time travel

`crates/simulator` gains a `cheats` module exposing TXE-equivalent oracles:

```rust
pub trait Cheats {
    fn warp(&mut self, ts: Timestamp);
    fn roll(&mut self, height: BlockHeight);
    fn deal(&mut self, addr: &str, amount: u128);
    fn prank(&mut self, addr: &str);
    fn expect_revert(&mut self, with: ExpectedRevert);
    fn expect_emit(&mut self, with: ExpectedEvent);
    fn fork(&mut self, network: NetworkPreset, block: Option<BlockHeight>);
    fn snapshot(&self) -> SnapshotId;
    fn revert_to(&mut self, snap: SnapshotId);
    fn mock_witness<W>(&mut self, name: &str, witness: W);
    fn fuzz<A: Arbitrary>(&mut self, runs: usize, scenario: impl Fn(&mut Self, A));
    fn assume(&mut self, cond: bool);
}
```

Implemented over `Simulator` (layer 1) and `CircuitSimulator` (layer 2). The fuzz path uses [`arbitrary`](https://crates.io/crates/arbitrary) + [`proptest`](https://crates.io/crates/proptest) shrink to drive circuit args; integration with codegen-emitted typed args is a one-line `impl Arbitrary for CounterArgs` derive (auto-generated by codegen).

Coverage: `forge coverage`-style line coverage for circuit body IR. The simulator already walks the IR's `Statement`/`Expression` tree per circuit invocation; instrumenting that walk to record visited nodes is straightforward. Output as lcov for IDE integration.

Why: Foundry won EVM via cheatcodes + fuzz. snforge brought it to Cairo. Aztec brought it to ZK. Moonproof has the ground truth (a working IR-driven simulator) and is the framework best-positioned to do this for Compact.

### E. Deploy journal with reconciliation

Extend `.moonproof/deployments/<network>.toml`:

```toml
[contracts.counter]
status = "deployed"
address = "0x..."
tx_hash = "0x..."
block_height = 1234
deployed_at = "2026-05-03T12:34:56Z"
ir_hash = "<sha256>"
manifest_hash = "<sha256>"
compactc_version = "0.30.0"

[journal.counter]
state = "completed"
plan_hash = "<sha256>"
steps = ["compactc", "codegen", "submit-deploy", "wait-finalized"]

[journal.escrow]
state = "in-flight"
plan_hash = "<sha256>"
steps = ["compactc", "codegen", "submit-deploy"]
last_step = "submit-deploy"
last_error = "Not enough Dust"
retry_count = 3
```

`moonproof deploy --resume` continues from the last failed step, re-validates inputs against the recorded `plan_hash`, and surfaces a typed mismatch error if the plan changed since the last run (Hardhat Ignition's reconciliation engine, simplified for moonproof's flatter shape).

`moonproof deploy --plan` (existing `--dry-run` upgrade) emits the typed plan as JSON for CI gating.

Implementation: `crates/cli/src/commands/deploy.rs` already does step-by-step orchestration; this is a serialization + resume bracket on top.

### F. Multi-language codegen — TypeScript first

Implement the plugin protocol that `crates/codegen-core/src/protocol.rs` reserved. First plugin: **TypeScript**, written in TypeScript, packaged as `@moonproof/codegen-ts`, distributed via npm.

Wire format: protobuf or bincode (decision deferred; protobuf wins on cross-language ergonomics, bincode on Rust-side simplicity). The `CodeGenRequest` carries a `SerializableTypedContractIR` (already defined). Response is a list of `GeneratedFile { path, content_bytes }`.

Plugin discovery: `[codegen.plugins] ts = "moonproof-codegen-ts"` in `moonproof.toml`. The CLI spawns the plugin via `which moonproof-codegen-ts` or a configured npm script; passes the request on stdin; reads the response on stdout. Same pattern protoc uses; same pattern Stellar's `stellar contract bindings typescript` uses internally.

Generated TS shape (sketch — to be settled against community-SDK conventions surveyed in research):

```ts
export const Counter = {
  name: "counter",
  zkArtifactsAt: "./zk/counter",
  circuits: ["increment"] as const,
};

export class CounterClient {
  constructor(private readonly inner: DeployedFromIr) {}
  static async deploy(providers: ContractProviders, args?: CounterArgs): Promise<CounterClient> { ... }
  static async join(providers: ContractProviders, addr: ContractAddress): Promise<CounterClient> { ... }
  async increment(): Promise<CallReceipt> {
    return this.inner.call("increment", null);
  }
  ledger(): CounterLedger { ... }
  address(): ContractAddress { ... }
}
```

Subsequent plugins (Python, Kotlin, Swift, Go, .NET) ride on the multi-language FFI work's UniFFI surface — the typed wrapper there bridges to `IrExecutable` via UniFFI's `Arc<dyn Witnesses>` callback. Adding a new emitter is a new package; **does not require touching `crates/codegen-rust` or `crates/codegen-core`**.

CLI: `moonproof codegen --lang ts` becomes valid; `--lang all` invokes every configured plugin.

### G. TypeScript template parity

The shipped TS template is a stub (`console.log('hello from moonproof');`). Replace with a working scaffold that:

1. Has a working `package.json` with deps on `@moonproof/sdk` + `@moonproof/native-{proof,runtime,wallet}`.
2. Ships a `src/deploy.ts` script that uses `connectWallet` + the codegen-emitted typed surface (post-item-F) to deploy + call the counter.
3. Ships a `tests/` directory using Vitest + the codegen-emitted client.
4. Has a `dev` script that wraps `moonproof dev start` + `moonproof codegen --lang ts --watch`.

Without item F's TypeScript codegen, this template stays a stub. So G blocks on F.

### H. Aliases tightening

Rename `--keystore <name>` → `--wallet <name>` everywhere. Keep `--keystore` as hidden alias for one minor version. Add:

- `moonproof wallet use <name>` — sets `[wallet] default_keystore` in user-scope config.
- `moonproof network use <name>` — sets `[networks.default]` in user-scope config (new field).
- `moonproof contract use <name>` — sets `[contracts.default]` (also new) so `moonproof contract call increment` works without re-naming the contract every invocation when a project has only one.

Affected files: `crates/cli/src/cli.rs` (clap), `crates/cli/src/config/resolver.rs`, every command file that reads `args.keystore` (~20 sites grep-ed).

Why: Stellar's CLI ships a 30% smaller surface than Anchor's because aliases + `use` collapse the per-command `--network --account --contract` boilerplate. Lowest-effort highest-payoff DX win.

### I. `moonproof tx <hash>` and `moonproof contract inspect <name>`

Two inspect verbs:

- `moonproof tx <hash>` — fetches a finalized tx by hash via the indexer client, decodes via the IR's typed args/results, prints a Foundry-`cast tx`-style summary (block, fees in dust, ops, witnesses invoked, decoded args). JSON via `--json`.
- `moonproof contract inspect <name>` — equivalent of `forge inspect`. Surfaces compactc version, IR hash, manifest digests, ledger schema, circuit names + signatures, deployed address (if any) + on-chain VK match status.

Both ride on existing infrastructure: `crates/indexer-client` for the GraphQL queries, `crates/runtime-ir` for the typed IR walk, `crates/codegen-core::TypedContractIR` for the layout. ~300 LOC each.

Why: every winning framework has these. `forge inspect`, `anchor account`, `cast tx`. They are the bridge between dev-time and operations.

### J. `moonproof verify` — verifier-key + on-chain reconciliation

Stellar's `stellar contract verify` and Foundry's `forge verify-contract` patterns: ensure the deployed contract on-chain matches the local build artifact.

`moonproof verify <contract>` queries the deployed contract's verifier key, computes the local manifest's verifier key digest, and reports match / mismatch. On mismatch, surfaces the exact diff (which circuit's VK changed, what the local build hash is vs on-chain).

Implementation: ~150 LOC over `crates/runtime/src/find_deployed_contract::verifier_keys_equal` + `crates/codegen-core::ContentAddressedManifest`.

Why: post-deploy drift is a real production concern (CI deploys with old keys, on-chain has new contract, debugging is painful). Cheap to add.

### K. `moonproof warm` — proactive SRS + key prefetch

Cold-start time-to-first-proof is a known ZK foot-gun. SRS files are gigabytes; verifier/prover keys are megabytes. Currently `moonproof prove fetch-params <k>` exists, and key load is on-demand inside the simulator/runtime.

`moonproof warm [<contract>...]` walks every `[contracts.*]`, computes the union of required SRS sizes from each contract's IR, prefetches everything (parallel), warms the proof-server's in-memory key cache via a `POST /warm` endpoint (new on the proof server). Reports timing per stage.

Useful as a CI prelude (warm cache once per workflow run) and as a "before I start coding" command for first-time clones.

## Phased rollout

| Phase | Scope | Gate |
|---|---|---|
| **Already shipped** | Items 0003+0004 thought were proposals: the IrExecutable unifier, codegen pipeline, CLI v1, simulator, harness, keystore, dapp-bridge, multi-language UniFFI bindings, NAPI packages, sdk packages. | n/a (in tree). |
| **A** | Item H (aliases tightening) | Item-A-J ordering by raw effort. H is a 1-day change with the highest UX win per LOC. |
| **B** | Item E (deploy journal + reconcile) | Builds on existing `commands/deploy.rs`. ~2 days. |
| **C** | Item D (cheatcoded simulator + fuzz + coverage) | The Foundry/Aztec parity work. ~2 weeks. |
| **D** | Item B (`moonproof test`) | Depends on C for fuzz integration. ~1 week. |
| **E** | Item A (`moonproof console` REPL) | Standalone. ~1.5 weeks. |
| **F** | Item C (`moonproof watch`) | Standalone, ~3 days. |
| **G** | Item I (`moonproof tx` + `contract inspect`) | Standalone. ~1 week. |
| **H** | Item J (`moonproof verify`) | Standalone. ~3 days. |
| **I** | Item K (`moonproof warm`) | Standalone. ~3 days. |
| **J** | Item F (TS codegen plugin) | Decision on wire format (protobuf vs bincode). ~3 weeks for v1 emitter + plugin runner. |
| **K** | Item G (TS template parity) | Blocks on J. ~1 week. |

A → I are pure-Rust changes; J + K bring in the multi-language story. Total work ~10 weeks if serialized, less in parallel. None of these requires upstream compactc changes; the patched fork already emits everything the codegen needs.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-05-03 | Supersede 0003 + 0004 with this RFC | Format drift (JSON→CBOR), abstraction drift (no MoonproofClient — IrExecutable is the unifier), surface drift (CLI shipped much wider than 0003's six verbs). Patching either RFC into shape costs more than rewriting against the actual baseline. |
| 2026-05-03 | No `moonproof-app-sdk` crate | The role 0003 imagined (six-provider bundle behind a builder) is filled today by codegen-emitted typed surface + raw `moonproof_runtime::deploy_contract`. Adding a builder on top is a third API for the same operation. |
| 2026-05-03 | CBOR is the canonical IR wire format | `runtime-ir.cbor` shipped; `runtime-ir.json` was a transitional implementation. Schema spec (`compact/doc/runtime-ir.md`) is shared between formats; only the on-disk format is CBOR. |
| 2026-05-03 | Plugin protocol from day one even with one emitter | The `protoc` lesson: emitter-per-language in native idioms beats one-Rust-template-per-language sprawl (OpenAPI Generator antipattern). `crates/codegen-core/src/protocol.rs` already reserves the wire types. |
| 2026-05-03 | Simulator is *the* recommended test path | Aztec TXE / LiteSVM / drink / cw-multi-test are all winning the same way: in-process VM beats a real local node for the inner loop. Moonproof's simulator already exists; just needs cheatcodes + fuzz + coverage to match. |
| 2026-05-03 | Aliases everywhere, Stellar-style | `stellar` CLI lands a 30% smaller surface than Anchor's because every long-lived identifier is alias-resolvable. Lowest effort, highest UX payoff. |
| 2026-05-03 | Deploy journal modeled after Hardhat Ignition | Resumability is a 2026 framework table-stake; Ignition reconciliation is the cleanest design we surveyed. |
| 2026-05-03 | Test-environment polymorphism via `IrExecutable` not via builder generic | cw-orchestrator's "same code runs vs mock/test-tube/live" pattern is achievable for moonproof because `IrExecutable<W>` is environment-agnostic. The decision is to surface this as a documented pattern, not a separate trait — users compose `(providers, executable)` for whichever environment. |

## References

### Codebase

- `crates/runtime/src/lib.rs:90-198` — runtime public surface.
- `crates/runtime/src/ir_executable.rs:42-94` — IrExecutable definition.
- `crates/runtime-ir/src/lib.rs`, `crates/runtime-ir/src/loader.rs` — CBOR loader.
- `crates/codegen-core/src/{lib.rs,load.rs,protocol.rs,manifest.rs,lock.rs}` — codegen pipeline core.
- `crates/codegen-rust/src/lib.rs:60-139`, `crates/codegen-rust/tests/snapshots/counter_rs.snap` — Rust emitter + golden output.
- `crates/cli/src/cli.rs:24-200` — CLI verb tree.
- `crates/cli/src/commands/{build.rs,codegen.rs,deploy.rs,contract/call.rs}` — orchestration.
- `crates/simulator/src/{simulator.rs,circuit.rs}` — two-layer simulator.
- `crates/harness/src/{spec.rs,orchestrator.rs,sandbox.rs}` — bollard harness.
- `crates/keystore/src/{cipher.rs,format.rs,kdf.rs}` — keystore format.
- `crates/wallet/src/lib.rs:660-689` — wallet facade.
- `crates/dapp-bridge/src/{rpc.rs,server.rs}` — loopback dapp-connector.
- `templates/{rust,typescript}/counter/` — current template surface.
- `docs/IR_COVERAGE.md` — IR variant coverage matrix.
- `docs/HANDOVER.md` — live workspace state.

### Ecosystem

- Anchor 1.0: <https://www.anchor-lang.com/docs/updates/release-notes/0-31-0>
- Foundry v1.0: <https://www.paradigm.xyz/2025/02/announcing-foundry-v1-0>
- Why Foundry won: <https://www.rick.build/blog/why-foundry-won>
- Hardhat 3 release: <https://github.com/NomicFoundation/hardhat/releases/tag/hardhat@3.0.0>
- Hardhat Ignition: <https://hardhat.org/ignition/docs/getting-started>
- Aztec TXE testing: <https://docs.aztec.network/guides/developer_guides/smart_contracts/testing_contracts/testing>
- Aztec starter: <https://github.com/AztecProtocol/aztec-starter>
- cw-orchestrator: <https://github.com/AbstractSDK/cw-orchestrator>
- cw-multi-test: <https://github.com/CosmWasm/cw-multi-test>
- ts-codegen (CosmWasm): <https://github.com/hyperweb-io/ts-codegen>
- Stellar CLI: <https://developers.stellar.org/docs/tools/cli/stellar-cli>
- Stellar contract lifecycle: <https://developers.stellar.org/docs/tools/cli/cookbook/contract-lifecycle>
- ink_e2e: <https://use.ink/docs/v6/contract-testing/end-to-end-e2e-testing/>
- Sui automated address management: <https://docs.sui.io/concepts/sui-move-concepts/packages/automated-address-management>
- Risc Zero remote proving (Bonsai): <https://dev.risczero.com/api/1.1/generating-proofs/remote-proving>
- snforge cheatcodes: <https://foundry-rs.github.io/starknet-foundry/testing/using-cheatcodes.html>
- Solidity Survey 2025: <https://www.soliditylang.org/survey-2025/>
- LiteSVM Anchor testing: <https://www.anchor-lang.com/docs/testing/litesvm>
- Surfpool (Solana): <https://github.com/solana-foundation/surfpool>
- Foundry chisel: <https://getfoundry.sh/chisel/overview/>
- Forge book — cheatcodes: <https://getfoundry.sh/cheatcodes/>

### Internal

- `docs/RULES.md` — non-negotiable engineering rules. §1 (no silent scaffolding), §2 (no workarounds), §6 (Rust core thin wrappers), §14 (no RFC numbers in code).
- `docs/VISION.md` — phase plan + master tracker.
- `docs/CONTEXT.md` — multi-session workflow.
- `docs/dapp-integration.md` — two-path dApp integration model (loopback + deep-link).
- `docs/rfcs/0001-multi-language-ffi-bridges.md` — sibling RFC; UniFFI bindings ship over moonproof's Rust crates (this RFC's items F+G ride on top).
- `docs/rfcs/0002-cli-env-and-wallet-management.md` — Implemented; underpins this RFC's keystore + wallet + harness assumptions.
- `docs/rfcs/0005-providers-ergonomics-refactor.md` — Implemented; defines the typestate `ContractProviders` builder this RFC's `TestEnv` polymorphism rides on.
- `docs/rfcs/0006-cross-ecosystem-ffi-ergonomics.md` — Implemented per HANDOVER 2026-05-01.
- `docs/rfcs/0007-wallet-app-desktop-mobile.md` — sibling RFC; wallet desktop/mobile apps consume the same SDK packages this RFC's TS template targets.
