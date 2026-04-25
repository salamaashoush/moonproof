# RFC 0004 — Per-contract typed bindings (`moonproof-codegen`)

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Phase | Post-RFC 0003 (dapp framework), depends on RFC 0001 (FFI bridges) for non-Rust output |
| Supersedes | — |

## Summary

Generate idiomatic, typed per-contract clients in every language moonproof supports, from one **canonical structured artifact** that compactc emits — `runtime-ir.json` (the language-agnostic JSON IR specified at [`compact/doc/runtime-ir.md`](https://github.com/salamaashoush/compact/blob/feat/json-ir-emitter/doc/runtime-ir.md)). After this RFC lands, a developer with a compiled `counter.compact` runs `moonproof codegen` once and gets:

- **Rust**: a `Counter` struct implementing `ContractExecutable`, plus a `CounterClient` exposing `counter.increment().await` and `counter.round().await -> u64`.
- **TypeScript**: a `CounterClient` class with the same surface, typed against the contract's circuits and ledger.
- **Python / Kotlin / Swift / Go / .NET**: same shape via RFC 0001's UniFFI bindings.

**The codegen does not depend on `compactc`'s emitted JS or TS** (`contract/index.js`, `contract/index.d.ts`). Those are *outputs* of compactc tailored for the TS host runtime; treating them as inputs would couple moonproof's codegen to an unstable JS-emitter ABI. The codegen consumes one canonical structured artifact — `compiler/runtime-ir.json` — which carries everything every host language needs: type descriptors, ledger field schema, witness signatures, per-circuit Statement/Expression body IR, ADT-Op invocations with **pre-expanded VM op sequences**, off-chain crypto helper invocations, constructor initial-state + init-ops + register-operations. Plus a small `manifest.toml` carrying content-addressed hashes for the binary `.prover` / `.verifier` / `.bzkir` key material that lives separately. The seven languages this RFC generates (including TS) are siblings — each is one of N outputs of moonproof-codegen, none privileged as the source of truth.

The `runtime-ir.json` artifact is emitted by a new `runtime-ir-passes` pass in compactc (already implemented and working — `salamaashoush/compact:feat/json-ir-emitter`, doc spec at `doc/runtime-ir.md`). The pass walks the same post-analysis `Ltypescript` IR the existing TypeScript backend consumes and writes structured JSON next to the existing outputs. There is no separate `.bzkir` parsing per host language and no extension to `contract-info.json` to upstream — the IR pass produces a complete contract description in one file, with hard-error-on-unknown-construct discipline so consumers never silently emit incorrect code.

Today every language hand-writes the equivalent. `crates/runtime/src/executables/counter.rs` and `mint.rs` are 200+ LOC each of mechanical translation, performed by a human reading the JS and typing the Rust equivalent. RFC 0003's "How to call a contract from downstream code" recipe (HANDOVER.md "How to call…" section) explicitly notes these are hand-written today and that "a future `#[derive(MoonproofContract)]` macro is noted as out-of-scope" of RFC 0003. This RFC fills that hole, generalized to every host language, from canonical runtime IR.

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

### Canonical runtime IR — the only input we depend on

The fixture at `crates/test-fixtures/contracts/counter/` carries the artifacts compactc emits. With the patched compactc (the `runtime-ir-passes` emitter, `salamaashoush/compact:feat/json-ir-emitter`), the codegen consumes exactly **one** of them:

- **`compiler/runtime-ir.json`** — the language-agnostic IR. Single file. Schema spec at `compact/doc/runtime-ir.md`. Carries:
  - `schema-version` + compiler/language/runtime versions
  - `descriptors` — type descriptor table (Uint/Bytes/Struct/Enum/Vector/Tuple/Map/Set/MerkleTree/Counter/Cell), numerically keyed
  - `ledger[]` — named ledger field types (the field that didn't exist in `contract-info.json` before this fork)
  - `witnesses[]` — witness signatures with `arguments` + `result-type` (the second field that didn't exist before)
  - `circuits[]` — per-circuit metadata + full **Statement/Expression body IR** (every Compact construct walked), including stdlib helpers (`mintShieldedToken`, `coinCommitment`, `tokenType`) inlined alongside user-exported circuits
  - `constructor` — `initial-state` (skeleton state-value tree) + `init-ops` (auto-init `resetToDefault` invocations per ledger field) + `register-operations` (provable circuit names) + user constructor body
  - ADT-Op invocations carry **pre-expanded VM op sequences** via `expand-vm-code` and **threaded argument expressions** via `vmref-expr`. Kernel calls and ledger-field operations share one uniform shape (`adt-op` with `adt: "Kernel"` for kernel functions). Off-chain crypto helpers (`coin-commit`, `leaf-hash`, `aligned-concat`, `value->int`) are first-class IR nodes wherever they appear inside vm-op arguments.

Plus the **binary key material** that stays separate (small alongside JSON, large in git LFS):

- **`zkir/<id>.{zkir,bzkir}`** — ZK circuit description used by the proof provider. The `.bzkir` is the on-chain VM's binary IR; the codegen does not parse it — content-addressed hashes in the manifest are enough.
- **`keys/<id>.{prover,verifier}`** — ZK key material loaded at runtime by the proof provider and content-addressed via `manifest.toml` (described in "Key material" below).

And two TS host artifacts that **moonproof-codegen explicitly does NOT consume**:

- ~~**`contract/index.d.ts`**~~ — TypeScript types tailored for `@midnight-ntwrk/compact-runtime`. Treating this as an input would make every other host language's codegen transitively depend on TS type semantics — a layering inversion.
- ~~**`contract/index.js`**~~ — the off-chain runtime compactc emits for TS hosts. Op sequences here look structured but reference module-local descriptor identifiers (`_descriptor_7.toValue(0n)`) whose values are produced by *runtime calls*, not AST literals. Parsing this with SWC cannot resolve descriptor bytes without partial JS evaluation, and snapshot tests pass because they compare the emitter to itself, not to ground truth. A single compactc release that renames `_descriptor_N` or moves to a `Map` of descriptors silently produces wrong bytes.

The codegen consumes only the canonical pair: `runtime-ir.json` (everything ABI- and behavior-relevant) and `manifest.toml` (key digests). TS/JS gets generated *by* this RFC, alongside Rust and the others — it does not feed *into* it.

#### Phase 0 prerequisite — upstream the `runtime-ir-passes` emitter

The patched compactc fork (`salamaashoush/compact:feat/json-ir-emitter`) ships:

1. **`compiler/runtime-ir-passes.ss`** — a new pass that walks the post-analysis `Ltypescript` IR and emits `compiler/runtime-ir.json`. ~700 lines of Scheme, mirrors `save-contract-info-passes.ss` for shape. Hard-errors on any IR construct it cannot serialize (no silent partials).
2. **Two-line registration** in `compiler/passes.ss` to run the pass after `prepare-for-typescript`.
3. **One additive export** from `compiler/typescript-passes.ss` (`prepare-for-typescript`) so the new pass can reuse the existing lowering.
4. **Schema spec** at `doc/runtime-ir.md` defining every node kind in the IR.

The change is purely additive: existing outputs (`contract-info.json`, `contract/index.{js,d.ts,js.map}`, `zkir/*.zkir`, `keys/*`) are byte-identical. Verified locally against all four moonproof fixtures (counter / registry / mint / vault) plus all three OwlID production contracts (issuer / revocation / identity registries). The Rust consumer (`crates/runtime-ir`) parses every fixture cleanly across 10 round-trip tests.

**Phase 0 of this RFC is upstreaming this contribution to `LFDT-Minokawa/compact`.** This is the foundation everything else builds on. The architect and codegen reviewers both flagged the original draft's "parse JS, fix later upstream" approach as the wrong dependency direction. The fork is the right direction made concrete.

If upstream merges quickly, moonproof tracks compactc release versions normally. If upstream defers (the RFC-0002 `tools/upstream-pins.toml` allowlist supports both), moonproof pins to the fork via the same signed-allowlist discipline used for compactc release pinning. Worst case is "maintain a small fork" — best case is "upstream merges within a release cycle." Either way the codegen is unblocked: the IR exists, the consumer crate exists, the validation gate (10 fixtures parsing) exists.

One structured JSON artifact. One generator. Seven outputs.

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
| `circuit_ids()` listing | `vec![increment_circuit_id()]` literal | from `runtime-ir.json::circuits[]` |
| Per-circuit op sequence (`extract_public_transcript`) | hand-typed `Vec<Op<...>>` byte-matching `index.js` | direct emission from `runtime-ir.json::circuits[].body` (Statement/Expression IR with pre-expanded `vm-ops`) |
| Embedded VK | `with_verifier_key(...)` builder taking the loaded `.verifier` bytes | content-addressed handle from `manifest.toml` (sha256-verified at load time) |
| Constructor execution | `initialize(...)` running the Compact-emitted op sequence via `run_gather` | generated from `runtime-ir.json::constructor.{initial-state, init-ops, register-operations, body}` |
| Arg encoding | `MintArgs::to_aligned_values(...)` per-argument hand-coded | generated from `runtime-ir.json::circuits[].arguments[]` + `descriptors[<id>]` |
| Result decoding | `ExecuteCircuitResult { result: ..., ... }` tuple-unpacking | generated decoder per `circuits[].result-type` resolved through `descriptors[<id>]` |
| State reads | `Counter::ledger(state).round` (TS) / hand-written `query_state` field selectors (Rust) | typed accessor per `runtime-ir.json::ledger[]` entry |
| Cross-language consistency | impossible — each language is a separate hand port | one source (runtime-ir.json) + one type-mapping table (`types.toml`) defines every language |

The hand-written counter executable is 169 LOC. The hand-written mint executable is ~280 LOC. Per RFC 0001's six target languages plus existing Rust + TS, the same surface is `~280 × 7 = 1,960` LOC of hand-written ABI plumbing per non-trivial contract. The codegen replaces all of it.

## Proposed architecture

### Two-stage pipeline

```
                ┌──────────────────────────────────────┐
                │ patched compactc output (per contract)│
                │   • compiler/runtime-ir.json         │  ← single canonical input
                │   • compiler/contract-info.json      │
                │   • contract/index.{js,d.ts,js.map}  │
                │   • zkir/<id>.{zkir,bzkir}           │  ← key material referenced by manifest
                │   • keys/<id>.{prover,verifier}      │
                │   • manifest.toml (sha256 of keys + zkir)│
                └──────────────────┬───────────────────┘
                                   │ deserialize
                                   ▼
                ┌──────────────────────────────────────┐
                │ Stage 1: type_mapping + IR enrichment│
                │   crate moonproof-codegen-core       │
                │                                      │
                │ Loads runtime-ir.json into the typed │
                │ moonproof_runtime_ir::RuntimeIr      │
                │ (already-shipped Rust crate).        │
                │                                      │
                │ Maps Compact types to a              │
                │ language-neutral TypedContractIR via │
                │ a versioned `types.toml` table.      │
                │                                      │
                │ Embeds manifest.toml's content-      │
                │ addressed hashes into TypedContractIR│
                │ for tamper-detection wiring.         │
                └──────────────────┬───────────────────┘
                                   │ TypedContractIR (serialized as
                                   │  CodeGenRequest protobuf, on stdin)
                                   ▼
                ┌──────────────────────────────────────┐
                │ Stage 2: per-language plugin process │
                │                                      │
                │   moonproof-codegen-rust   (Rust)    │
                │   moonproof-codegen-ts     (TS)      │
                │   moonproof-codegen-py     (Python)  │
                │   moonproof-codegen-kotlin (Kotlin)  │
                │   moonproof-codegen-swift  (Swift)   │
                │   moonproof-codegen-go     (Go)      │
                │   moonproof-codegen-cs     (.NET)    │
                │                                      │
                │ Each plugin is a SEPARATE PROCESS    │
                │ written in its OWN host language,    │
                │ reads CodeGenRequest from stdin,     │
                │ writes CodeGenResponse to stdout.    │
                │ Same protocol shape protoc uses.     │
                └──────────────────┬───────────────────┘
                                   │ CodeGenResponse (file map)
                                   ▼
                ┌──────────────────────────────────────┐
                │ user's project                       │
                │   src/generated/counter.rs           │
                │   bindings/ts/counter.ts             │
                │   bindings/python/counter.py         │
                │   ...                                │
                └──────────────────────────────────────┘
```

Two stages, not three. The original draft's Stage 1 (parser) is **already shipped** as the `moonproof-runtime-ir` crate (10 round-trip tests passing across all 7 fixtures). Loading runtime-ir.json into typed Rust structures is one `serde_json::from_str` call — no per-format parser, no SWC, no .bzkir binary decoder, no module-local descriptor resolution. The pipeline collapse is the structural payoff of consuming runtime-ir.json instead of multiple non-canonical artifacts.

Stage 2 (the per-language plugin process) is a **plugin protocol**, not a per-language Rust crate. This addresses the codegen reviewer's strongest critique: the original draft's "seven Rust crates of string templates" is the OpenAPI-Generator failure mode (Java template-per-language sprawl, famously hard to maintain consistently). protoc shipped *one core binary* emitting all languages via stable plugin protocol (`CodeGeneratorRequest` / `CodeGeneratorResponse`); each plugin can be written in its native host language. typechain, tonic-build, and protoc-gen-* all do this.

**Why this matters concretely**:

- The TS emitter is written in TS, using `ts-morph` for AST construction, `prettier` for formatting — native idioms, native libraries, TS-shop maintainers can contribute without learning Rust string templating.
- The Python emitter uses Jinja2 + `black`. Same story.
- The Rust emitter is written in Rust — `quote!` + `syn` + `prettyplease`, just like `tonic-build`.
- The Go emitter uses `text/template` and `gofmt`.
- The plugin protocol is a small, stable, language-neutral schema (CodeGenRequest as protobuf or bincode) — adding an eighth language doesn't touch any other plugin.

### Crate layout

```
moonproof/
├── crates/
│   ├── runtime-ir/              ← ALREADY SHIPPED: typed Rust mirror of
│   │   │                          runtime-ir.json. Stage 1 of the original
│   │   │                          draft is this crate.
│   │   ├── src/ir.rs            ← RuntimeIr, Statement, Expression,
│   │   │                          AdtOpInvocation, TypeDescriptor (matches
│   │   │                          the JSON schema 1:1, IntLit over I256
│   │   │                          mirroring wallet::Amount precedent)
│   │   ├── src/loader.rs        ← from_path, from_json_str, schema-version
│   │   │                          validation
│   │   ├── src/literal.rs       ← typed decoders for Expression::Literal values
│   │   └── tests/round_trip.rs  ← 10 fixtures (4 moonproof + 3 OwlID
│   │                              production contracts) parsing cleanly
│   │
│   ├── codegen-core/            ← Stage 1: type mapping + plugin runner
│   │   ├── src/types.rs         ← single source of truth for "UInt64 maps to..."
│   │   ├── src/ir.rs            ← TypedContractIR (RuntimeIr + per-language
│   │   │                          type bindings + content-addressed key digests)
│   │   ├── src/protocol.rs      ← CodeGenRequest / CodeGenResponse schema
│   │   └── src/runner.rs        ← spawns plugins, marshals stdin/stdout
│   │
│   ├── codegen-rust/            ← Stage 2 plugin (Rust); emits Rust code via syn+quote
│   │   └── src/main.rs          ← reads CodeGenRequest, emits CodeGenResponse
│   │
│   └── cli/                     ← `moonproof codegen` subcommand
│       └── src/codegen.rs       ← invokes codegen-core, which spawns plugins
│
└── plugins/                     ← Stage 2 plugins outside the cargo workspace
    ├── codegen-ts/              ← TS plugin in TS (ts-morph, prettier)
    │   ├── package.json
    │   └── src/index.ts
    ├── codegen-py/              ← Python plugin in Python (jinja2, black)
    │   ├── pyproject.toml
    │   └── src/main.py
    ├── codegen-kotlin/          ← Kotlin plugin in Kotlin
    ├── codegen-swift/           ← Swift plugin in Swift
    ├── codegen-go/              ← Go plugin in Go (text/template, gofmt)
    └── codegen-cs/              ← .NET plugin in C#
```

Three namespaces:
- **`crates/runtime-ir`** is the already-shipped IR consumer. Anyone consuming runtime-ir.json (codegen, dynamic deploy via RFC 0001/0003, future tooling) depends on this crate. Has zero codegen-specific concerns.
- **`crates/codegen-core` + `crates/codegen-rust`** are the codegen-specific Rust crates. `codegen-core` depends on `runtime-ir`; consumers of just the Rust output pull both.
- **`plugins/codegen-<lang>/`** lives outside cargo. Each is a self-contained host-language project (npm package, Python pyproject, Go module, etc.). CI builds them per-language, distributes them per-language. Adding a new language doesn't touch the cargo workspace at all.

The CLI's `moonproof codegen --lang ts` invocation: `codegen-core` loads runtime-ir.json via `runtime-ir`, runs the type-mapping table, embeds key digests from manifest.toml → serializes `CodeGenRequest` → spawns the `codegen-ts` plugin process → pipes the request → reads the response → writes files to disk. Same protocol shape protoc uses, same reasons.

#### Plugin protocol: `CodeGenRequest` / `CodeGenResponse`

```protobuf
// crates/codegen-core/src/protocol.proto (sketch)
message CodeGenRequest {
  string moonproof_codegen_version = 1;
  TypedContractIR contract = 2;
  CodeGenOptions options = 3;
}

message CodeGenResponse {
  oneof result {
    GeneratedFiles files = 1;
    string error = 2;
  }
}

message GeneratedFiles {
  repeated File files = 1;
}

message File {
  string path = 1;        // relative to user's --out dir
  bytes content = 2;
  string sha256 = 3;      // for the ir.lock.json structural-diff machinery
}
```

Plugins emit a `GeneratedFiles` set; the core runner writes them. Plugins emitting `error` produce a clear "plugin <ts> failed: <message>" diagnostic. The protocol is versioned via `moonproof_codegen_version` — plugins reject incompatible core versions explicitly rather than silently producing wrong output.

## Component detail

### Stage 1: load runtime-ir.json + type mapping → `TypedContractIR`

Stage 1 of the original draft (artifact parsing) is **already shipped** as `crates/runtime-ir`. Loading runtime-ir.json into typed Rust is one line:

```rust
let ir: moonproof_runtime_ir::RuntimeIr =
    moonproof_runtime_ir::from_path("zk/counter/compiler/runtime-ir.json")?;
```

The crate exposes typed structures matching the JSON schema 1:1: `RuntimeIr`, `CircuitBody` (with full `Statement` + `Expression` body IR), `AdtOpInvocation` (kernel + ledger ops, uniform), `Constructor` (initial-state + init-ops + register-operations + body), `TypeDescriptor` (Uint/Bytes/Struct/Enum/Vector/Tuple/Map/Set/MerkleTree/Counter/Cell), `Witness`, `Native`, etc. Big integers use `IntLit` (a newtype over `ethnum::I256`, matching `wallet::Amount`'s precedent) and accept both JSON numbers and decimal strings.

`codegen-core`'s job at Stage 1 is therefore narrow:

1. **Run the type-mapping table.** Each `TypeDescriptor` from runtime-ir.json gets resolved to per-language target types via `types.toml` (described below). Output: a `TypedContractIR` that augments `RuntimeIr` with per-language type names.
2. **Embed content-addressed key digests.** Read `manifest.toml` (sha256 of `.prover` / `.verifier` / `.bzkir`) and attach to `TypedContractIR` so per-language plugins can emit tamper-detection wiring.
3. **Validate cross-contract refs.** Resolve `external-contracts[]` entries against the project's `[contracts.*]` config; surface broken refs as a clear codegen error.

```rust
// crates/codegen-core/src/ir.rs
pub struct TypedContractIR {
    /// The complete, schema-validated IR loaded from runtime-ir.json.
    pub runtime_ir: moonproof_runtime_ir::RuntimeIr,

    /// Per-language type bindings derived from `types.toml`.  One entry
    /// per descriptor in `runtime_ir.descriptors`, per language target.
    pub type_bindings: HashMap<DescriptorId, PerLanguageTypeBinding>,

    /// Content-addressed key material loaded from manifest.toml.
    /// Each circuit's verifier/prover/zkir digests are referenced by
    /// generated code at load time and verified before use.
    pub manifest: ContentAddressedManifest,
}
```

#### Privacy primitives are direct IR walks, not derived metadata

The original draft included a `PrivacyMetadata` struct as a separate layer over `.bzkir` parsing — kernel effects, segment IDs, popeq reads, witness call sites, private-state IO, Pedersen slots — each derived from structural inspection of the binary IR.

With runtime-ir.json, every privacy-relevant primitive is **a typed node already in the body IR**, walked directly by per-language plugins:

| Primitive | Where it appears in runtime-ir.json |
|---|---|
| Kernel effects (zswap mints, coin receives/spends, dust registrations) | `adt-op` nodes with `adt: "Kernel"` and `operation: "mintShielded" \| "claimZswapCoinReceive" \| ...`; the kernel-effect index is implicit in the operation name. |
| Segment IDs | Not in IR (driven by the wallet/runtime, not the circuit). The runtime crate's `PRIMARY_SEGMENT_ID = 1` convention applies; codegen doesn't manipulate this. |
| Popeq reads | `vm-ops` arrays inside `adt-op` nodes carry `{ "op": "popeq", "cached": ..., "result-descriptor": "<id>" }` directly. Generated code reads `result-descriptor` for type info. |
| Witness call sites | `Statement::Const` bindings whose value is `Expression::Call { function: "<witness-name>", arguments: [...] }`. The witness name is matched against the `witnesses[]` top-level entry. |
| Private-state IO | Inferred from `circuits[].body` walks — does the body reference a witness? Does it pass private state through? The `Native::class` field on host-side helpers also flags read/write classes. |
| Pedersen slots | Not user-visible — the runtime crate handles `seal()` invariantly. The codegen does not need to track these per circuit. |

This is a structural simplification of the original draft's PrivacyMetadata: instead of a separate "extracted metadata" layer that risks drift from the body IR, every relevant primitive is the IR. Plugins walk `Statement` / `Expression` trees and emit per-language code from the typed nodes. The hand-waved 40% the codegen reviewer flagged is no longer hand-waved — every kernel call, every witness invocation, every popeq read is a typed JSON node the consumer literally walks.

#### Type mapping table — `types.toml`

Stage 1's type-mapping pass uses a single table from Compact's type system to each target language. **The table is exhaustive against Compact's actual type system, not just the obvious primitives** — the codegen reviewer flagged that the original draft's table missed Compact's range-typed `Uint<0..N>`, `Vector`, `Map`, `MerkleTree`, `Field` (BLS scalar), `Opaque<"string">`, `Cell`, `Counter`, `Set`, recursive structs, and `Either` discriminator naming.

**Table format**: a versioned `types.toml` in `crates/codegen-core/data/types.toml`, loaded at runtime. Each row is one Compact type with a per-language target type and any required imports. Adding a Compact type is a TOML edit + one regression test per language; no Rust code change.

| Compact type | Rust | TS | Python | Kotlin | Swift | Go | C# | Notes |
|---|---|---|---|---|---|---|---|---|
| `Uint<0..N>` where N≤255 | `u8` | `number` | `int` | `UByte` | `UInt8` | `uint8` | `byte` | Range-typed; bound carried as runtime assertion |
| `Uint<0..N>` where N≤65535 | `u16` | `number` | `int` | `UShort` | `UInt16` | `uint16` | `ushort` | |
| `Uint<0..N>` where N≤u64::MAX | `u64` | `bigint` | `int` | `ULong` | `UInt64` | `uint64` | `ulong` | |
| `Uint<0..N>` where N≤u128::MAX | `u128` | `bigint` | `int` | `BigInteger` | `UInt128`* | `*big.Int` | `BigInteger` | *Swift `UInt128` requires Swift 6+; pre-6 falls back to two-`UInt64` struct |
| `Field` (BLS-12-381 scalar) | `Field` newtype (`crates/wallet`) | hex `string` | `bytes` (32) | `ByteArray` | `Data` | `[32]byte` | `byte[]` | **Not 32-byte bytes**; carries arithmetic semantics. Codegen emits a thin `Field` newtype per language with arithmetic operators. |
| `Bytes<N>` (fixed) | `[u8; N]` | `Uint8Array` | `bytes` (length-asserted) | `ByteArray` | `Data` | `[N]byte` | `byte[]` | Fixed length; runtime-asserted on input. |
| `Bytes` (variable) | `Vec<u8>` | `Uint8Array` | `bytes` | `ByteArray` | `Data` | `[]byte` | `byte[]` | |
| `Boolean` | `bool` | `boolean` | `bool` | `Boolean` | `Bool` | `bool` | `bool` | |
| `Opaque<"string">` | `String` | `string` | `str` | `String` | `String` | `string` | `string` | UTF-8 string; the `Opaque` discriminator hints "treat as opaque to the circuit but as a typed string at the boundary." |
| `Tuple<>` (empty) | `()` | `void` | `None` | `Unit` | `Void` | (omitted) | `void` | |
| `Tuple<T1, T2>` | `(T1, T2)` | `[T1, T2]` | `tuple[T1, T2]` | `Pair<T1, T2>` | `(T1, T2)` | `struct{F0 T1; F1 T2}` | `(T1, T2)` | |
| `Tuple<T1, T2, ..., Tn>` | `(T1, ..., Tn)` | `[T1, ..., Tn]` | `tuple[T1, ..., Tn]` | `data class TupleN(...)` | `(T1, ..., Tn)` | named struct | `record TupleN(...)` | Languages without n-arity tuples get a generated named record. |
| `Vector<N, T>` | `[T; N]` | `[T, T, ...]` (length-typed via tuple) | `list[T]` (length-asserted) | `Array<T>` | `[T]` | `[N]T` | `T[]` | Fixed-length array. |
| `Set<T>` | `BTreeSet<T>` (deterministic) | `Set<T>` | `set[T]` | `Set<T>` | `Set<T>` | `map[T]struct{}` | `HashSet<T>` | Iteration order matters on-chain — Rust uses `BTreeSet` for determinism. |
| `Map<K, V>` | `BTreeMap<K, V>` | `Map<K, V>` | `dict[K, V]` | `Map<K, V>` | `[K: V]` | `map[K]V` | `Dictionary<K, V>` | Same determinism story. |
| `MerkleTree<N>` | `MerkleTree<N>` newtype | `MerkleTree` class | `MerkleTree` class | `MerkleTree` | `MerkleTree` | `MerkleTree` | `MerkleTree` | Typed wrapper over the on-chain tree representation; methods: `insert`, `root`, `path_for`. |
| `Cell<T>` | `Cell<T>` newtype | `Cell<T>` | `Cell[T]` | `Cell<T>` | `Cell<T>` | `Cell[T]` | `Cell<T>` | Single-slot ledger cell. |
| `Counter` | `Counter` newtype | `Counter` | `Counter` | `Counter` | `Counter` | `Counter` | `Counter` | Monotonically-increasing u64; methods `increment(amount)`, `value()`. |
| `Either<L, R>` | enum `Either<L,R> { Left(L), Right(R) }` | `{ kind: 'left'; value: L } \| { kind: 'right'; value: R }` | `Union[Left[L], Right[R]]` (sealed) | `sealed class Either: Left<L>, Right<R>` | `enum Either { case left(L), right(R) }` | `interface Either; type Left struct{V L}; type Right struct{V R}` | `OneOfBase<L, R>` | **Tag convention is fixed across languages**: `kind: 'left' \| 'right'`, no host-specific tag names. Determinism gate. |
| `Option<T>` | `Option<T>` | `T \| undefined` | `Optional[T]` | `T?` | `T?` | `*T` | `T?` | |
| `Struct { foo: T1, bar: T2 }` | `struct Foo { foo: T1, bar: T2 }` | `{ foo: T1; bar: T2 }` | `dataclass` | `data class` | `struct` | named struct | `record` | Field-name preservation across languages. |
| Recursive types (e.g., `type Tree = Node<i32, Vector<Tree, 2>>`) | `Box<Tree>` | `Tree` (TS handles via reference) | class with `__init__` | class | indirect via class | `*Tree` | `class` | Each language uses its native indirection mechanism. |
| `ContractAddress` | newtype over `[u8; 32]` | hex `string` | hex `str` | hex `String` | hex `String` | hex `string` | hex `string` | Validation: hex parser checks length + maps invalid input to typed error. |
| `CoinPublicKey` | newtype | hex `string` | hex `str` | hex `String` | hex `String` | hex `string` | hex `string` | |
| `EncPublicKey` | newtype | hex `string` | hex `str` | hex `String` | hex `String` | hex `string` | hex `string` | |
| `Timestamp` | `Timestamp` (`midnight_base_crypto::time`) | `bigint` (ms) | `datetime` | `Instant` | `Date` | `time.Time` | `DateTimeOffset` | Always milliseconds at the boundary. |
| `Witness<T>` (in circuit args) | not in arg list — see witness handling | | | | | | | Witnesses are user-implemented host-side, never in circuit args. |

Per-language overrides — anywhere a row has language-specific footnote: documented in `types.toml` as a per-language `note` field that ships with the generated code as a comment. Determinism-relevant choices (`BTreeSet` vs `HashSet`, `Either` tag naming) are **mandatory across all emitters** — type-table entries marked `determinism_critical = true` cannot be overridden per language.

Cross-language correctness: every type in this table has a corresponding row in `tests/contract/types/equivalence.toml`. The cross-language contract suite (RFC 0001) iterates every row in every language pair and asserts byte-equal serialization round-trips. Catches `Either`-tag drift, signed/unsigned coercion, BigInt precision loss, etc., per the codegen reviewer's "one assertion per circuit catches almost nothing" critique.

### Stage 2: per-language plugins

Each plugin is ~500–1000 LOC of host-language code. The Rust plugin is the canonical reference; others mirror its shape but are written in their respective host languages (per the protoc-plugin architecture above).

#### Key material — content-addressed manifest, NOT `include_bytes!`

The original draft proposed `include_bytes!("../../zk/counter/keys/increment.prover")` to embed the prover/verifier bytes into the generated Rust code. Three reviewers flagged this independently:

- **Rust engineer**: multi-MB prover keys (mint is ~5MB) inside `src/generated/` wreck rust-analyzer's incremental save-analysis.
- **Security engineer**: committing prover bytes to git with no tamper detection means a malicious PR or compromised maintainer can swap them silently. The `source_hash` in the original draft covered `contract-info.json + index.js` — *not* the key bytes themselves.
- **Codegen expert**: `include_bytes!` couples generated code to a specific filesystem layout, breaking determinism across machines.

The replacement is a **content-addressed manifest**:

```toml
# zk/counter/manifest.toml — committed to git, generated by `moonproof build`
[verifier_keys]
increment = { path = "keys/increment.verifier", sha256 = "a1b2c3..." }

[prover_keys]
increment = { path = "keys/increment.prover", sha256 = "d4e5f6..." }

[zkir]
increment = { path = "zkir/increment.bzkir", sha256 = "789abc..." }
```

The manifest is small, diffable, signed by CI, and committed alongside the generated code. The actual key bytes either live in the same repo (small contracts like counter — 14kB verifier, fine for git) or in git LFS / a content-addressed cache (large contracts like mint — 5MB+ keys go to LFS, manifest stays in git). Generated code references the manifest path, loads at runtime, **and verifies the loaded sha256 matches the manifest before use**. Tamper detection is automatic.

At deploy time, the SDK additionally cross-checks the loaded verifier-key digest against the on-chain `verifier_key` field of the deployed contract — so a compromised local manifest can't quietly produce a tx that gets rejected at the chain (or worse, accepted under the wrong VK). Two-level integrity: manifest hash, on-chain hash.

#### Rust plugin — generated output for counter

```rust
// src/generated/counter.rs
//
// AUTO-GENERATED by moonproof-codegen v0.1.0 from:
//   compiler-version  = 0.30.0
//   language-version  = 0.22.0
//   runtime-version   = 0.15.0
//   schema-version    = 1
//   runtime_ir_hash    = 7a3c9b2e... (sha256 of compiler/runtime-ir.json)
//   bzkir_hash         = b4d5e6f7... (sha256 of zkir/increment.bzkir, from manifest.toml)
//   ir_lock_version    = 3
//
// Do not edit by hand. Re-run `moonproof codegen` after compactc.

use moonproof_runtime::{ContractExecutable, ExecuteCircuitResult, InitializeResult};
use moonproof_app_sdk::ContentAddressedManifest;

static MANIFEST: ContentAddressedManifest =
    ContentAddressedManifest::from_path("zk/counter/manifest.toml");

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

    fn embedded_verifier_key(&self, id: &CircuitId) -> Option<VerifierKeyHandle> {
        // Returns a handle that loads + sha256-verifies on first use.
        MANIFEST.verifier_key_handle(id.as_str())
    }

    async fn initialize(&self, ctx: ConstructorContext<()>) -> Result<InitializeResult<()>> {
        // Generated from runtime-ir.json::constructor.{initial-state, init-ops, register-operations, body}.
        let ops = constructor_ops_from_runtime_ir();
        run_gather(ctx, ops)
    }

    async fn execute_circuit(&self, ctx: CircuitCallContext<()>, id: &CircuitId, args: Vec<AlignedValue>)
        -> Result<ExecuteCircuitResult<(), ()>>
    {
        match id.as_str() {
            "increment" => {
                // args.is_empty() — generated assertion from runtime-ir.json::circuits[0].arguments == []
                let ops = increment_ops_from_runtime_ir();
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

    /// Read the `round` ledger field. Generated from runtime-ir.json's `ledger[]`
    /// entry (typed via the linked descriptor in `descriptors[]`).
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
                  [--contract <name>]      # default: all in [contracts.*]
                  [--check]                # exit non-zero on STRUCTURAL diff (see below)
                  [--watch]                # re-run on .compact / .bzkir changes
```

Behavior:

1. Read `[package.metadata.moonproof.contracts.*]` (Cargo.toml metadata, per RFC 0003) or fall back to `moonproof.toml`'s `[contracts.*]`.
2. For each contract, locate its compactc output dir (`zk_dir = "zk/counter"` per RFC 0003) — needs `compiler/runtime-ir.json` (single canonical input) plus `manifest.toml` (key digests).
3. Pipe through Stage 1 (load runtime-ir.json + type mapping + manifest digests) → spawn each `--lang` plugin process via the `CodeGenRequest` protocol.
4. Write to `--out` (default: `src/generated/` for Rust; `bindings/<lang>/` for non-Rust per RFC 0001's repository layout).
5. Update `ir.lock.json` next to the generated source — see structural-diff machinery below.

`moonproof build` (RFC 0003) optionally invokes `moonproof codegen` after `compactc` if `[codegen] auto = true` is set. Default off — explicit regeneration is the recommended pattern, matching `cargo` over `cmake`-style hidden regen.

### Contract evolution — `ir.lock.json` and structural diffs

The codegen reviewer flagged that the original draft had no contract-evolution story beyond "we report the breaking change at codegen time." For users renaming a circuit, adding a witness, or changing an argument type, the diff was a text diff against generated source — minimally useful, brittle to formatter churn.

**Replacement: every `moonproof codegen` run writes `ir.lock.json` next to the generated source**, capturing the canonical `TypedContractIR` (post type-mapping) as a stable JSON document. This is a checked-in artifact, like `Cargo.lock` or `package-lock.json`.

```json
// src/generated/counter.ir.lock.json
{
  "ir_lock_version": 3,
  "moonproof_codegen_version": "0.1.0",
  "compactc_version": "0.30.0",
  "contract": {
    "circuits": [{
      "name": "increment",
      "arguments": [],
      "result_type": { "type_name": "Tuple", "types": [] },
      "kernel_effects": [],
      "private_state_io": "none"
    }],
    "ledger": [
      { "name": "round", "type": { "type_name": "UInt", "max": "u64::MAX" } }
    ],
    "witnesses": []
  },
  "digests": {
    "contract_info": "7a3c9b2e...",
    "bzkir": { "increment": "b4d5e6f7..." }
  }
}
```

`moonproof codegen --check` becomes a **structural diff** against the prior `ir.lock.json`, not a text diff against generated source:

```
$ moonproof codegen --check
Structural changes since last codegen:

  contract.circuits[0]:
    + argument added at position 1: Uint<0..18446744073709551615>
    name: "increment" (unchanged)

  contract.ledger[0]:
    type changed: Uint<0..u64::MAX> -> Uint<0..u128::MAX>
                 (potentially breaking — existing read-sites now narrow)

  contract.witnesses:
    + added witness "local_secret_key": (WitnessContext) -> Bytes<32>

Re-run `moonproof codegen` to regenerate, then update call sites.
exit 1
```

This is what users actually want when a contract evolves: machine-readable migration breadcrumbs naming the specific circuit / argument / type that changed, with a "potentially breaking" annotation for type narrowings or witness additions. Each emitter consumes the same `ir.lock.json`, so language-specific regeneration is consistent: a Rust user running `--check` sees the same diff a TS user sees.

The `ir.lock.json` is committed to git. PR reviewers see "this PR added a witness to BBoard" right in the diff, without reading any generated source. Bots that gate merges on "no breaking ABI change" can do so structurally.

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

Compactc emits cross-contract references via `tcontract` types and `contract-call` expressions. In `runtime-ir.json` they surface as a top-level `external-contracts[]` array (each entry naming a contract + its callable circuits' signatures) and as `Expression::ContractCall` nodes inside circuit bodies (carrying the target contract name, circuit name, address expression, args, and result descriptor). The codegen reads `external-contracts[]` and generates `use` statements pointing at the referenced contracts' generated modules — assuming both are listed in `[contracts.*]` in `moonproof.toml` / `Cargo.toml`. Cross-project cross-contract refs are out of scope for v1; they require a registry of "where is this contract's generated code published?" that we don't have yet.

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

- **`crates/runtime-ir` round-trip tests** — already shipped (10 tests across 7 fixtures: counter / registry / mint / vault / issuer_registry / revocation_registry / identity_registry). Verify schema parses, descriptor tables are well-formed contiguous integer keys, provable circuits all appear in `constructor.register-operations`, and every ADT-Op invocation carries non-empty pre-expanded `vm-ops`. **No tests against `index.js` or `index.d.ts` — they are not consumed.**
- **`codegen-core::types`** — exhaustive table coverage. Every row in `types.toml` maps to every host language; one assertion per cell. Determinism-critical rows (`Either` tag naming, `BTreeSet` over `HashSet`) are double-tested across all languages — drift fails CI.
- **Per-language plugins** — snapshot tests in each plugin's native test runner. Rust plugin uses `cargo test` + `insta`; TS plugin uses `vitest` + `vitest --update-snapshots`; Python uses `pytest --snapshot-update`; etc. Each plugin author works in their native idiom.

### Integration tests (live harness)

Per RULES.md §5 — gated by `#[ignore]` + `require_local_dev`.

- **`generated_counter_deploy_and_call`** — runs the codegen against the counter fixture, compiles the generated Rust code, deploys via `MoonproofClient`, calls `increment`, asserts on-chain `round` advanced. Regression gate proving the codegen produces working code, not just compilable code.
- **`generated_mint_emits_expected_coin`** — same shape against the mint fixture. Asserts the merkle tree advances by exactly 1, matching `mint_then_shielded_transfer_reaches_in_block`.
- **`generated_clients_match_handwritten_executables_byte_for_byte`** — generates Rust code for counter, compares the resulting `ContractExecutable` impl's behavior (op sequences, embedded VK, circuit IDs) against the existing hand-written `crates/runtime/src/executables/counter.rs`. Per-method equality. Regression gate proving the codegen reproduces what the hand-written code already does correctly.

### Cross-language byte-equivalence — table-driven, not per-circuit

The codegen reviewer flagged that "one assertion per circuit" cross-language tests catch almost nothing — they miss `Either`-discriminator drift, `BigInt` precision loss, signed/unsigned coercion, witness callback argument ordering, error-type mapping, decimal scale of dust amounts. The replacement is **table-driven**: every row in `types.toml` has a corresponding scenario in `tests/contract/types/equivalence.toml`:

```toml
[[scenarios]]
name = "Either tag determinism"
type = "Either<UInt<0..255>, Bytes<32>>"
inputs = [
  { kind = "left",  value = 42 },
  { kind = "right", value = "0xa1b2c3..." },
]
# Each language must serialize this scenario byte-identically when fed
# into the same circuit. CI iterates every (language, scenario) pair.

[[scenarios]]
name = "Map iteration determinism"
type = "Map<Uint<0..255>, Bytes<8>>"
inputs = [{...}]
# Drift here means BTreeMap-vs-HashMap got mixed up in some emitter.

[[scenarios]]
name = "Field arithmetic round-trip"
type = "Field"
inputs = [{...}]
# Drift here means an emitter mapped Field to plain bytes and lost
# arithmetic semantics.
```

The matrix is **types × languages × directions**. Same input fed through every language produces the same `AlignedValue` byte sequence; same output decoded in every language produces the same logical value. Per-circuit tests still exist (one per fixture, one per language) but they are smoke tests; the type-table equivalence suite is where drift is actually caught.

### Compactc-version compatibility matrix

Per RULES.md §11, regression gates are load-bearing. A version-pinned matrix:

- **`codegen_parses_runtime_ir_v1`** — runs the codegen against `runtime-ir.json` fixtures with `schema-version: 1` (the current shipped version). Asserts no parse errors. The 7 committed fixtures under `crates/runtime-ir/tests/fixtures/` are the regression set.
- **`codegen_emits_stable_for_unchanged_contract`** — same `.compact` source, same compactc version, two codegen runs → byte-identical `ir.lock.json` AND byte-identical generated source per language. Determinism gate.
- **`codegen_refuses_unrecognized_schema_version`** — running against `runtime-ir.json` whose `schema-version` is not in the consumer's supported set exits with a clear "this codegen version supports runtime-ir schema v1; you are reading v2; upgrade moonproof" message. The `crates/runtime-ir` loader already enforces this via `IrError::UnsupportedSchemaVersion`. No silent best-effort parsing.

When compactc bumps versions, a refresh of the committed fixtures + new `codegen_parses_runtime_ir_v<N>` test lands alongside the schema bump + `tests/contract/types/equivalence.toml` runs cleanly across the new bytes. Old schema version stays supported for one deprecation cycle.

## Migration

Like RFC 0002 + 0003, this is additive. There is no existing codegen surface to retire.

For users with hand-written executables today (`crates/runtime/src/executables/counter.rs`, `mint.rs`):

- Phase 1: codegen ships. Hand-written examples stay in tree as the canonical "what the codegen produces" reference. Both work.
- Phase 2: hand-written examples migrate to use the generated code internally — keeping the file as a regression test that the codegen output matches.
- Phase 3 (optional, opportunistic): collapse hand-written + generated into one. Probably not worth doing — keeping both gives us a known-correct comparison point per RULES.md §11.

## Phased rollout

| Phase | Scope | Status / Gate |
|---|---|---|
| **0a** | **Patched compactc emits `runtime-ir.json`** — new pass `runtime-ir-passes.ss` walks `Ltypescript` IR and writes structured JSON next to existing outputs. Schema spec at `doc/runtime-ir.md`. | ✅ **Shipped** on `salamaashoush/compact:feat/json-ir-emitter`. Validated against 4 moonproof + 3 OwlID production fixtures. |
| **0b** | **Upstream contribution PR** to `LFDT-Minokawa/compact` for `runtime-ir-passes`. Additive, no breaking changes for existing consumers. | Open. While in review, moonproof pins the fork via `tools/upstream-pins.toml` (RFC 0002's allowlist mechanism). |
| **0c** | **Typed Rust IR consumer** — `crates/runtime-ir` deserializes runtime-ir.json into `RuntimeIr` (Statement/Expression body IR, `IntLit` over I256, schema-version validation, hard-error on unknown nodes). | ✅ **Shipped** on `main`. 10 round-trip tests passing across 7 fixtures. |
| **A** | `codegen-core` — type mapping (`types.toml`) + plugin runner (`CodeGenRequest`/`CodeGenResponse` schema). Consumes the already-shipped `RuntimeIr`. | 0c complete |
| **B** | `codegen-rust` plugin — Rust users get the win first | A complete |
| **C** | `moonproof codegen` CLI subcommand wrapping A+B, structural-diff `--check`, `ir.lock.json` machinery | B complete |
| **D** | `codegen-ts` plugin (in TypeScript, using `ts-morph` + `prettier`) — depends on RFC 0001 NAPI binding for `moonproof-app-sdk` | RFC 0001 Phase A (NAPI) + RFC 0003 SDK shipped + A complete |
| **E** | `codegen-py` plugin (in Python, using `jinja2` + `black`) | RFC 0001 Phase B (Python UniFFI) shipped + A complete |
| **F** | `codegen-{kotlin,swift}` plugins (each in its native language) | RFC 0001 Phase C (mobile) shipped |
| **G** | `codegen-{go,cs}` plugins | RFC 0001 Phase D/E (server-side) shipped |
| **H** | Cross-language type-table equivalence suite (`tests/contract/types/equivalence.toml`) | D + E complete (need at least 3 languages to compare) |
| **I** | Witness-providing user-side traits/interfaces — full coverage of contracts that use witnesses | B complete |
| **J** | Cross-contract reference resolution (`runtime-ir.json::external-contracts`) | All B–G complete |

Phase 0a + 0c are **already shipped**, which is the structural change versus the original draft. The architect and codegen reviewers both flagged "make upstream `--emit-ir` a prerequisite, not a v2 path" — done; the IR exists, the consumer exists, the validation gate (10 fixtures parsing across 4 moonproof + 3 OwlID production contracts) exists. Phase 0b (upstreaming the emitter to LFDT-Minokawa) runs in parallel with Phase A; the codegen is **not blocked on upstream merge** because moonproof can pin the fork via the same `tools/upstream-pins.toml` allowlist RFC 0002 already specifies for compactc-version pinning.

A → C is a usable v1 — Rust gets typed clients. D adds TS. E onward expand coverage as the FFI bindings land.

## Risks and tradeoffs

### Phase 0b (upstream merge of `runtime-ir-passes`) can stall — but no longer blocks

The original draft's Phase 0 (extending `contract-info.json` upstream) was the load-bearing prerequisite for everything. With the patched compactc fork already shipping `runtime-ir.json`, this risk shrinks substantially:

**Mitigations:**
1. **The contribution is small, additive, and structurally simple.** ~700 lines of Scheme adding a new pass file, two-line registration, one-export change to `typescript-passes`. No semantic changes to existing outputs. Designed to be the lowest-friction PR that achieves the goal.
2. **Engage upstream early** — share this RFC + the fork branch with the compactc team before opening the PR; iterate on schema shape before code lands.
3. **The fork is the fallback.** RFC 0002's `tools/upstream-pins.toml` allowlist already supports pinning specific compactc URLs + sha256 + minisign signatures. Pinning the fork in the same way until upstream merges costs zero design work (the discipline already exists for compactc-release pinning) and zero blocking time on the codegen pipeline.
4. **Validation gate is independent of upstream.** The 10 round-trip tests across 7 fixtures (4 moonproof + 3 OwlID production contracts) pass against the fork. Codegen plugins develop against the same fork. When upstream merges, moonproof unpins; when upstream doesn't, moonproof pins.

The original "we asked compactc nicely" failure mode is no longer the failure mode. The fork demonstrates the contribution works end-to-end; upstream is a packaging decision, not a design decision.

### `runtime-ir.json` schema stability is versioned, not asserted

The runtime-ir.json schema is explicitly versioned via the `schema-version` top-level field (currently `1`). The Rust consumer (`moonproof-runtime-ir`) rejects unknown schema-versions with a clear `IrError::UnsupportedSchemaVersion`. Bumps go through the schema spec at `compact/doc/runtime-ir.md` and are deliberate, not silent.

**Mitigations:**
1. **Forward-compatibility policy in the schema spec.** Additive new top-level fields and additive new node kinds (Statement / Expression / vm-op variants) do not bump the major. Renamed/removed fields or semantics changes to existing nodes do. Consumers MUST reject unknown majors.
2. **Pin to specific compactc versions explicitly.** Combined with RFC 0002's `tools/upstream-pins.toml`, this means a compactc bump is always a deliberate moonproof-side commit with the schema-version compat tested.
3. **Snapshot-test against committed fixtures.** Every fixture lives under `crates/runtime-ir/tests/fixtures/`; any compactc update that changes the IR shape surfaces as a `git diff` on the fixtures themselves before users hit a runtime issue.

The original draft's `.bzkir` stability concern is moot — runtime-ir.json is a versioned, structured JSON document with explicit forward-compat policy, not an unversioned binary format the consumer reverse-engineers.

### Generated code goes stale silently

When the user edits `counter.compact` and runs `compactc` but forgets `moonproof codegen`, the generated Rust calls `increment` against on-chain ops that no longer match. The proof generation fails at runtime — possibly hours later under load.

**Mitigation**: every generated file embeds `contract_info_hash` and `bzkir_hash`. The Rust client carries the same hashes as consts. Before any call, the SDK compares the contract's on-chain `verifier_key` against the embedded `vk_digest` from `manifest.toml` and fail-fasts. `moonproof codegen --check` runs in CI as a structural-diff gate (above). `moonproof watch` keeps the generated code current during dev. The `ir.lock.json` is committed — `git diff` shows precisely what changed.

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
| 2026-04-25 | Witnesses are user code; codegen emits the trait/interface only | Anchor's stance — IDL describes shape; user provides bodies. Universal across smart-contract codegen tooling. |
| 2026-04-25 | "Best-in-class" framing in summary, not load-bearing assertions | The technical claims stand on their own. Marketing framing exists to justify the seven-language ambition — an honest assertion (no competitor ships seven from one source today), not a permanent moat. |
| 2026-04-25 | **Canonical input: `.bzkir` + extended `contract-info.json` ONLY** (post-review revision) | Original draft proposed parsing `index.js` via SWC. Three reviewers + the author flagged this as the wrong dependency direction: index.js references runtime-resolved `_descriptor_N` calls that AST parsing cannot resolve, snapshot tests pass tautologically (emitter compared to itself), and any compactc emit change silently breaks all seven generated languages. **Phase 0 prerequisite: contribute `ledger[]` and `witnesses[]` schema to upstream `contract-info.json`.** This is not a "v2 path" — it is the foundation. Per the user's directive: "we should not depend on generated js — we should depend on the zkir and .json, the canonical runtime representation." |
| 2026-04-25 | **Canonical input collapses to `runtime-ir.json` (single file)**, superseding the `.bzkir + extended contract-info.json` pair | The patched compactc fork (`salamaashoush/compact:feat/json-ir-emitter`) ships a `runtime-ir-passes` emitter that walks `Ltypescript` IR and produces a single JSON document carrying everything every host language needs: type descriptors, ledger schema, witness signatures, per-circuit Statement/Expression body IR (every Compact construct walked, including stdlib helpers), constructor `initial-state` + `init-ops` + `register-operations`, ADT-Op invocations with **pre-expanded VM op sequences**, and threaded argument expressions. This is strictly more than what the prior decision required (the proposed `contract-info.json` extension was `ledger[]` + `witnesses[]`; runtime-ir.json carries those plus circuit bodies plus pre-expanded ops). The `crates/runtime-ir` Rust consumer is shipped with 10 round-trip tests across 4 moonproof + 3 OwlID production fixtures. Stage 1 of the original three-stage pipeline collapses (it's already shipped). The "extend contract-info.json upstream" prerequisite is replaced by "upstream the `runtime-ir-passes` pass to LFDT-Minokawa/compact" — same dependency direction, more complete artifact. |
| 2026-04-25 | **`index.js` and `index.d.ts` are explicit non-inputs** (post-review revision) | Treating TS host artifacts as input would couple every other host language's codegen to TS type semantics — a layering inversion. The seven generated languages are siblings; none privileged. |
| 2026-04-25 | **Architecture: protoc-plugin shape, not seven Rust crates of string templates** (post-review revision) | Codegen reviewer flagged the original "seven crates" approach as the OpenAPI-Generator failure mode (Java template-per-language sprawl). protoc shipped one core binary + per-language plugins via `CodeGenRequest`/`CodeGenResponse`; tonic-build + protoc-gen-* + typechain all do this. Plugins written in their NATIVE host language (TS plugin in TS via ts-morph, Python plugin in Python via Jinja2, Go plugin in Go via text/template). Each plugin author works in their native idiom; adding an eighth language doesn't touch the cargo workspace at all. |
| 2026-04-25 | **Type table expanded to cover all of Compact's actual type system** (post-review revision) | Codegen reviewer flagged missing types: `Vector<N,T>`, `Map<K,V>`, `MerkleTree<N>`, `Field` (BLS scalar — NOT 32-byte bytes), `Opaque<"string">`, `Cell<T>`, `Counter`, `Set<T>`, recursive structs, `Either` discriminator naming convention, `Uint<0..N>` ranges (not byte-multiples). Table now lives in versioned `types.toml` (TOML, not Rust source) so adding a Compact type is a TOML edit + one regression row, not a code change. Determinism-critical rows (Either tag naming, BTreeSet/BTreeMap iteration order) cannot be overridden per language. |
| 2026-04-25 | **Privacy primitives surfaced as first-class IR fields** (post-review revision) | Blockchain-protocol reviewer flagged that the original `op_sequence: Vec<OpIR>` captured the easy 60% but hand-waved the privacy-relevant 40%: zswap kernel-effect segments, dust-action segment IDs, transcript partitioning (gather→verify mode flips for `Op::Popeq`), witness call sites with PS lifetime, Pedersen randomness slots. New `PrivacyMetadata` struct in `ContractIR` carries each of these explicitly, derived from `.bzkir`'s structural information or Phase 0's extended `contract-info.json`. The codegen does not invent any of this; it threads what compactc already knows into the generated client. |
| 2026-04-25 | **Key material: content-addressed `manifest.toml`, not `include_bytes!`** (post-review revision) | Three reviewers flagged independently: (Rust) multi-MB prover keys via `include_bytes!` wreck rust-analyzer; (Security) committed prover bytes have no tamper detection; (Codegen) `include_bytes!` couples generated code to a specific filesystem layout. New `manifest.toml` carries `(path, sha256)` per artifact — small, diffable, signed by CI, committed alongside generated code. Generated code references the manifest, loads at runtime, verifies sha256 before use. SDK additionally cross-checks loaded VK digest against on-chain `verifier_key` at deploy time. Two-level integrity: manifest hash + on-chain hash. |
| 2026-04-25 | **`ir.lock.json` for structured contract-evolution diffs** (post-review revision) | Codegen reviewer flagged: original draft had no contract-evolution story beyond "we report the breaking change." Replacement: every codegen run writes `ir.lock.json` (canonical TypedContractIR as JSON), committed to git like Cargo.lock. `moonproof codegen --check` becomes a STRUCTURAL diff, not a text diff: machine-readable, language-neutral, identifies "potentially breaking" type narrowings or witness additions. PR reviewers see ABI evolution in the diff without reading generated source. |
| 2026-04-25 | **Cross-language equivalence is table-driven, not per-circuit** (post-review revision) | Codegen reviewer's "one assertion per circuit catches almost nothing" critique. Replacement: every row in `types.toml` has a corresponding scenario in `tests/contract/types/equivalence.toml`. Same input fed through every language must produce byte-identical output. Catches `Either`-tag drift, `BigInt` precision loss, signed/unsigned coercion, decimal-scale mistakes — categorically, not anecdotally. |
| 2026-04-25 | **Generated Rust code stays in `src/generated/`** (preserved from original) | Inside user's crate, picks up cargo's existing build cache, lints can be `#[allow]`'d at module level. The Rust-engineer review concern about IDE responsiveness is addressed by removing `include_bytes!` (above), not by moving location. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1 (no silent scaffolding — codegen output goes into user-controlled trees; we generate, we don't auto-commit), §3 (read source first — every claim about compactc output is grounded in `crates/test-fixtures/contracts/counter/`), §6 (Rust core, thin wrappers — generators emit code; algorithms stay in `moonproof-runtime`), §11 (load-bearing tests — version-pinning matrix is load-bearing).
- [`docs/VISION.md`](../VISION.md) — "Compact compiler" lessons (line 187-191: "compactc is a Scheme binary"; "It emits both TS/JS … AND raw `.zkir` files + proving keys"). The codegen consumes `runtime-ir.json` (added by the patched fork) plus the existing `.bzkir` + `keys/` material referenced via `manifest.toml`.
- [`docs/HANDOVER.md`](../HANDOVER.md) — "How to call a contract from downstream code" section (lines starting "Until a `#[derive(MoonproofContract)]` macro lands…"). This RFC fills that gap.
- [`docs/rfcs/0001-multi-language-ffi-bridges.md`](0001-multi-language-ffi-bridges.md) — RFC 0001's UniFFI / NAPI-RS bindings are the transport for non-Rust generated code. Codegen's per-language emitters target those bindings; RFC 0001 also exposes `MoonproofClient::deploy_from_ir` as the dynamic-loading sibling to typed clients.
- [`docs/rfcs/0002-cli-env-and-wallet-management.md`](0002-cli-env-and-wallet-management.md) — RFC 0002's CLI extends the same `moonproof` binary `moonproof codegen` lives in. Its `tools/upstream-pins.toml` allowlist mechanism pins the compactc fork until upstream merges `runtime-ir-passes`.
- [`docs/rfcs/0003-dapp-framework.md`](0003-dapp-framework.md) — RFC 0003's `MoonproofClient` + `DeployedContract` are the targets of generated Rust code. Generated typed clients call `client.deploy(executable)` and `deployed.call(circuit, args)` per RFC 0003's API. RFC 0003 also exposes `client.deploy_from_ir(json, witnesses)` as a sibling for dynamic / tooling use cases — same `DeployedContract` return type.
- [`crates/runtime-ir/`](../../crates/runtime-ir/) — **the typed Rust consumer of `runtime-ir.json`. Already shipped.** This RFC's Stage 1 IS this crate. 10 round-trip tests across all 7 fixtures (4 moonproof + 3 OwlID production contracts) verify schema parse + descriptor-table well-formedness + adt-op vm-ops non-empty + register-operations matches provable circuits.
- [Patched compactc fork — `salamaashoush/compact:feat/json-ir-emitter`](https://github.com/salamaashoush/compact/tree/feat/json-ir-emitter) — adds `compiler/runtime-ir-passes.ss`. Schema spec at `doc/runtime-ir.md`. Verified locally against all 7 fixtures.
- [`crates/runtime/src/executables/counter.rs`](../../crates/runtime/src/executables/counter.rs) — current 169-LOC hand-written `ContractExecutable`. Codegen's first regression gate: replace this and prove the generated code matches.
- [`crates/runtime/src/executables/mint.rs`](../../crates/runtime/src/executables/mint.rs) — current ~280-LOC hand-written executable for a coin-emitting contract. Second regression gate.
- [`crates/runtime-ir/tests/fixtures/`](../../crates/runtime-ir/tests/fixtures/) — runtime-ir.json fixtures committed for round-trip testing: counter / registry / mint / vault (moonproof) plus issuer_registry / revocation_registry / identity_registry (OwlID production contracts targeted for sidecar replacement).
- [Anchor IDL](https://www.anchor-lang.com/docs/basics/program-structure) — prior art for "IDL JSON → typed TS client." Same shape, single language; this RFC generalizes to seven.
- [CosmWasm `ts-codegen`](https://github.com/CosmWasm/ts-codegen) — closest prior art. Generates TS clients (queries, executes, types, React Query hooks) from `cargo schema` JSON.
- [Soroban `stellar contract bindings typescript`](https://developers.stellar.org/docs/build/smart-contracts/getting-started) — single-language analog. We generalize.
- [`typechain` (EVM)](https://github.com/dethcrypto/typechain) — TS bindings from EVM ABI. Multi-target (ethers, web3.js, viem) via plugins; same architectural pattern as our per-language emitters.
- [`protoc` plugin protocol](https://protobuf.dev/reference/cpp/api-docs/google.protobuf.compiler.plugin/) — `CodeGeneratorRequest` / `CodeGeneratorResponse`. The architectural pattern Stage 2 of this RFC adopts: one core, N plugins each in their native language.
