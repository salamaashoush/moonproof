# RFC 0004 — Per-contract typed bindings (`moonproof-codegen`)

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Phase | Post-RFC 0003 (dapp framework), depends on RFC 0001 (FFI bridges) for non-Rust output |
| Supersedes | — |

## Summary

Generate idiomatic, typed per-contract clients in every language moonproof supports, from the artifacts `compactc` already emits. After this RFC lands, a developer with a compiled `counter.compact` runs `moonproof codegen` once and gets:

- **Rust**: a `Counter` struct implementing `ContractExecutable`, plus a `CounterClient` exposing `counter.increment().await` and `counter.round().await -> u64`.
- **TypeScript**: a `CounterClient` class with the same surface, typed against the contract's circuits and ledger.
- **Python / Kotlin / Swift / Go / .NET**: same shape via RFC 0001's UniFFI bindings.

Today every language hand-writes the equivalent. `crates/runtime/src/executables/counter.rs` and `mint.rs` are 200+ LOC each of mechanical translation from the compactc-emitted `contract/index.js` into a Rust `ContractExecutable`. RFC 0003's "How to call a contract from downstream code" recipe (HANDOVER.md "How to call…" section) explicitly notes these are hand-written today and that "a future `#[derive(MoonproofContract)]` macro is noted as out-of-scope" of RFC 0003. This RFC fills that hole, generalized to every host language.

The framework story across RFCs becomes:

| Layer | Owns |
|---|---|
| RFC 0001 | Multi-language FFI surface for the Rust core |
| RFC 0002 | CLI environment + wallet management |
| RFC 0003 | Opinionated SDK + framework + templates |
| **RFC 0004 (this)** | **Per-contract typed bindings, every language, from one source** |

Together they form the "best-in-class multi-language Compact and Midnight framework" — moonproof becomes the only stack where one Compact contract source ships as idiomatic typed clients in seven languages with zero hand-written ABI plumbing.

## Motivation

### The ABI plumbing today is hand-written and language-specific

Every Compact contract that moonproof can deploy needs a Rust `ContractExecutable` impl. The two examples in tree are illustrative:

- **`crates/runtime/src/executables/counter.rs`** — implements `ContractExecutable` for a single-circuit, no-private-state, no-witness contract. The smallest possible case.
- **`crates/runtime/src/executables/mint.rs`** — implements the same trait for a coin-emitting contract. ~10 unit tests cover circuit-id listing, embedded-VK passthrough, initialize state, arg validation, output emission, per-contract token color, popeq read capture, and arg encoding (HANDOVER.md "Slice B — `MintExecutable`" section).

Both are mechanical translations of what `contract/index.js` already encodes — the VM op sequence, the circuit signature, the ledger field types. The translation is currently performed by a human reading the JS and typing the Rust equivalent. Every byte of the op sequence is an opportunity to introduce a translation bug; HANDOVER.md's "Contract-runtime capstone gotchas" section catalogues six specific footguns from the existing translations (transcript partitioning, gather→verify mode flips, deterministic-RNG contract-address collisions, etc.).

The same translation will happen seven times — once per host language RFC 0001 ships — unless we automate it.

### `compactc` already emits enough structure to generate from

The fixture at `crates/test-fixtures/contracts/counter/` carries everything the codegen needs:

- **`compiler/contract-info.json`** — declares `compiler-version: 0.30.0`, `language-version: 0.22.0`, `runtime-version: 0.15.0`, and the circuits array with name + pure/proof flags + arguments + result-type. For counter (line 5-18):
  ```json
  "circuits": [{
    "name": "increment", "pure": false, "proof": true,
    "arguments": [],
    "result-type": { "type-name": "Tuple", "types": [] }
  }]
  ```
- **`contract/index.d.ts`** — TypeScript types. Counter's `Ledger` (line 21-23) is just `readonly round: bigint`; `ImpureCircuits<PS>` (line 6-8) declares `increment(context): CircuitResults<PS, []>`. Already typed, already correct.
- **`contract/index.js`** — emits literal VM op sequences as JS object literals. Counter's constructor (line 117-124):
  ```js
  __compactRuntime.queryLedgerState(context, partialProofData, [
    { push: { storage: false, value: ...new CompactTypeUnsignedInteger(255n, 1).toValue(0n)... } },
    { push: { storage: true,  value: ...new CompactTypeUnsignedInteger(...18446744...n, 8).toValue(0n)... } },
    { ins:  { cached: false, n: 1 } }
  ]);
  ```
  And `_increment_0` (line 137-148):
  ```js
  [
    { idx:  { cached: false, pushPath: true, path: [{ tag: 'value', value: ... }] } },
    { addi: { immediate: 1 } },
    { ins:  { cached: true, n: 1 } }
  ]
  ```
  These map 1:1 onto `midnight_onchain_runtime::ops::Op<...>` variants. `MintExecutable`'s op sequence (HANDOVER.md "Lessons learned this session") explicitly notes "byte-for-byte equivalent to what `mint.compact`'s `_mint_0` emits in JS" — the translation is mechanical because the inputs are mechanical.

Three structured artifacts. One generator.

### One source produces every host language

Per-contract bindings are the leverage point that distinguishes this framework from a "wrapper around midnight-js." midnight-js stops at TS bindings because compactc emits TS. Moonproof can go further because:

- The Rust runtime understands the underlying ZKIR + ledger types directly (no TS dependency at runtime).
- RFC 0001 ships the Rust runtime in seven languages.
- RFC 0003 ships the SDK that hosts contract calls.
- RFC 0004 (this) generates the typed wrappers that let users call `counter.increment()` instead of `client.call("increment", &[])`.

