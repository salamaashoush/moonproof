# E2E Parity Bug Inventory

> Tracks gaps surfaced while running real upstream Compact contracts through
> moonproof's CLI / console / runtime stacks. Each entry must be **fixed
> properly** — no workarounds, no hardcoded JsonValue stand-ins, no "later"
> punts. If a fix needs research, the entry stays open and the user picks
> when to take it.
>
> Driven by the parity sweep: `examples/bboard` (Compact source from
> `/Workspace/example-bboard/contract/src/bboard.compact`) is the first
> exercise; subsequent contracts add coverage as we go.

## Conventions

- **Owner**: which crate owns the fix.
- **Severity**: `blocker` (E2E can't proceed), `gap` (works but partial),
  `polish` (UX only).
- **Reference**: where the canonical behaviour lives upstream
  (`compact/compiler/typescript-passes.ss`, `midnight-js`, `midnight-wallet`).

---

## #1 — `moonproof init --template rust` fallback path broken (offline)

**Severity**: gap
**Owner**: `crates/cli/src/commands/init`
**Repro**:
```bash
cd $(mktemp -d)
moonproof init demo --template rust
# fatal: could not read Username for 'https://github.com'
# falling back to bundled templates
# error: template `rust/rust` not found in source `bundled@0.1.0`
```

**Root cause**: when github fetch fails, the bundled fallback resolves a
path of `rust/rust` instead of `rust`. Bundled templates ship `counter`
only; the fallback template name is wrong.

**Fix sketch**: bundle a `rust/` template variant, or normalise the
fallback lookup so `--template rust` resolves to the bundled `rust`
template. Mirror what `--template typescript` should do too.

**Reference**: RFC 0008 §K, `feedback_no_inline_template_strings.md`,
`feedback_no_github_urls_in_templates.md`.

---

## #2 — `Opaque<JubjubPoint>` not handled in runtime + codegen

**Severity**: gap (no real Compact contract triggers it today)
**Owner**: `crates/runtime` + `crates/codegen` + `crates/codegen-core`
**Repro**: not yet — needs a fixture that surfaces JubjubPoint at the
boundary. Compact stdlib uses it internally; not emitted as a circuit
arg / return / ledger type by any committed contract.

**Root cause**: compactc's TS codegen handles `Opaque<"JubjubPoint">`
inline at `compact/compiler/typescript-passes.ss:2762-2777` (equality
compares `.x` and `.y`) and `:2817` (default `{x: 0n, y: 1n}`). Our
runtime's `descriptor::encode_opaque` (`crates/runtime/src/ir/descriptor.rs:68-95`)
errors on it; codegen-core mirrors the same gap.

**Fix sketch**: when a fixture surfaces JubjubPoint, mirror the TS
shape exactly:
1. Runtime `encode_opaque` / `decode_aligned_value` arms: emit / accept
   `{x: <32-byte hex>, y: <32-byte hex>}` JSON shape, two `ValueAtom`s
   on the wire (mirrors `tcompoint`-style x+y emission upstream).
2. codegen-rust: emit a struct binding `pub struct JubjubPoint { pub x:
   [u8; 32], pub y: [u8; 32] }` plus equality (matches TS pass's
   inline `.x === .y` comparison).
3. Test against a fixture that exercises it. Investigate whether
   `compact/examples` has any contract that puts JubjubPoint at the
   boundary; if not, document as closed-by-stdlib-shape.

**Reference**: `compact/compiler/typescript-passes.ss:2762-2820`,
`compact/runtime/src/compact-types.ts:386-414`.

---

## #3 — codegen-rust ledger emitter only supports `Counter`

**Severity**: blocker (any contract with `Cell<T>` / Map / Set / List /
MerkleTree / HistoricMerkleTree ledger fields fails `moonproof build`)
**Owner**: `crates/codegen/src/rust/surface.rs`
**Repro**:
```bash
cd examples/bboard
moonproof build
# step 2/3: codegen
# error: emitting Rust source for `bboard`
#        caused by: ledger field 'state' has unsupported storage shape 'Cell'
```

**Root cause**: `surface.rs:emit_one_ledger_field` matches only the
`"Counter"` storage discriminant. Every other shape errors with
`UnsupportedLedgerStorage`. Runtime side is fine — `codegen_support`
exposes `read_cell_field`, `read_map_field`, `read_set_field`,
`read_list_field`, `read_merkle_tree_field`,
`read_historic_merkle_tree_field`. The emitter just hasn't been
written.

**Fix sketch — must mirror compactc's TS Ledger emission verbatim**
(`compact/compiler/typescript-passes.ss:935-1028`):

For each ledger field, dispatch on storage shape and emit a TYPED
method per `op-class`:

| storage | midnight-js shape | moonproof Rust target |
|---|---|---|
| `Counter` | `field: bigint` (read) | `pub async fn #name() -> Result<u64>` (already shipped) |
| `Cell<T>` (with read op) | `readonly field: T` | `pub async fn #name() -> Result<T>` where `T` is the resolved Rust binding for the inner descriptor |
| `Map<K, V>` | `field: { lookup(k): V; member(k): bool; size(): bigint; isEmpty(): bool; ... }` | object with one method per op |
| `Set<T>` | `field: { member(t): bool; size(): bigint; isEmpty(): bool; ... }` | same |
| `List<T>` | `field: { head(): Maybe<T>; isEmpty(): bool; length(): bigint; ... }` | same |
| `MerkleTree<N, T>` | `field: { isFull(): bool; root(): Bytes<32>; ... }` | same |
| `HistoricMerkleTree<N, T>` | `field: { ...same as MerkleTree, plus checkRoot(r): bool }` | same |

Required sub-work:

- **Typed JSON → Rust decoder per descriptor.** `read_cell_field`
  returns `serde_json::Value`; the emitter needs to wrap that with a
  decoder generated alongside each binding. Either extend the
  `codegen-core` resolver to emit a paired decoder fn for every
  `RustBinding`, or generate inline `match`-based decoders in
  `crates/codegen/src/rust/`. Mirror upstream's `CompactType<T>`
  pattern (`compact/runtime/src/compact-types.ts`).
- **Op-class enumeration.** Walk
  `compact/compiler/runtime-ir-passes.ss`'s op-class registry to know
  exactly which methods to emit per storage; mirror the
  `Public-Ledger-ADT-Arg` path the TS pass uses.

**Estimated effort**: 1.5–2 days.

**Reference**: `compact/compiler/typescript-passes.ss:935-1028`
(emission), `compact/compiler/typescript-passes.ss:687-786` (op
enumeration), `compact/runtime/src/compact-types.ts` (CompactType
descriptors).

---

## #4 — `scopedTx` return underspecified for stateful contracts

**Severity**: gap
**Owner**: `crates/console/src/host/scoped.rs`
**Repro**: not yet exercised end-to-end; surfaced by parity audit of
midnight-js's `withContractScopedTransaction`.

**Root cause**: `scopedTx`'s `finalized_to_js` returns `{txHash,
blockHash, blockHeight}` only. Upstream returns
`FinalizedCallTxData<C, PCK>` which carries
`result.private.nextPrivateState`. Stateful contracts inside scope
can't read post-scope private state through the JS return.

**Fix sketch**: walk `data.result` in `finalized_to_js` and emit its
fields (private state, public result, per-call data) onto the JS
object. Match the shape `midnight-js` exposes
(`packages/contracts/src/transaction.ts:31-92`).

---

## #5 — `moonproof wallet new` cannot run headless

**Severity**: gap
**Owner**: `crates/cli/src/commands/wallet.rs`
**Repro**:
```bash
echo y | moonproof wallet new bboard --no-keychain
# error: reading Password for keystore 'bboard-e2e'
#        caused by: No such device or address (os error 6)
```

**Root cause**: `wallet new` calls `prompt::read_new_password` which
reads the env var `MOONPROOF_KEYSTORE_PASSWORD` first (already wired
in `crates/session/src/wallet/prompt.rs:39-`) — works after that —
but the CLI flag set has no `--password-stdin` / `--password-env`
documentation. Fine when env var set, surprising when not. Just a
docs / discoverability gap.

**Fix sketch**: surface `MOONPROOF_KEYSTORE_PASSWORD` in `--help` for
every wallet/keystore command + document in `wallet new`'s long help.
Optionally add an explicit `--password-env <NAME>` flag for clarity.

**Workaround**: `MOONPROOF_KEYSTORE_PASSWORD=… moonproof wallet new …`.

---

## #6 — already covered by env-var support; folded into #5.

---

## #7 — QuickJS runtime drops with non-empty GC object list

**Severity**: polish (output ok, just a final-step assertion)
**Owner**: `crates/console`
**Repro**:
```bash
MOONPROOF_KEYSTORE_PASSWORD=… moonproof console --wallet … --exec script.js
# … script runs, prints output, then:
# moonproof: rquickjs-sys quickjs.c:2205: JS_FreeRuntime:
#   Assertion `list_empty(&rt->gc_obj_list)' failed.
```

**Root cause**: at session shutdown, JS objects allocated in the
QuickJS context are still live when `Runtime::drop` runs the
finaliser. Likely culprits: `Persistent<Function>` witness handles
held by `JsWitnesses` (still in `DeployedEntry`), thread-local
`ctx_tls` raw pointers (cleared by guard but the QuickJS allocator
sees the held Persistent), or static `OnceLock` caches inside
generated code (none here yet — bboard runs through dynamic IR).

**Fix sketch**:
1. Audit `crates/console/src/session.rs` — drop `DeployedEntry` and
   `IrEntry` BEFORE the QuickJS context drops. Today the session
   `Inner` holds them in HashMaps; their `Arc<…>` cycles may keep
   `Persistent` Function clones alive past the runtime's Drop.
2. Explicitly clear `state.deployed.clear()` and `state.irs.clear()`
   in a `Drop` impl for `ReplSession::Inner` BEFORE the QuickJS
   `Runtime` drops in `Engine::Drop`.
3. Sequence engine drop: ensure `Engine::_runtime` (the QuickJS
   Runtime) drops AFTER `_session` so the session-held Persistents
   release first. Today the field order is `_runtime`, `context`,
   `_tokio`, `_session` — drop order is reverse-declaration so
   `_session` drops first ✓ but `Engine::context.drop()` runs before
   `_runtime.drop()` and the QuickJS GC still flags non-empty lists.
4. Verify the fix with `--exec` followed by `--exec` again under the
   same harness.

**Reference**: rquickjs upstream issue tracker for `JS_FreeRuntime`
assertion patterns (typical: persistent values not dropped before
runtime).

---

## #8 — Console deploys don't write `.moonproof/deployments/<network>.toml`

**Severity**: gap
**Owner**: `crates/console/src/host/contracts.rs::deploy_handle`
**Repro**:
```bash
moonproof console --wallet x --exec deploy_script.js   # deploys
moonproof contract list
# no deployments cached at .moonproof/deployments/localdev.toml
```

**Root cause**: REPL `deploy()` host fn submits the deploy tx + wraps
the deployed contract in a session-local registry, but does not call
the deployment-cache writer the CLI's `deploy.rs` uses. Result: CLI
verbs that key on the cache (`contract list`, `contract read`,
`verify`, `deploy --resume`) don't see contracts the REPL deployed.

**Fix sketch**: extract the cache-write helper from
`crates/cli/src/commands/deploy.rs` (already `pub` for module-internal
use — `read_cache`, `write_cache`, `deployment_cache_path`) into a
shared session-level helper, then call it from `deploy_handle` after
`register_deployed`. Mirror the journal entry shape exactly so a
later `moonproof deploy --resume` reconciles.

---

## #9 — CLI `contract call` hardcodes `NoWitnesses`

**Status**: **fixed** (already had `--witnesses-script` + `--witness
<k>=<v>` via `moonproof-witness-adapters` + `CliWitnesses` enum in
`crates/session`).

`crates/cli/src/commands/contract/call.rs::build_witness_backend`
picks one of three backends per call: `--witnesses-script <path>`
spawns a long-lived child process speaking JSON-line stdio (one
request per witness invocation, one response back); `--witness
<name>=<value>` registers a constant return for the named witness;
otherwise `NoWitnesses` (errors loudly if the contract invokes one).

**Verified against bboard 2026-05-03**:

```bash
cat > scripts/witnesses.sh <<'EOF'
#!/bin/sh
SECRET_KEY='"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"'
while IFS= read -r line; do
  case "$line" in
    *'"witness":"localSecretKey"'*)
      printf '{"observed":%s,"next_private_state":{"secretKey":%s}}\n' \
        "$SECRET_KEY" "$SECRET_KEY";;
    *) printf '{"error":"unknown witness"}\n';;
  esac
