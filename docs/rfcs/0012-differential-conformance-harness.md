# RFC 0012: Real Differential Conformance Harness (`IrExecutable` & `compact-lift` vs. Upstream `@midnight-ntwrk/compact-runtime`)

| Field | Value |
|---|---|
| Status | Implemented |
| Created | 2026-11-29 |
| Related | `crates/runtime`, `crates/compact-lift`, `crates/test-fixtures/contracts`, `scripts/conformance-worker.mjs` |

---

## 1. Motivation & Gap Analysis

Moonproof executes Compact contracts off-chain via two IR producers feeding one Rust interpreter (`moonproof_runtime::IrExecutable`):

1. **Fork IR (`runtime-ir.cbor`)** — emitted directly by the patched `compactc` fork.
2. **Lifted IR (`moonproof_compact_lift::lift_index_js`)** — transpiled from stock upstream `compactc`'s `contract/index.js`.

Today's test suite leaves a critical blind spot:
- `crates/compact-lift/tests/differential.rs` compares static lifted IR JSON against static fork IR JSON — it never executes upstream `contract/index.js`.
- `crates/runtime/tests/*_ir_executable.rs` validates `IrExecutable` mostly against hand-written Rust expectations (or pre-recorded static JSON vectors for pure curve circuits only).

If Moonproof's interpreter or lifter subtly diverges from upstream `@midnight-ntwrk/compact-runtime@0.21.0` on any stateful VM op, `AlignedValue` atom padding, Merkle tree update, `blockTime` check, `ZswapLocalState` coin accounting, `privateTranscriptOutputs`, `publicTranscript`, or revert boundary, proofs produced off-chain will fail verification on a real Midnight node.

### Verified Ecosystem Facts
- All 16 compiled fixtures under `crates/test-fixtures/contracts/` ship BOTH upstream `contract/index.js` (targeting `@midnight-ntwrk/compact-runtime` `0.21.0`) AND `runtime-ir.cbor`.
- The workspace `bun.lock` already pins `@midnight-ntwrk/compact-runtime@0.21.0` alongside `@midnightntwrk/onchain-runtime-v4@4.0.2`.
- Executing `Contract.initialState` and `Contract.circuits.<name>` under Bun + `@midnight-ntwrk/compact-runtime@0.21.0` returns the full `ContractState.serialize()` bytes (`midnight:contract-state[v8]:...`) and `context.callProofDataTrace[0]` (`input`, `output`, `publicTranscript`, `privateTranscriptOutputs`, `zswapLocalState`, `events`).

---

## 2. Design: 3-Way Differential Execution Triangle

For every test scenario (constructor + multi-step stateful call sequence, including both valid calls and expected reverts), the harness executes the **exact same inputs, initial state, timestamps, caller coin public key, contract address, and scripted witness responses** across **all three engines**:

```text
                Same (ctor_args, calls, witnesses, tblock, coin_pk, addr)
                        ┌──────────────────┼──────────────────┐
                        ▼                  ▼                  ▼
           Upstream contract/index.js  Fork runtime-ir.cbor  Lifted index.js
           (@midnight-ntwrk/           (IrExecutable)        (compact-lift ->
            compact-runtime@0.21.0)                           IrExecutable)
                        │                  │                  │
                        └──────────────────┴──────────────────┘
                         Byte-for-byte canonical comparison:
                         1. ok / revert parity
                         2. ContractState.data.state bytes (tagged_serialize)
                         3. input & output AlignedValue (atoms + alignment)
                         4. privateTranscriptOutputs (atoms + alignment)
                         5. publicTranscript op count, opcodes & popeq results
                         6. zswapLocalState (currentIndex, inputs, outputs)
                         7. witness invocation log & nextPrivateState
```

### 2.1 Persistent Worker (`scripts/conformance-worker.mjs`)
- Runs a single persistent Bun subprocess communicating over newline-delimited JSON (NDJSON) on `stdin`/`stdout` (avoiding per-call runtime startup cost).
- Resolves `@midnight-ntwrk/compact-runtime@0.21.0` via `NODE_PATH` (auto-discovered from `node_modules/.bun/@midnight-ntwrk+compact-runtime@0.21.0/node_modules` or `MOONPROOF_COMPACT_RUNTIME_NODE_PATH`).
- **Unambiguous typed JSON wire encoding**:
  - `{ "$u8": "<hex>" }` $\leftrightarrow$ `Uint8Array` / `RuntimeValue::Bytes`
  - `{ "$bi": "<decimal>" }` $\leftrightarrow$ `bigint` / `RuntimeValue::Int`
  - Primitives (`boolean`, `null`), arrays, and plain objects map 1-to-1.