CosmWasm's `ts-codegen` is the closest prior art (RFC 0003 cross-references it). It generates TS clients from `cargo schema` JSON. We do the same with one input artifact set producing seven outputs.

### "Best-in-class" framing — what specifically is best?

Concretely:

- **Anchor (Solana)**: TS client from IDL JSON. One language.
- **Hardhat / Foundry + typechain (EVM)**: TS clients from ABI JSON. Increasingly Rust support via foundry-rs but not first-class.
- **CosmWasm + ts-codegen**: TS only.
- **Soroban (Stellar)**: `stellar contract bindings typescript --network ... --id ...`. TS only as of v22; Rust support is a `#[contractclient]` macro that lives in the compiler's output rather than as an external generator.
- **ink! + typechain-polkadot**: TS clients from ABI metadata. JS-first.

Every existing platform stops at one or two languages. Moonproof being the only platform with a unified Rust-core / multi-language story (RFC 0001) means the codegen story can also be unified — one input, seven outputs, no per-language reimplementation. That's the "best-in-class" claim. It's not bigger than what any one platform offers; it's a wider matrix than any single platform attempts.

## Non-goals

- **A new compiler or compactc fork.** The `compactc` toolchain owns Compact-source compilation. We consume its outputs; we do not reproduce its frontend.
- **Generating witness implementations.** Witnesses are application logic — the contract author owns the body of `getMessage()` etc. The codegen emits a `Witnesses` trait/interface; the user implements it. Same as Anchor's IDL doesn't generate handler bodies.
- **Replacing `ContractExecutable` with a derive macro.** A `#[derive(MoonproofContract)]` macro is appealing but would require a Compact source available at Rust compile time — not the case for the typical user (compactc runs ahead of cargo). Codegen-as-a-step matches how the existing toolchain ships and lets the same flow generate non-Rust outputs.
- **Live-reload codegen.** `moonproof watch` (RFC 0003) regenerates on `.compact` changes; we don't ship a separate file-watcher in this RFC.
- **Schema migration tooling.** When a contract author renames a circuit, generated client code breaks. We do not auto-migrate user code; we report the breaking change at codegen time.
- **Cross-contract IDL discovery.** RFC 0003's `findDeployedContract` already locates a contract by address; this RFC does not introduce a registry of "all contracts ever published." Each project's `moonproof.toml` declares the contracts it cares about.
- **A standalone library for parsing `.compact` source.** We parse `compactc`'s outputs, not the source.

## Background — what's hand-written today

`crates/runtime/src/executables/counter.rs` exists because there is no codegen. The hand-written equivalents prove what every consumer would otherwise pay:

| Concern | Hand-written today | Generated by this RFC |
|---|---|---|
| `circuit_ids()` listing | `vec![increment_circuit_id()]` literal | from `contract-info.json::circuits[]` |
| Per-circuit op sequence (`extract_public_transcript`) | hand-typed `Vec<Op<...>>` byte-matching `index.js` | mechanical translation of `index.js`'s op-list literals |
| Embedded VK | `with_verifier_key(...)` builder taking the loaded `.verifier` bytes | inlined as a `const VERIFIER_KEY: &[u8] = include_bytes!(...)` |
| Constructor execution | `initialize(...)` running the Compact-emitted op sequence via `run_gather` | generated `initialize` calling the same op sequence |
| Arg encoding | `MintArgs::to_aligned_values(...)` per-argument hand-coded | generated from `circuits[].arguments[]` types |
| Result decoding | `ExecuteCircuitResult { result: ..., ... }` tuple-unpacking | generated decoder per `circuits[].result-type` |
| State reads | `Counter::ledger(state).round` (TS) / hand-written `query_state` field selectors (Rust) | typed accessor per `Ledger` field in `index.d.ts` |
| Cross-language consistency | impossible — each language is a separate hand port | one source defines the type mapping table |

The hand-written counter executable is 169 LOC. The hand-written mint executable is ~280 LOC. Per RFC 0001's six target languages plus existing Rust + TS, the same surface is `~280 × 7 = 1,960` LOC of hand-written ABI plumbing per non-trivial contract. The codegen replaces all of it.

## Proposed architecture

### Three-stage pipeline

```
                ┌──────────────────────────────────────┐
                │ compactc output (per contract)       │
                │   • compiler/contract-info.json      │
                │   • contract/index.d.ts              │
                │   • contract/index.js                │
                │   • zkir/<id>.{zkir,bzkir}           │
                │   • keys/<id>.{prover,verifier}      │
                └──────────────────┬───────────────────┘
                                   │ parse
                                   ▼
                ┌──────────────────────────────────────┐
                │ Stage 1: parse_artifacts             │
                │   crates/codegen-parser              │
                │                                      │
                │ Reads the three text artifacts.      │
                │ Emits a structured ContractIR — the  │
                │ language-neutral middle form.        │
                └──────────────────┬───────────────────┘
                                   │ ContractIR
                                   ▼
                ┌──────────────────────────────────────┐
                │ Stage 2: type_mapping                │
                │   crates/codegen-types               │
                │                                      │
                │ Maps Compact types (UInt64,          │
                │ ContractAddress, Tuple, etc.) to     │
                │ each target language's idiomatic     │
                │ equivalent. One canonical mapping    │
                │ table; per-language emitters         │
                │ consult it.                          │
                └──────────────────┬───────────────────┘
                                   │ TypedContractIR
                                   ▼
                ┌──────────────────────────────────────┐
                │ Stage 3: emit_<language>             │
                │   crates/codegen-rust                │
                │   crates/codegen-ts                  │
                │   crates/codegen-uniffi-py           │
                │   crates/codegen-uniffi-kotlin       │
                │   crates/codegen-uniffi-swift        │
                │   crates/codegen-uniffi-go           │
                │   crates/codegen-uniffi-cs           │
                │                                      │
                │ Each takes the TypedContractIR and   │
                │ emits idiomatic source files.        │
                └──────────────────────────────────────┘
                                   │
                                   ▼
                ┌──────────────────────────────────────┐
                │ user's project                       │
                │   src/generated/counter.rs           │
                │   bindings/ts/counter.ts             │
                │   bindings/python/counter.py         │
                │   bindings/kotlin/Counter.kt         │
                │   bindings/swift/Counter.swift       │
                │   ...                                │
                └──────────────────────────────────────┘
```