done
EOF
chmod +x scripts/witnesses.sh

MOONPROOF_KEYSTORE_PASSWORD=bboard moonproof contract call bboard post \
  '"hi from cli"' --witnesses-script ./scripts/witnesses.sh --wallet bboard-e2e
# bboard.post: tx TransactionHash("7b27e0…") (block 10088)

moonproof contract read bboard message   # "hi from cli"
moonproof contract read bboard sequence  # 2
moonproof contract read bboard state     # OCCUPIED
moonproof contract read bboard owner     # e46587… (derived from script SK)

MOONPROOF_KEYSTORE_PASSWORD=bboard moonproof contract call bboard takeDown \
  --witnesses-script ./scripts/witnesses.sh --wallet bboard-e2e
# bboard.takeDown: tx TransactionHash("66f2e7…") (block 10094)
moonproof contract read bboard state     # VACANT
moonproof contract read bboard sequence  # 3
```

The JSON-line protocol covers any executable a user wants to
implement witnesses in (Bash / Python / Node / Bun / compiled Go,
etc.) without forcing a JS engine into the CLI binary path. The
REPL keeps its own in-process `JsWitnesses` bridge for the
`{witnesses: {name: fn}}` JS-object form that's natural inside the
QuickJS REPL.

---

## Status

| # | Status | Blocking? |
|---|---|---|
| 1 | **fixed** (hint message) | no |
| 2 | open | no — no contract surfaces JubjubPoint |
| 3 | **open — blocker for CLI typed-Rust flow** | yes for `moonproof build` typed emitter; **bypassed** by REPL dynamic-IR |
| 4 | open | no — return shape underspecified, not broken |
| 5 | **fixed** (env-var docs in `--help`) | no |
| 7 | open | no — output is correct, GC asserts at exit |
| 8 | **fixed** (cache + journal moved to session crate, REPL deploy writes shared cache) | no |
| 9 | **fixed** (witness-adapters: `--witnesses-script` / `--witness k=v`; bboard verified 2026-05-03) | no |

## E2E exercise outcome (bboard, 2026-05-03)

Driven through `moonproof console --exec scripts/e2e.js`:

✓ `compactc` build via `moonproof build --no-codegen --no-cargo`
✓ `wallet new` (env-var-passworded)
✓ `faucet` — 50000 NIGHT, 12.4M DUST accrual
✓ `wallet balance` — synced from indexer
✓ REPL `load("contracts/bboard.compact")` — auto compactc + IR cache
✓ REPL `deploy(ir, null, {witnesses, initialState})` — deployed at
  `9e49d50e22b749e38986727f6b9f87d3ccd35730e3e1d8f27fc63d02f3eee620`
✓ Ledger reads via `c.ledger.{state, message, sequence, owner}()` —
  Cell<Enum>, Cell<Maybe<Opaque<string>>>, Counter, Cell<Bytes<32>>
✓ Circuit `c.post("hello world")` — witness fired, owner derived
  from secret key, state OCCUPIED
✓ Circuit `c.takeDown()` — state VACANT, sequence incremented
✓ `dev start/stop/status`, `doctor`, `toolchain list`, `network list`
✓ CLI `deploy bboard` (separate deploy that updates cache)
✓ CLI `contract list / inspect / read state|sequence|message|owner`
✓ CLI `verify bboard` — VK match
✓ CLI `tx <hash>` — finalized tx decoded
✓ CLI `prove version`, `prove circuit-info --ir post.zkir`

✓ CLI `contract call bboard post / takeDown` — `--witnesses-script`
   path verified end-to-end (bug #9 closed)
⚠ QuickJS GC assertion at console exit (bug #7) — output correct,
   only a finaliser warning

CLI typed-Rust flow stays blocked on #3. REPL (dynamic IR via
`IrExecutable`) bypasses codegen entirely and works for every storage
shape today. E2E for bboard proceeds through `moonproof console`
until #3 is fixed.