- **Commands**:
  - `init`: loads `contract/index.js`, constructs `new Contract(witnesses)`, invokes `initialState(ctorContext, ...args)`, returns `{ ok, stateHex, privateState, zswap }` (or `{ ok: false, error }`).
  - `call`: reconstructs `ContractState.deserialize(stateBytes)` + `createCircuitContext(...)`, runs `contract.circuits[name](ctx, ...args)` with deterministic scripted witness queue (recording every witness invocation's name), and returns `{ ok, stateHex, privateState, input, output, privateTranscriptOutputs, publicTranscript, zswap, witnessCalls }` (or `{ ok: false, error }`).

### 2.2 Canonical Comparison Rules
1. **State parity**: Upstream returns `ContractState.serialize()` containing `data = finalQueryContext.state`. Rust deserializes it via `moonproof_ledger::serialize::tagged_deserialize::<ContractState<InMemoryDB>>` and compares `tagged_serialize(&js_cs.data.state) == tagged_serialize(&rs_cs.data.state)` byte-for-byte.
2. **AlignedValue parity (`input`, `output`, `privateTranscriptOutputs`)**: Each `AlignedValue` is normalized to `{ atoms: Vec<Vec<u8>>, alignment: Vec<AlignmentAtom> }` (`"field"` or `"bytes:<len>"`). Both `input`, `output`, and every entry of `privateTranscriptOutputs` must match exactly.
3. **Public transcript parity**: Compare `publicTranscript.len()`, every VM opcode tag in sequence, and every `popeq` read result (`upstream.popeq.result` vs. Rust's `popeq_read_results` queue).
4. **Zswap parity**: Compare `currentIndex`, `inputs.len()`, `outputs.len()`, and each coin's `(nonce, color, value)`.
5. **Revert parity**: If upstream throws (e.g. assertion failure, expired timelock, invalid Schnorr signature, invalid Merkle proof, unauthorized owner, paused contract), BOTH fork IR and lifted IR must also return `Err(...)`. Conversely, if upstream succeeds, neither Rust engine may error.

### 2.3 Ownership & Boundary Compliance
- Runtime crates (`crates/runtime`, `crates/runtime-ir`, `crates/runtime-bindings`) stay 100% untouched in normal dependencies (preserving `check-runtime-boundary` and WASM size budget).
- The conformance harness lives in `crates/compact-lift/tests/upstream_conformance.rs` (dev-dependencies only: `moonproof-runtime`, `moonproof-ledger`, `tokio`, `hex`) + `scripts/conformance-worker.mjs` + a `just conformance` recipe in `justfile`.
- If `bun` or `@midnight-ntwrk/compact-runtime@0.21.0` is absent on a Rust-only host, the suite skips with an explicit notice unless `MOONPROOF_REQUIRE_CONFORMANCE=1` is set (which hard-fails in CI).

---

## 3. Fixture Matrix (Stage 1 Coverage)

Exercises real multi-step stateful sequences + revert cases across the fixture corpus:

| Fixture | Features Verified |
|---|---|
| `counter` | `Counter` init + multi-increment state & transcript parity |
| `adder` | Typed `Uint` arithmetic, input/output `AlignedValue` parity, overflow revert |
| `caller_probe` | `ownPublicKey()` / caller context parity (`capture`, `get`) |
| `registry` | Witness invocation (`localCount`), private-state rotation, `privateTranscriptOutputs`, `Map`/`Counter` writes |
| `members` | `MerkleTree` insertions (`join`) + valid Merkle proof (`prove`) + invalid proof revert parity |
| `curve_points` | Jubjub, secp256k1, secp256r1, Ed25519 struct encoding, curve ops, and ledger cell persistence |
| `schnorr` & `schnorr_gate` | Schnorr verification success + tampered-signature revert parity |
| `timelock` | Constructor args + `tblock` before-deadline revert + at/after-deadline success + `nextNonce` witness |
| `mint` | Shielded token minting + `ZswapLocalState` output coin parity |
| `token_deposit` & `vault` | Shielded `receiveShielded` / `sendShielded` + `ZswapLocalState` inputs/outputs |
| `unshielded_payout` | Unshielded deposit / withdraw / payout kernel ops |
| `predicate_registry` | Production-scale 13-circuit contract with constructor args, 9 witnesses, `Ownable`/`Pausable` access-control reverts, and age/email/KYC/personhood predicates |

*(Stage 2 follow-up: cross-contract `adder_caller` / `caller_proxy` via a shared `ContractModuleProvider` + `ContractStateProvider` bridge in the worker.)*

---

## 4. Verification Plan
1. Run `cargo test -p moonproof-compact-lift --test upstream_conformance -- --nocapture` with `MOONPROOF_REQUIRE_CONFORMANCE=1`.
2. Verify all fixtures execute 3-way (Upstream JS == Fork IR == Lifted IR) with zero skipped assertions.
3. Fix any real divergence uncovered in `crates/runtime` or `crates/compact-lift` (never weaken assertions to hide a real mismatch!).
4. Run `just ready` (`clippy`, `check-ledger-boundary`, `check-runtime-boundary`, `check-debug-secrets`).