Three stages, each independently testable. Adding a new language is a matter of writing one new emitter against `TypedContractIR` — no parser changes, no type-mapping changes.

### Crate layout

```
moonproof/
├── crates/
│   ├── codegen-parser/          ← Stage 1: artifact → ContractIR
│   │   └── src/lib.rs           ← parses contract-info.json + index.d.ts + index.js
│   │
│   ├── codegen-types/           ← Stage 2: type mapping table
│   │   └── src/lib.rs           ← single source of truth for "UInt64 maps to..."
│   │
│   ├── codegen-rust/            ← Stage 3: Rust emitter
│   │   └── src/lib.rs           ← generates ContractExecutable + Client struct
│   │
│   ├── codegen-ts/              ← Stage 3: TS emitter (NAPI binding consumer)
│   │   └── src/lib.rs           ← generates a TS package layout
│   │
│   ├── codegen-uniffi-py/       ← Stage 3: Python emitter
│   │   └── src/lib.rs
│   │
│   ├── codegen-uniffi-{kotlin,swift,go,cs}/
│   │   └── src/lib.rs
│   │
│   └── cli/                     ← extended (RFC 0002+0003 introduced this)
│       └── src/codegen.rs       ← `moonproof codegen` subcommand
```

Why so many crates? Because the alternative — one monolithic `moonproof-codegen` crate — would force every binding's host-language formatter library (e.g., `prettier-rs` for TS, `black`-equivalent for Python) into the same dep tree. Per-language crates let each emitter pick its own toolchain. Anyone wanting only the Rust emitter pulls only `codegen-parser` + `codegen-types` + `codegen-rust`.

The CLI subcommand wraps all of them; library users can pick and choose.

## Component detail

### Stage 1: artifact parsing → `ContractIR`

`ContractIR` is the structured shape every emitter consumes. Sketch:

```rust
// crates/codegen-parser/src/lib.rs
pub struct ContractIR {
    pub compiler_version: String,            // "0.30.0"
    pub language_version: String,            // "0.22.0"
    pub runtime_version: String,             // "0.15.0"
    pub circuits: Vec<CircuitIR>,
    pub witnesses: Vec<WitnessIR>,
    pub ledger_fields: Vec<LedgerFieldIR>,   // from index.d.ts's `Ledger` type
    pub constructor: ConstructorIR,
    pub source_hash: [u8; 32],               // sha256(contract-info.json + index.js)
}

pub struct CircuitIR {
    pub name: String,                        // "increment"
    pub pure: bool,                          // false
    pub proof: bool,                         // true
    pub arguments: Vec<TypedField>,
    pub result_type: CompactType,            // Tuple([])
    pub op_sequence: Vec<OpIR>,              // parsed from index.js
    pub partition: TranscriptPartition,      // guaranteed/fallible split (existing concept)
    pub embedded_vk_bytes: Option<Vec<u8>>,  // from keys/<id>.verifier if present
}
```

The parser has three sub-modules:

1. **`info_parser`** — reads `contract-info.json` via `serde_json`. Trivial.
2. **`type_parser`** — reads `index.d.ts` via a TS-AST parser (`swc_ecma_parser` or similar). Extracts the `Ledger` interface and the `Witnesses<PS>` shape. Cross-validates against `contract-info.json` (any mismatch is a hard error — they should be siblings of the same compactc invocation).
3. **`op_parser`** — reads `index.js` via the same SWC parser. Locates `__compactRuntime.queryLedgerState(context, partialProofData, [...])` calls. Parses each op-list literal into a `Vec<OpIR>`. Maps JS object literals (`{ idx: {...} }`, `{ ins: { cached, n } }`, `{ addi: { immediate } }`, etc.) onto Rust `OpIR` variants.

The op parser is the load-bearing piece; the rest is straightforward serde / AST walking. See "Risks" below for what happens when compactc changes its emitted JS shape.

### Stage 2: type mapping

`crates/codegen-types` maintains a single mapping table from Compact's type system to each target language. The table is:

| Compact type | Rust | TS | Python | Kotlin | Swift | Go | C# |
|---|---|---|---|---|---|---|---|
| `UInt(255)` (1 byte) | `u8` | `number` | `int` | `UByte` | `UInt8` | `uint8` | `byte` |
| `UInt(65535)` (2 bytes) | `u16` | `number` | `int` | `UShort` | `UInt16` | `uint16` | `ushort` |
| `UInt(...)` (8 bytes) | `u64` | `bigint` | `int` | `ULong` | `UInt64` | `uint64` | `ulong` |
| `UInt(...)` (16 bytes) | `u128` | `bigint` | `int` | `BigInteger` | `UInt128`* | `*big.Int` | `BigInteger` |
| `Bytes(N)` | `[u8; N]` | `Uint8Array` | `bytes` | `ByteArray` | `Data` | `[]byte` | `byte[]` |
| `Boolean` | `bool` | `boolean` | `bool` | `Boolean` | `Bool` | `bool` | `bool` |
| `Tuple([])` | `()` | `void` | `None` | `Unit` | `Void` | `()` (no-op) | `void` |
| `Tuple([T1, T2])` | `(T1, T2)` | `[T1, T2]` | `tuple[T1, T2]` | `Pair<T1, T2>` | `(T1, T2)` | `struct{T1; T2}` | `(T1, T2)` |
| `Either<L, R>` | `Result<L, R>`-like enum | discriminated union | `Union[L, R]` | `sealed class` | `enum` | `interface` | `OneOf<L, R>` |
| `ContractAddress` | `ContractAddress` newtype | `string` | `str` | `String` | `String` | `string` | `string` |
| `CoinPublicKey` | `CoinPublicKey` newtype | `string` | `str` | `String` | `String` | `string` | `string` |

The table is the only place to update when a Compact type lands. Every emitter consults it. Per-language overrides are explicit (e.g., Swift's `UInt128` is currently behind a feature flag — the table notes it).

### Stage 3: per-language emitters

Each emitter is ~500–1000 LOC of templated string-building. The Rust emitter is the canonical reference; others mirror its shape.

#### Rust emitter — generated output for counter

```rust
// src/generated/counter.rs
//
// AUTO-GENERATED by moonproof-codegen v0.1.0 from:
//   compiler-version = 0.30.0
//   language-version = 0.22.0
//   runtime-version  = 0.15.0
//   source-hash      = 7a3c9b2e... (sha256 of contract-info.json + index.js)
//
// Do not edit by hand. Re-run `moonproof codegen` after compactc.

use moonproof_runtime::{
    ContractExecutable, ExecuteCircuitResult, InitializeResult,
    /* other imports */
};

const VERIFIER_KEY_INCREMENT: &[u8] = include_bytes!("../../zk/counter/keys/increment.verifier");
const PROVER_KEY_INCREMENT:   &[u8] = include_bytes!("../../zk/counter/keys/increment.prover");
const ZKIR_INCREMENT:         &[u8] = include_bytes!("../../zk/counter/zkir/increment.bzkir");

/// Counter contract — generated `ContractExecutable` impl.
pub struct Counter;

impl Counter {
    pub fn new() -> Self { Self }
    pub fn circuit_id_increment() -> CircuitId { CircuitId("increment".into()) }
}

#[async_trait]
impl ContractExecutable for Counter {
    type PrivateState = ();
    type ConstructorArgs = ();

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        vec![Self::circuit_id_increment()]
    }

    fn embedded_verifier_key(&self, id: &CircuitId) -> Option<&'static [u8]> {
        match id.as_str() {
            "increment" => Some(VERIFIER_KEY_INCREMENT),
            _ => None,
        }
    }

    async fn initialize(&self, ctx: ConstructorContext<()>) -> Result<InitializeResult<()>> {
        // Generated from index.js's initialState op sequence.
        let ops = vec![
            Op::push_cell(/* descriptor_7, value 0u8 */),
            Op::push_storage(/* descriptor_1, value 0u64 */),
            Op::ins { cached: false, n: 1 },
        ];
        run_gather(ctx, ops)
    }

    async fn execute_circuit(&self, ctx: CircuitCallContext<()>, id: &CircuitId, args: Vec<AlignedValue>)
        -> Result<ExecuteCircuitResult<(), ()>>
    {
        match id.as_str() {
            "increment" => {
                // args.is_empty() — generated assertion from circuits[0].arguments == []
                let ops = vec![
                    Op::idx { cached: false, push_path: true, path: vec![/* descriptor_7 path */] },
                    Op::addi { immediate: 1 },
                    Op::ins { cached: true, n: 1 },
                ];
                run_gather(ctx, ops)
            }
            _ => Err(unknown_circuit(id)),
        }
    }
}

/// Typed client for a deployed Counter contract.
pub struct CounterClient<'a> {
    inner: &'a moonproof_app_sdk::DeployedContract,
}

impl<'a> CounterClient<'a> {
    /// Call the `increment` circuit. Generated from circuits[].arguments == [] and result-type Tuple([]).
    pub async fn increment(&self) -> Result<Receipt, ContractRuntimeError> {
        self.inner.call("increment", ()).await
    }

    /// Read the `round` ledger field. Generated from index.d.ts's `Ledger.round: bigint`.
    pub async fn round(&self) -> Result<u64, ContractRuntimeError> {
        self.inner.query_state::<u64>("round").await
    }
}
```

User code becomes:

```rust
use my_counter::generated::counter::{Counter, CounterClient};

let counter = client.deploy(Counter::new()).await?;
let typed = CounterClient { inner: &counter };
typed.increment().await?;
let r: u64 = typed.round().await?;
```

Or with sugar from `moonproof-app-sdk`:

```rust
let counter: CounterClient = client.deploy_typed::<Counter, CounterClient>().await?;
counter.increment().await?;
```

#### TypeScript emitter

```ts
// bindings/ts/counter.ts
// AUTO-GENERATED by moonproof-codegen v0.1.0 from compactc 0.30.0
// source-hash: 7a3c9b2e...

import { MoonproofClient, DeployedContract } from '@moonproof/sdk';

export class CounterClient {
  constructor(private inner: DeployedContract) {}
  async increment(): Promise<{ blockHeight: bigint; txId: string }> {
    return this.inner.call('increment', []);
  }
  async round(): Promise<bigint> {
    return this.inner.queryState<bigint>('round');
  }
}

export const Counter = {
  name: 'counter',
  circuits: ['increment'],
  zkArtifactsAt: './zk/counter',
} as const;
```

User code:

```ts
import { MoonproofClient } from '@moonproof/sdk';
import { Counter, CounterClient } from './bindings/ts/counter';

const counter = await client.deploy(Counter);
const typed = new CounterClient(counter);
await typed.increment();
const r = await typed.round();
```

#### Python emitter (via UniFFI)

```python
# bindings/python/counter.py
# AUTO-GENERATED by moonproof-codegen v0.1.0
from dataclasses import dataclass
from moonproof import MoonproofClient, DeployedContract

@dataclass(frozen=True)
class Counter:
    name: str = "counter"
    zk_artifacts_at: str = "./zk/counter"

class CounterClient:
    def __init__(self, inner: DeployedContract):
        self._inner = inner
    async def increment(self) -> dict:
        return await self._inner.call("increment", [])
    async def round(self) -> int:
        return await self._inner.query_state("round", int)
```

#### Kotlin / Swift / Go / .NET

Same shape, idiomatic to each ecosystem (Kotlin `data class` + `suspend fun`; Swift `struct` + `async`; Go `struct` + method receivers; .NET `record` + `Task<T>`). Each emitter is ~500 LOC of string templates over the `TypedContractIR`.

### CLI surface — `moonproof codegen`

Single subcommand under the binary RFC 0002+0003 establishes:

```
moonproof codegen [--lang rust,ts,python,kotlin,swift,go,cs|all]
                  [--out <dir>]
                  [--contract <name>]      # default: all in moonproof.toml
                  [--check]                # exit 1 if regen would change files
                  [--watch]                # re-run on .compact / index.js changes
```

Behavior:

1. Read `moonproof.toml` for `[contracts.*]` entries.
2. For each contract, locate its compactc output dir (`zk_dir = "zk/counter"` per RFC 0003).
3. Pipe through Stage 1 → 2 → 3.
4. Write to `--out` (default: `src/generated/` for Rust; `bindings/<lang>/` for non-Rust per RFC 0001's repository layout).
5. If `--check`, diff against existing files; exit 1 with the diff if regeneration would change anything. Used in CI to detect "you forgot to regen after editing the contract."

`moonproof build` (RFC 0003) optionally invokes `moonproof codegen` after `compactc` if `[codegen] auto = true` is set in `moonproof.toml`. Default off — explicit regeneration is the recommended pattern, matching `cargo` over `cmake`-style hidden regen.

## Witnesses and private state

### Witnesses are user code, not generated code

The codegen emits a typed `Witnesses` trait (Rust) / interface (TS/etc.) per contract. The user implements it. Example:

```rust
// generated:
pub trait CounterWitnesses {
    // Counter has no witnesses; trait is empty. Generated for symmetry.
}

// for a hypothetical contract with witnesses:
pub trait BBoardWitnesses<PS> {
    fn local_secret_key(&self, ctx: &Ctx<PS>) -> Bytes32;
}

// user writes:
impl BBoardWitnesses<MyPrivateState> for MyApp {
    fn local_secret_key(&self, ctx: &Ctx<MyPrivateState>) -> Bytes32 {
        ctx.private_state.secret_key
    }
}
```

This matches Anchor's stance: IDL describes the shape; user code provides the bodies.

### Private state is generated as an opaque type alias

The codegen emits `pub type CounterPrivateState = MyPrivateState;` per the contract's declared `PS` parameter. For contracts with no private state (counter), it's `pub type CounterPrivateState = ();`. The actual struct definition is user code in a non-generated module — they own the field layout, serde derives, and any extra methods.

### Cross-contract references

Compactc emits a `contracts: []` array in `contract-info.json` for cross-contract calls. The codegen reads it and generates `use` statements pointing at the referenced contracts' generated modules — assuming both are listed in `[contracts.*]` in `moonproof.toml`. Cross-project cross-contract refs are out of scope for v1; they require a registry of "where is this contract's generated code published?" that we don't have yet.

## Interaction with RFC 0001 (FFI bridges) and RFC 0003 (framework)

### RFC 0001 dependency: only for non-Rust output

The Rust emitter has zero dependency on RFC 0001 — it generates code that calls `moonproof-runtime` directly. Rust users get the codegen win even before any FFI binding lands.

The TS / Python / Kotlin / Swift / Go / .NET emitters generate code that calls into RFC 0001's bindings. So:

- TS emitter targets the NAPI-RS binding `@moonproof/sdk` (or whatever the published name is).
- Python emitter targets the UniFFI Python module.
- Kotlin / Swift / Go / .NET emitters target their respective UniFFI bindings.

Each non-Rust emitter ships when both (a) RFC 0001's binding for that language has shipped and (b) `moonproof-app-sdk` (RFC 0003) has been bound through it. A naked RFC 0001 binding without RFC 0003's `MoonproofClient` is enough for the codegen to emit "raw" client code (calling `client.call("increment", ...)` directly), but the typed-method form requires RFC 0003 to be bound.

### RFC 0003 integration

The generated Rust client expects:

- `moonproof_app_sdk::MoonproofClient::deploy(executable) -> DeployedContract` (RFC 0003).
- `DeployedContract::call(circuit, args) -> Receipt` (RFC 0003).
- `DeployedContract::query_state::<T>(field) -> T` (RFC 0003 — explicitly listed in 0003's "querying state" section).

If RFC 0003 lands without `query_state`, the codegen still works for `call(...)` paths and degrades query reads to a hand-written escape hatch. We don't gate codegen ship on every RFC 0003 method landing.

### RFC 0002 integration

`moonproof codegen` is a CLI subcommand under the same binary as RFC 0002's `env`/`keystore`/`wallet` and RFC 0003's `new`/`build`/`deploy`. It composes naturally with `moonproof watch` (RFC 0003) which can re-run codegen on `.compact` / compactc output changes.

## Testing strategy

### Unit tests

- **`codegen-parser`** — ~50 tests. Every supported `contract-info.json` shape, every `Op` variant in `index.js`, every TS type in `index.d.ts`. Snapshot-tested against the counter and mint fixtures.
- **`codegen-types`** — exhaustive table coverage. Every Compact type maps to every host language; one assertion per cell.
- **Per-language emitters** — snapshot tests. For each fixture (counter, mint), the emitter's output is golden-tested against a checked-in snapshot. Snapshots regenerate via `cargo test -- --update-snapshots`. Reviewer reads the diff like reading codegen output.

### Integration tests (live harness)

Per RULES.md §5 — gated by `#[ignore]` + `require_local_dev`.

- **`generated_counter_deploy_and_call`** — runs the codegen against the counter fixture, compiles the generated Rust code, deploys via `MoonproofClient`, calls `increment`, asserts on-chain `round` advanced. Regression gate proving the codegen produces working code, not just compilable code.
- **`generated_mint_emits_expected_coin`** — same shape against the mint fixture. Asserts the merkle tree advances by exactly 1, matching `mint_then_shielded_transfer_reaches_in_block`.
- **`generated_clients_match_handwritten_executables_byte_for_byte`** — generates Rust code for counter, compares the resulting `ContractExecutable` impl's behavior (op sequences, embedded VK, circuit IDs) against the existing hand-written `crates/runtime/src/executables/counter.rs`. Per-method equality. Regression gate proving the codegen reproduces what the hand-written code already does correctly.

### Cross-language byte-equivalence (RFC 0001 cross-binding suite)

When RFC 0001's contract test harness ships, generated clients participate. Same scenario in seven languages, one assertion per language: "`counter.increment()` produces a transaction whose tx hash matches the Rust path's tx hash." Catches type-mapping drift between languages.

### Compactc-version compatibility matrix

Per RULES.md §11, regression gates are load-bearing. The codegen is brittle against compactc output changes (see "Risks" below). A version-pinned matrix:

- **`codegen_parses_compactc_v0_30`** — runs the parser against fixtures generated by compactc 0.30.0. Asserts no parse errors.
- **`codegen_emits_stable_for_unchanged_contract`** — same `.compact` source, same compactc version, two codegen runs → byte-identical output. Determinism gate.

When compactc bumps versions, a new `codegen_parses_compactc_v0_31` test lands alongside the parser update. Old version stays supported for one deprecation cycle.

## Migration

Like RFC 0002 + 0003, this is additive. There is no existing codegen surface to retire.

For users with hand-written executables today (`crates/runtime/src/executables/counter.rs`, `mint.rs`):

- Phase 1: codegen ships. Hand-written examples stay in tree as the canonical "what the codegen produces" reference. Both work.
- Phase 2: hand-written examples migrate to use the generated code internally — keeping the file as a regression test that the codegen output matches.
- Phase 3 (optional, opportunistic): collapse hand-written + generated into one. Probably not worth doing — keeping both gives us a known-correct comparison point per RULES.md §11.

## Phased rollout

| Phase | Scope | Gate |
|---|---|---|
| **A** | `codegen-parser` + `codegen-types` (no emitter) — proves IR is producible | None |
| **B** | `codegen-rust` emitter — Rust users get the win first | A complete |
| **C** | `moonproof codegen` CLI subcommand wrapping B | B complete |
| **D** | `codegen-ts` emitter — depends on RFC 0001 NAPI binding for `moonproof-app-sdk` | RFC 0001 Phase A (NAPI) + RFC 0003 SDK shipped |
| **E** | `codegen-uniffi-py` — first UniFFI emitter | RFC 0001 Phase B (Python UniFFI) shipped |
| **F** | `codegen-uniffi-{kotlin,swift}` | RFC 0001 Phase C (mobile) shipped |
| **G** | `codegen-uniffi-{go,cs}` | RFC 0001 Phase D/E (server-side) shipped |
| **H** | Cross-language contract test suite | RFC 0001 contract suite framework shipped |
| **I** | Witness-providing user-side traits/interfaces — full coverage of contracts that use witnesses | B complete |
| **J** | Cross-contract reference resolution (`contract-info.json::contracts`) | All B–G complete |

A → C is a usable v1 — Rust gets typed clients. D adds TS. E onward expand coverage as the FFI bindings land.

## Risks and tradeoffs

### Compactc's emitted JS is not a stable ABI

`contract/index.js` is intended for `@midnight-ntwrk/compact-runtime`, not for third-party parsing. The compactc team can change the emitted shape between versions and there's no contract preventing them from doing so.

**Concrete failure mode**: if compactc 0.31 emits `{ pushCell: {...} }` instead of `{ push: { storage: false, ... } }`, the Stage 1 op_parser fails and every codegen invocation breaks.

**Mitigations:**
1. Pin to specific compactc versions explicitly. The CLI refuses unrecognized versions with a clear "your compactc emits a format this codegen version doesn't recognize; either pin to <known-version> or wait for a codegen update" message.
2. Snapshot-test against fixtures committed to tree. Any compactc update that changes the emitted JS surfaces as a test diff before users hit it.
3. **Upstream collaboration goal**: contribute a `compactc --emit-ir <path>` flag to upstream that emits a structured IR (JSON) alongside the JS. The IR becomes the codegen's input; JS parsing becomes a fallback for old compactc versions. This is the v2 path; v1 ships against JS parsing because that's what's there today.

The v1 risk is real and the RFC does not pretend otherwise. Snapshot tests + version-pinning are the v1 safety net; upstream IR is the v2 fix.

### Generated code goes stale silently

When the user edits `counter.compact` and runs `compactc` but forgets `moonproof codegen`, the generated Rust calls `increment` against on-chain ops that no longer match. The proof generation fails at runtime — possibly hours later under load.

**Mitigation**: every generated file embeds `source-hash: 7a3c9b2e...` (sha256 of the parsed artifacts). The Rust client carries the same hash as a const. Before any call, the SDK can compare the contract's on-chain `verifier_key` against the embedded one and fail-fast. `moonproof codegen --check` runs in CI to surface staleness pre-merge. `moonproof watch` keeps the generated code current during dev.

### Multi-language consistency is asserted, not enforced

The codegen ships seven emitters that all consume the same `TypedContractIR`. They should produce equivalent client behavior. They might not.

**Mitigation**: cross-language contract test suite (RFC 0001's pattern). Same fixture, seven languages, one assertion per language — "this circuit produces this state change." If any language drifts, CI catches it on the commit that introduces the drift.

### Witness handling forces a per-language convention

Each language ends up with a slightly different witness-implementation idiom (Rust `impl Trait`, TS `class implements`, Python duck-typed dataclass, Kotlin `object`, Swift `struct`). Documentation lives N times.

**Mitigation**: each emitter's generated output includes a comment block showing the user-side `impl` template. Documentation is co-located with the generated trait/interface, not in a separate manual the user has to find.

### Increased build complexity

`moonproof build` becomes `compactc + moonproof codegen + cargo build`. A failure in the middle stage is a new failure mode users have to learn.

**Mitigation**: every stage prints a clear "codegen step <N> of 3: <what>" prefix. Errors include the input filename + line number from the compactc artifact that triggered the failure. Following Cargo's error-message-quality bar.

### "Best in class" is a marketing claim, not a technical one

Calling this the best-in-class multi-language Compact framework is a reasonable claim today (no other platform attempts seven languages from one source) but ages poorly. Six months from now, a competitor might ship something better. The RFC's correctness shouldn't depend on the marketing framing.

**Mitigation**: the RFC's correctness rests on the technical claims. The "best-in-class" framing is in the summary as a goal statement, not a load-bearing assertion. If a better approach lands elsewhere, RFC 0004 absorbs the lesson and ships better — same as any other RFC.

## Open questions

1. **Where does the generated Rust code live in a moonproof project — `src/generated/` or a separate `generated/` crate?** Module under `src/` is simpler. Separate crate gives cleaner `cargo doc` output and avoids generated code touching the user's `clippy::all` lints. Lean toward `src/generated/` for v1; revisit if lint friction appears.
2. **Should the codegen emit an `embed!` of the `.bzkir` and `.prover` bytes, or just file-path references?** Embedding makes the binary self-contained; path references make the output smaller and make it easy to update keys without recompiling. Lean toward embedding because of RFC 0003's "drop-in `MoonproofClient::deploy(Counter::new())`" promise.
3. **Witness traits: per-circuit closures vs. one big trait?** Anchor uses one big trait; CosmWasm uses per-message handlers. Compact's witness model is "called from inside a circuit's gather pass" — a single trait per contract is the natural fit. Documented; not relitigated.
4. **Does the codegen emit React Query / SWR hooks for TS?** CosmWasm `ts-codegen` does. Tempting but adds a per-framework dimension. Lean toward "no in v1; ship plain typed methods; let someone build a React-Query layer on top."
5. **Cross-contract refs across separate moonproof projects?** Out of scope for v1. Probably needs a contract-registry concept (a JSON file mapping contract name → published address) — future RFC.
6. **`moonproof codegen --diff`**: instead of writing files, print a unified diff against current. Useful for code-review-style workflows. Could ship in v1 cheaply; gate on demand.
7. **What happens when compactc emits a witness type the codegen's type table doesn't know?** Hard error with a clear "type Foo at circuit Bar argument 2 is not in the type-mapping table; please file an issue." Better than silently emitting incorrect code.

## What this RFC explicitly does NOT promise

- **Generation for every Compact construct in v1.** Edge-case Compact features (whatever's not exercised by the counter / mint / bboard fixtures) might emit a "not yet supported; falls back to manual `ContractExecutable` impl" error. We close gaps as users hit them, not pre-emptively.
- **Idiomatic for every host language.** "Idiomatic" is contested. `Result<T, E>` in Rust is idiomatic; `Either<T, E>` in TS is opinionated — some TS shops prefer thrown errors. The codegen picks one convention per language and documents it; converting between conventions is user code.
- **Zero-config codegen.** The contract author still configures `[contracts.*]` in `moonproof.toml`. Hands-free codegen requires a project layout.
- **Stability against compactc internal changes pre-1.0.** Ledger version bumps + compactc version bumps together can break the codegen. We track them explicitly.
- **Generation of off-chain witness logic.** Witnesses are user code; only the trait/interface is generated.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-04-25 | Drafted as RFC 0004 (post RFC 0003) | RFC 0003's "How to call a contract from downstream code" recipe (HANDOVER.md) explicitly notes a `#[derive(MoonproofContract)]` macro is "out-of-scope" for that RFC. Codegen is the slice. Sequential dependency: 0003's `MoonproofClient` and 0001's bindings shape what the codegen emits against. |
| 2026-04-25 | Three-stage pipeline (parser / type-mapping / per-language emitters) instead of monolithic codegen | Per-language emitters can each pick their own templating tooling. Adding a language is one new crate against `TypedContractIR`, not a fork of the parser. |
| 2026-04-25 | `contract-info.json` + `index.d.ts` + `index.js` as v1 inputs | They're what compactc ships today. No upstream change required to ship v1. v2 contributes a `--emit-ir` flag upstream and shifts to consuming structured IR. |
| 2026-04-25 | Generated Rust code lives in `src/generated/` | Inside the user's crate, picks up cargo's existing build cache, lints can be `#[allow]`'d at module level. Separate crate is cleaner; `src/generated/` is enough for v1. |
| 2026-04-25 | Witnesses are user code; codegen emits the trait/interface only | Anchor's stance — IDL describes shape; user provides bodies. Universal across smart-contract codegen tooling. |
| 2026-04-25 | Embed `.bzkir` + `.prover` bytes via `include_bytes!` rather than path references | Self-contained binaries match RFC 0003's `MoonproofClient::deploy(Counter::new())` promise. Disk size is acceptable (counter prover key is 14kB; mint is ~5MB — still embed-able). |
| 2026-04-25 | "Best-in-class" framing in summary, not load-bearing assertions | The technical claims stand on their own. Marketing framing exists to justify the seven-language ambition — an honest assertion (no competitor ships seven from one source today), not a permanent moat. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1 (no silent scaffolding — codegen output goes into user-controlled trees; we generate, we don't auto-commit), §3 (read source first — every claim about compactc output is grounded in `crates/test-fixtures/contracts/counter/`), §6 (Rust core, thin wrappers — generators emit code; algorithms stay in `moonproof-runtime`), §11 (load-bearing tests — version-pinning matrix is load-bearing).
- [`docs/VISION.md`](../VISION.md) — "Compact compiler" lessons (line 187-191: "compactc is a Scheme binary"; "It emits both TS/JS … AND raw `.zkir` files + proving keys"). The codegen treats the JS+JSON+ZKIR triad as the input.
- [`docs/HANDOVER.md`](../HANDOVER.md) — "How to call a contract from downstream code" section (lines starting "Until a `#[derive(MoonproofContract)]` macro lands…"). This RFC fills that gap.
- [`docs/rfcs/0001-multi-language-ffi-bridges.md`](0001-multi-language-ffi-bridges.md) — RFC 0001's UniFFI / NAPI-RS bindings are the transport for non-Rust generated code. Codegen's per-language emitters target those bindings.
- [`docs/rfcs/0002-cli-env-and-wallet-management.md`](0002-cli-env-and-wallet-management.md) — RFC 0002's CLI extends the same `moonproof` binary `moonproof codegen` lives in.
- [`docs/rfcs/0003-dapp-framework.md`](0003-dapp-framework.md) — RFC 0003's `MoonproofClient` + `DeployedContract` are the targets of generated Rust code. Generated typed clients call `client.deploy(executable)` and `deployed.call(circuit, args)` per RFC 0003's API.
- [`crates/runtime/src/executables/counter.rs`](../../crates/runtime/src/executables/counter.rs) — current 169-LOC hand-written `ContractExecutable`. Codegen's first regression gate: replace this and prove the generated code matches.
- [`crates/runtime/src/executables/mint.rs`](../../crates/runtime/src/executables/mint.rs) — current ~280-LOC hand-written executable for a coin-emitting contract. Second regression gate.
- [`crates/test-fixtures/contracts/counter/compiler/contract-info.json`](../../crates/test-fixtures/contracts/counter/compiler/contract-info.json) — example input artifact (lines 5-18 quoted in this RFC).
- [`crates/test-fixtures/contracts/counter/contract/index.js`](../../crates/test-fixtures/contracts/counter/contract/index.js) — example input artifact (lines 117-148 quoted in this RFC).
- [`crates/test-fixtures/contracts/counter/contract/index.d.ts`](../../crates/test-fixtures/contracts/counter/contract/index.d.ts) — example input artifact (lines 21-36 quoted in this RFC).
- [Anchor IDL](https://www.anchor-lang.com/docs/basics/program-structure) — prior art for "IDL JSON → typed TS client." Same shape, single language; this RFC generalizes to seven.
- [CosmWasm `ts-codegen`](https://github.com/CosmWasm/ts-codegen) — closest prior art. Generates TS clients (queries, executes, types, React Query hooks) from `cargo schema` JSON.
- [Soroban `stellar contract bindings typescript`](https://developers.stellar.org/docs/build/smart-contracts/getting-started) — single-language analog. We generalize.
- [`typechain` (EVM)](https://github.com/dethcrypto/typechain) — TS bindings from EVM ABI. Multi-target (ethers, web3.js, viem) via plugins; same architectural pattern as our per-language emitters.
- [SWC](https://swc.rs/) — the AST parser the Stage 1 op_parser uses for `index.js` and `index.d.ts`.
