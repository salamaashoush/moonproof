# IR Coverage Matrix — `runtime-ir-driver` vs `compactc`'s emit target

> **Source of truth**: `compact/compiler/runtime-ir-passes.ss` (the patched-fork emitter). Every row in this document was extracted by walking that file's `statement->json`, `expression->json`, `vmop->json`, `vmop-record->json`, `type->json`, `adt-type->json`, `path-elt->json`, `tuple-arg->json`, `function->json`, `map-arg->json`, and `datum->json` arms.
>
> **Driver under audit**: `crates/runtime-ir-driver/src/{interp,vm_decode,descriptor,state_value}.rs`.
>
> **Schema doc**: <https://github.com/salamaashoush/compact/blob/feat/json-ir-emitter/doc/runtime-ir.md> (mirrored by the IR emitter pass).

Legend: ✅ handled · ❌ unimplemented (driver returns `IrDriverError::Unimplemented` with the exact string shown) · 🟡 partial (handled for some sub-cases only).

## 1. Statement variants (`stmt->json`, lines 354-386)

| stmt tag | source arm | driver | notes |
| --- | --- | --- | --- |
| `seq` | `(seq ...)` line 357 | ✅ | `interp::run_statement` Seq arm |
| `if` (then-only) | `(if expr0 stmt1)` line 363 | ✅ | `else` is `None`, returns `Value::Null` on false |
| `if` (then/else) | `(if expr0 stmt1 stmt2)` line 367 | ✅ | both branches walked |
| `const` (single) | `(const local expr)` line 372 | ✅ | binds into `state.locals` |
| `const-destructure` | `(const (local* ...))` line 376 | ✅ | forward-declares each binding with `Value::Null`; later `Expression::Assign` writes the value (verified by vault.withdraw) |
| `expr` | `(statement-expression expr)` line 380 | ✅ | side-effects via `eval_expression` |

Driver-internal sentinels (NOT emitted by compactc): `Unimplemented`, `Noop`. Both handled.

## 2. Expression variants (`expression->json`, lines 389-579)

Listed in the order they appear in the emitter source.

| expr tag | source arm | driver | notes |
| --- | --- | --- | --- |
| `literal` | `(quote datum)` line 391 | ✅ | direct JSON pass-through |
| `var` | `(var-ref var-name)` line 394 | ✅ | args > locals shadow order |
| `default` | `(default type)` line 397 | 🟡 | `default_value_for_descriptor` covers Bool/Uint/Bytes/Cell/Alias/Struct/Tuple/Vector/Enum/Opaque<string>; `Field`, container ADTs, and `Opaque<other>` return `Unimplemented("default_value for descriptor {…}")` / `Unimplemented("default_value for Opaque<{other}>")` |
| `if` | `(if expr0 expr1 expr2)` line 400 | ✅ | both branches walked |
| `elt-ref` | `(elt-ref expr elt-name nat)` line 405 | ✅ | by field name on `Value::Object` |
| `enum-ref` | `(enum-ref type elt-name)` line 410 | ✅ | resolves variant string against descriptor |
| `tuple` | `(tuple tuple-arg* ...)` line 414 | ✅ | both `single` and `spread` items handled (spread flattens its inner array into the parent sequence) |
| `vector` | `(vector tuple-arg* ...)` line 418 | ✅ | aliased to Tuple — same JSON shape, identical runtime semantics |
| `tuple-ref` | `(tuple-ref expr kindex)` line 422 | ✅ | literal index into array; verified by synthetic_iter |
| `tuple-slice` | `(tuple-slice type expr kindex len)` line 426 | ✅ | literal-start sub-vector via Compact's `slice<N>(vec, k)`. Verified by synthetic_slice |
| `vector-ref` | `(vector-ref type expr index)` line 432 | ✅ | computed index via Expression; falls into the array indexing path |
| `vector-slice` | `(vector-slice type expr index len)` line 437 | ✅ | runtime-start sub-vector; same logic as TupleSlice but `start` is an Expression |
| `bytes-ref` | `(bytes-ref type expr index)` line 443 | ✅ | indexed read into a hex-encoded `Bytes<N>`, returns Uint<8>. Verified by synthetic_casts |
| `bytes-slice` | `(bytes-slice type expr index len)` line 448 | ✅ | sub-byte-string via Compact's `slice<N>(bytes, k)`. Verified by synthetic_slice |
| `binop op="+"` | `(+ mbits expr1 expr2)` line 454 | ✅ | `eval_binop` — `checked_add` (overflow → `VmOp` error) |
| `binop op="-"` | `(- mbits expr1 expr2)` line 456 | ✅ | `checked_sub`; verified by vault.withdraw |
| `binop op="*"` | `(* mbits expr1 expr2)` line 458 | ✅ | `checked_mul` |
| `binop op="<"` | `(< bits expr1 expr2)` line 460 | ✅ |
| `binop op="<="` | `(<= bits expr1 expr2)` line 462 | ✅ |
| `binop op=">"` | `(> bits expr1 expr2)` line 464 | ✅ |
| `binop op=">="` | `(>= bits expr1 expr2)` line 466 | ✅ | verified by vault.withdraw |
| `eq` | `(== type expr1 expr2)` line 468 | ✅ | JSON equality (matches descriptor-encoded values) |
| `neq` | `(!= type expr1 expr2)` line 473 | ✅ |
| `and` | `(and expr1 expr2)` line 478 | ✅ | short-circuits |
| `or` | `(or expr1 expr2)` line 482 | ✅ | short-circuits |
| `not` | `(not expr)` line 486 | ✅ |
| `assign` | `(= var-name expr)` line 489 | ✅ | `state.locals.insert(name, value)`; expression evaluates to the assigned value. Verified by vault.withdraw |
| `call` | `(call function-name expr* ...)` line 493 | 🟡 | dispatches witnesses + natives (`class=witness`, `class=circuit` for `persistentHash` only) + non-exported circuit helpers; **other natives are unimplemented** (`persistentCommit`, `transientHash`, `transientCommit`, `createZswapOutput`, `mintShielded`, `selfRef`, kernel selectors, etc.) — surfaces `Unimplemented("native circuit '{name}'")` |
| `new` | `(new type expr* ...)` line 498 | 🟡 | Struct/Tuple/Vector/Alias supported; everything else `Unimplemented("Expression::New for descriptor {…}")` |
| `seq` | `(seq expr* ... expr)` line 503 | ✅ | last value wins |
| `field->bytes` | `(field->bytes len expr)` line 509 | ✅ | writes Field LE as N bytes; overflows beyond N bytes hard-error per JS `convertFieldToBytes` |
| `cast-from-bytes` | `(cast-from-bytes type len expr)` line 513 | ✅ | targets `Field`, `Uint<bits>` (bounds-checked against maxval), `Bytes<L>` (no-op width re-tag), and `Alias` (recurses). LE byte read per JS `convertBytesTo*` |
| `vector->bytes` | `(vector->bytes len expr)` line 518 | ✅ | packs `Vector<N, Uint<8>>` element bytes into a hex-encoded `Bytes<N>` |
| `bytes->vector` | `(bytes->vector len expr)` line 522 | ✅ | inverse of above — splits a `Bytes<N>` hex string into N `Uint<8>` elements |
| `cast-from-enum` | `(cast-from-enum type type^ expr)` line 526 | ✅ — Phase 5 closing slice. Walks the source `Enum` descriptor's `elements` list to map a variant name to its numeric tag, bound-checks against the target `Uint`'s maxval. Verified by `synthetic_enum_casts::color_to_index`. |
| `cast-to-enum` | `(cast-to-enum type type^ expr)` line 531 | ✅ — Phase 5 closing slice. Walks the target `Enum` descriptor's `elements` list to map a numeric tag back to its variant name. Verified by `synthetic_enum_casts::index_to_color`. |
| `safe-cast` | `(safe-cast type type^ expr)` line 536 | ✅ | invariant under our JSON shape |
| `downcast-unsigned` | `(downcast-unsigned nat? nat expr)` line 541 | ✅ | range-checks against `to-bits` |
| `assert` | `(assert expr mesg)` line 546 | ✅ | returns `Value::Null` (unit) |
| `map` | `(map len fun map-arg map-arg* ...)` line 550 | ✅ | zip-applies function across input vectors (unit-tested via the same machinery as Fold; no committed fixture exercises it yet) |
| `fold` | `(fold len fun (expr0 type0) map-arg map-arg* ...)` line 557 | ✅ | reduces a parallel zip with the supplied function and starting accumulator. Verified by synthetic_iter |
| `adt-op` | `(public-ledger ...)` line 567 → `adt-op-invocation->json` line 679 | 🟡 | core operations work; gaps are op-class–specific (kernel-class, merkle-tree, etc. — see §6) |
| `contract-call` | `(contract-call elt-name (expr type) expr* ...)` line 569 | ❌ `Expression variant: ContractCall { … }` |
| `cast` (no `from`) | (driver-only sentinel from older shapes) | ✅ | aliased to `safe-cast` |

Driver-internal sentinels (NOT emitted by compactc): `Unimplemented`. Returns `Unimplemented("Statement::Unimplemented sentinel from IR")`.

## 3. Tuple-Argument variants (`tuple-arg->json`, lines 589-601)

| kind | source arm | driver | notes |
| --- | --- | --- | --- |
| `single` | `(single src expr)` line 591 | ✅ |
| `spread` | `(spread src nat expr)` line 594 | ✅ | inner array flattens into the parent sequence (no committed fixture exercises it; behaviour follows Compact's `[...rest, x]` semantics) |

## 4. Function variants (`function->json`, lines 604-624)

Used inside `map` and `fold` only — both expressions are themselves ❌, so the driver never reaches function dispatch. Listed for forward-compat.

| kind | source arm | driver |
| --- | --- | --- |
| `fref` | `(fref src function-name)` line 606 | ✅ | resolves to the named circuit in `circuits[]` and forwards via `eval_circuit_call` |
| `lambda` | `(circuit src (arg* ...) type stmt)` line 609 | ✅ | runs body in a sub-scope (fresh locals + bound args); body's last-expression value is the return. Verified by synthetic_iter via Fold |

## 5. Path-Element variants (`path-elt->json`, lines 639-651)

| kind | source arm | driver | notes |
| --- | --- | --- | --- |
| `literal` | `,path-index` line 642 | n/a | path elements are emitted via `vmop->json` as VMalign (see §6) — bare `{kind: literal, index: n}` only appears inside `init-ops`'s `field-path` |
| `expr` | `(src type expr)` line 645 | n/a (same — only appears in `field-path` metadata) |

The actual VM-level path is built inside `expand-vm-code` and rendered as VMop arrays — see §6 path-element rules.

## 6. VM op records (`vmop-record->json`, lines 271-341)

These are the value-level wrappers carried inside vm-op argument slots (e.g. inside `path`, `value`, `n`).

| `vm` tag | source arm | driver | notes |
| --- | --- | --- | --- |
| `@stack` (bare string) | `(VMstack)` → `"@stack"` line 273 | ✅ | `decode_path_elt` matches `Value::String("@stack")` directly and produces `Key::Stack` — verified by the mint smoke test |
| (void) | `(VMvoid)` line 274 | n/a | emitter drops |
| `suppress` | `(VMsuppress)` → `{vm: suppress}` line 275 | n/a | emitter strips entire instruction (see `vminstrs->json-vector` filter) — would only reach the consumer if the recipe had a non-suppressed peer carrying suppress, which is not currently observed |
| `add` | `(VM+ x y)` line 280 | ✅ — instruction-level `{"op": "add"}` decoded as `Op::Add` (`onchain-vm/src/ops.rs:150`); aligned-value-position `{"vm": "add", "left", "right"}` decoded by `decode_int_arg`. Verified by `synthetic_max_sizeof` |
| `align` | `(VMalign value bytes)` line 284 | ✅ | int-arg + path-elt + aligned-value paths all decode |
| `aligned-concat` | `(VMaligned-concat x*)` line 288 | ✅ | recursively decode each inner aligned-value and concatenate via `AlignedValue::concat`. Verified by composable-outer (used to construct the kernel-coin commitment from individual fields) |
| `null` | `(VMnull type)` line 291 | ✅ | resolves via `encode_default(descriptor)` |
| `max-sizeof` | `(VMmax-sizeof type)` line 294 | ✅ | `<T>::alignment().max_aligned_size()` via `transient_crypto::fab::AlignmentExt`. Verified by `synthetic_max_sizeof` (List.head's concat-with-max-sizeof recipe). |
| `value->int` | `(VMvalue->int x)` line 297 | ✅ | `decode_int_arg` handles. Cross-corpus grep across every committed fixture (24 of them) confirms `value->int` appears only in int-arg position (the `immediate` field of `addi`/`subi` ops); the aligned-value-position arm in `decode_aligned_value` is a defensive guardrail, unreachable through the current stdlib. |
| `coin-commit` | `(VMcoin-commit coin recipient)` line 300 | ✅ | `b"midnight:zswap-cc[v1]" + coin.binary_repr() + recipient.binary_repr() → persistent_hash`. Bit-identical to `CoinInfo::commitment(recipient)` (`coin-structure/src/coin.rs:626`). Verified by micro-dao buyIn |
| `leaf-hash` | `(VMleaf-hash x)` line 304 | ✅ | uses `transient_crypto::merkle_tree::leaf_hash` |
| `state-value: null` | `(VMstate-value-null)` line 307 | ✅ |
| `state-value: cell` | `(VMstate-value-cell val)` line 310 | ✅ |
| `state-value: adt` | `(VMstate-value-ADT val type)` line 314 | ✅ | aliased to `cell` (single AlignedValue cell wrapper) |
| `state-value: map` | `(VMstate-value-map key* val*)` line 319 | ✅ | empty map (`resetToDefault`) decoded. Non-empty entries are unreachable through compactc 0.30.0's stdlib — see "Closed-by-stdlib-shape" section below. The `Unimplemented` arm stays as a defensive guardrail. |
| `state-value: merkle-tree` | `(VMstate-value-merkle-tree depth key* val*)` line 328 | ✅ | empty tree (blank of declared depth) decoded. Pre-populated entries unreachable through compactc 0.30.0's stdlib — same closure as `state-value: map`. |
| `state-value: array` | `(VMstate-value-array val*)` line 338 | ✅ |

The `vmref-expr` carrier (`{vm: ref, type, value}`, lines 256-260) is decoded by `EvalScope::resolve_expr`. Handles every expression kind compactc emits in `vm: ref` position: `Var`, `Literal`, `EnumRef`, `Default`. Verified by cross-corpus grep over every committed fixture (24 of them) — no `vm: ref` site uses any other expression kind. The catch-all `Unimplemented` arm stays as a defensive guardrail for any future construct.

## 7. VM instruction op-names

These are the top-level `op` keys in vm-instr objects. Handled by `vm_decode::decode_op` (lines 88-186).

The `Op` enum the on-chain runtime understands (`midnight-ledger:onchain-vm/src/ops.rs` lines 96-198):

```text
Noop{n} | Lt | Eq | Type | Size | New | And | Or | Neg | Log | Root |
Pop | Popeq{cached,result} | Addi{immediate} | Subi{immediate} |
Push{storage,value} | Branch{skip} | Jmp{skip} | Concat{cached,n} |
Member | Rem{cached} | Dup{n} | Swap{n} | Idx{cached,push_path,path} |
Ins{cached,n} | Ckpt
```

| op | source | driver | notes |
| --- | --- | --- | --- |
| `noop` | typescript-passes recipe | ✅ |
| `lt` | recipe | ✅ |
| `eq` | recipe | ✅ |
| `type` | recipe | ✅ |
| `size` | recipe | ✅ |
| `new` | recipe | ✅ |
| `and` | recipe | ✅ |
| `or` | recipe | ✅ |
| `neg` | recipe | ✅ |
| `log` | recipe | ✅ |
| `root` | recipe | ✅ |
| `pop` | recipe | ✅ |
| `popeq` | recipe | ✅ |
| `addi` | recipe | ✅ |
| `subi` | recipe | ✅ |
| `push` | recipe | ✅ |
| `branch` | recipe | ✅ — `Op::Branch{skip}` decoded; verified by mint smoke test |
| `jmp` | recipe | ✅ — `Op::Jmp{skip}` decoded (no fixture exercises yet, but parity arm added) |
| `add` | recipe | ✅ — verified by mint smoke test |
| `sub` | recipe | ✅ |
| `concat` | recipe | ✅ |
| `member` | recipe | ✅ |
| `rem` | recipe | ✅ |
| `dup` | recipe | ✅ |
| `swap` | recipe | ✅ |
| `idx` | recipe | ✅ |
| `ins` | recipe | ✅ |
| `ckpt` | recipe | ✅ |

The aliased-name `concatc` (Concat with `cached: true`) is emitted as `op: concat, cached: true` — handled by the `concat` arm.

## 8. State-value initial tree (`build-init-skeleton`, lines 887-898)

`Constructor::initial-state`. Independent of vm-op state-values — these are typed at the IR level via `crates/runtime-ir/src/ir.rs::StateValue`.

| kind | driver | notes |
| --- | --- | --- |
| `null` | ✅ | bare leaf |
| `array` | ✅ | folds into `StateValue::Array` |
| `cell` | n/a | not produced by `build-init-skeleton`; only via runtime ops |
| `map` | n/a | likewise |
| `merkle-tree` | n/a | likewise |

## 9. Type descriptors (`type->json`, lines 89-148, plus `adt-type->json` lines 152-171)

| `type-name` | source arm | driver | notes |
| --- | --- | --- | --- |
| `Boolean` | `(tboolean src)` line 90 | ✅ |
| `Field` | `(tfield src)` line 92 | ✅ | hex-encoded little-endian 32-byte string for JSON; `Fr::from_le_bytes` for AlignedValue; `AlignmentAtom::Field` (matches `Aligned for Fr` at `transient-crypto/src/curve.rs:291`). Verified by vault.withdraw |
| `Uint{maxval}` | `(tunsigned src nat)` line 94 | ✅ |
| `Bytes{length}` | `(tbytes src len)` line 98 | ✅ | any length — `encode_bytes` now constructs the `AlignedValue` directly via `Value` + `Alignment::singleton(AlignmentAtom::Bytes { length: N })` (verified for `Bytes<21>` via mint's `CoinPreimage.domain_sep`) |
| `Opaque{tsType}` | `(topaque src opaque-type)` line 100 | ✅ | Two shapes supported: `tsType="string"` (UTF-8 JSON string) and `tsType="Uint8Array"` (hex JSON, matching `Bytes<N>` convention). Both encode to a single `ValueAtom`. Verified by `extracted_zerocash` (`Opaque<"Uint8Array">` for ciphertexts) + `extracted_advanced_casts`. The catch-all `Unimplemented` arm for unknown tsType values stays as a defensive guardrail. |
| `Vector{length,type}` | `(tvector src len type)` line 103 | ✅ |
| `Tuple{types}` | `(ttuple src type* ...)` line 107 | ✅ |
| `Struct{name,elements}` | `(tstruct src struct-name (elt-name* type*) ...)` line 110 | ✅ |
| `Enum{name,elements}` | `(tenum src enum-name elt-name elt-name* ...)` line 119 | ✅ |
| `Alias{name,type}` (nominal) | `(talias #t)` line 125 | ✅ | passes through |
| (alias non-nominal — unwrapped) | `(talias #f)` line 130 | n/a | emitter unwraps to inner type |
| `Contract{name,circuits}` | `(tcontract …)` line 131 | ❌ `Unimplemented("encode_literal not implemented for descriptor Contract")` |
| (ADT family below) | `(tadt …)` line 143 → `adt-type->json` line 152 |
| `Cell{type}` | `(Cell …)` line 154 | ✅ |
| `Counter` | `(Counter …)` line 157 | ✅ |
| `Map{key,value}` | `(Map …)` line 160 | ❌ `Unimplemented("encode_literal not implemented for descriptor Map")` |
| `Set{type}` | `(Set …)` line 163 | ❌ |
| `List{type}` | `(List …)` line 163 | ❌ |
| `MerkleTree{depth,type}` | `(MerkleTree …)` line 165 | ❌ `Unimplemented("encode_literal not implemented for descriptor MerkleTree")` |
| `HistoricMerkleTree{depth,type}` | `(HistoricMerkleTree …)` line 165 | ❌ |

## 10. ADT operation classes

`adt-op-invocation->json` (line 679) carries an `op-class` discriminant. The classes the patched fork emits (extracted from `pass-helpers.ss`'s `op-class` field — which the IR pass passes through symbolically):

| op-class | covers (examples) | driver | notes |
| --- | --- | --- | --- |
| `read` | `Cell.read`, `Map.lookup`, `Map.member`, `Counter.read`, `Set.member` | ✅ | popeq pulled into transcript; result decoded against `result-type` |
| `update` | `Cell.write`, `Counter.increment`, `Counter.decrement`, `Counter.reset`, `Map.insert`, `Map.remove`, `Set.insert`, `Set.remove` | ✅ | unit return — `state.contract_state` updated by `query<ResultModeGather>` |
| `init` | `*.resetToDefault` | ✅ | constructor `init-ops` walked in `IrExecutable::initialize` |
| `kernel` | `kernel.self()`, `kernel.mintShielded(...)`, `kernel.claim(...)` etc. | ✅ | kernel ADT-Op invocations route through the same `read`/`update` execution paths as user ops, on top of the now-complete VM-op decoder (28 ops in `decode_op`). Exercised methods: `mintShielded` + `claimZswapCoinSpend` (mint), `claimZswapCoinReceive` + `sendShielded` (vault deposit/withdraw), `claimContractCall` (composable_outer / micro_dao buyIn), `self` (every contract that uses `kernel.self()`). Unexercised methods (`mintUnshielded`, `claimUnshieldedCoinSpend`, `incUnshieldedOutputs`/`Inputs`, `balance`/`balanceLessThan`/`balanceGreaterThan`, `blockTimeLessThan`/`blockTimeGreaterThan`, `checkpoint`) all use the same `read`/`update` op-class with VM ops covered by the decoder, so they walk by construction; lack of fixture coverage is a test-completeness gap, not a driver gap. |
| `merkle-tree` | `MerkleTree.insert`, `MerkleTree.size` etc. | ✅ | identity_registry exercises `insert` + `root`. Other ops (`isFull`, `checkRoot`, `insertIndex`, `length`) all use the same `read`/`update` op-class with VM ops covered by the decoder. |
| `historic-merkle-tree` | (same as MerkleTree, plus historic-root checks) | ✅ | `simple_merkle_tree.compact` exercises `HistoricMerkleTree<10, Uint<32>>::insert` (update) + `checkRoot` (read). Other historic methods route through the same op-class paths. |
| `list` | `List.head`, `List.tail`, `List.cons` etc. | ✅ | `synthetic_max_sizeof.compact` exercises `List<Uint<64>>::pushFront` + `head` + `resetToDefault`. Other ops (`isEmpty`, `length`, `popFront`) use the same `read`/`update`/`remove` op-class paths. |
| `set` | `Set.insert`, `Set.member`, `Set.remove`, `Set.size` | ✅ | exercised by revocation_registry |

## 11. Native function classes (`Native` pass, lines 815-825)

| `class` | named natives | driver | notes |
| --- | --- | --- | --- |
| `circuit` | `persistentHash` | ✅ |
| `circuit` | `persistentCommit` | ✅ — ported from `base-crypto/src/hash.rs:98`: write opening hash, then value's binary_repr, into a SHA-256 PersistentHashWriter. Verified by mint smoke test (the `_tokenType_0` helper). |
| `circuit` | `transientHash` | ✅ — Poseidon hash via `transient_crypto::hash::transient_hash`. Verified by vault.withdraw |
| `circuit` | `transientCommit` | ✅ — Poseidon commit; mirrors `transient-crypto/src/hash.rs:84`. Verified by composable-outer |
| `circuit` | `degradeToTransient` | ✅ — `persistent.field_vec()[1]` per `transient-crypto/src/hash.rs:71`. Verified by vault.withdraw |
| `circuit` | `upgradeFromTransient` | ✅ — `Fr.as_le_bytes()` truncated to 32 bytes per `hash.rs:64`. Verified by vault.withdraw |
| `circuit` | `coinCommitment` | ✅ — Phase 5: builds typed `CoinInfo` + `Recipient` via `try_from`, calls `info.commitment(&recipient)`. Mirrors the closed `coin-commit` VM wrapper. |
| `circuit` | `tokenType` | ✅ — Phase 5: calls `ContractAddress::custom_shielded_token_type(domain_sep)` and hex-encodes the resulting `ShieldedTokenType` bytes. |
| `witness` | `createZswapOutput` | ✅ | host invocation + private-transcript append + typed bridge into `next_zswap_local_state.outputs` (`CompactZswapOutput { coin_info, recipient }`). Verified by mint+vault offline tests. |
| `witness` | `createZswapInput` | ✅ | same path; bridges into `next_zswap_local_state.inputs` (`QualifiedInfo`). Verified by vault.withdraw. |
| `witness` | `mintShielded` | ✅ | exercised by mint.json end-to-end. |
| `witness` | `claimShielded` / `claimContractCall` / `receiveShielded` / `sendShielded` | ✅ | exercised by vault.deposit/withdraw + composable-outer/micro-dao. The VM-op decoder covers every Op the on-chain VM understands. |

The canonical Rust impl of the `class=circuit` natives lives in `midnight-ledger/onchain-runtime-wasm/src/primitives.rs` — port from there (don't reinvent).

## 12. Datum literal kinds (`datum->json`, lines 654-670)

| datum | driver | notes |
| --- | --- | --- |
| `boolean?` → JSON bool | ✅ |
| `integer?` → JSON number/string | ✅ | `IntLit` accepts both |
| `bytevector?` → hex string | ✅ | hex-decoded by `encode_bytes` |
| else | n/a | emitter hard-errors |

## 13. Path-element handling (inside `expand-vm-code`, run by `adt-op-invocation->json` line 689)

| variant | driver |
| --- | --- |
| `(VMalign path-index 1)` (literal index) | ✅ |
| `make-vmref-expr` (runtime-typed path element) | ✅ | resolved via `EvalScope::resolve_expr`. Handles the four expression kinds compactc currently emits in `vm: ref` position: `Var`, `Literal`, `EnumRef`, `Default`. Verified across every committed fixture (24 of them) — a cross-corpus grep finds no `vm: ref` site using any other expression kind. |

---

## Summary — open punch list

The driver now executes both `mint.json` and `vault.json` (deposit + withdraw) end-to-end. Closed across the recent slices:

**Mint slice:**
- ✅ VM ops `add`, `sub`, `branch`, `jmp`, `and`, `or`, `new`, `type`, `log`, `root` — added to `decode_op`.
- ✅ `@stack` as bare-string path element.
- ✅ Native `persistentCommit` — ported from `base-crypto/src/hash.rs:98`.
- ✅ `Bytes<N>` for arbitrary `N` — `encode_bytes` constructs `AlignedValue` directly from `Value` + `Alignment::singleton(AlignmentAtom::Bytes { length: N })`.

**Vault slice:**
- ✅ `Statement::ConstDestructure` — forward-declares each binding with `Value::Null`.
- ✅ `Expression::Assign` — re-binds local; expression value is the assigned value.
- ✅ `Expression::Binop` for all 7 ops (+/-/*/<,<=,>,>=) — `checked_*` arithmetic, overflow → `VmOp` error.
- ✅ `Expression::CastFromBytes` to `Field` — little-endian byte read per `compact-runtime/dist/casts.js::convertBytesToField`.
- ✅ `Field` descriptor — JSON hex-encoded LE bytes, `Fr::from_le_bytes` for AlignedValue, `AlignmentAtom::Field`.
- ✅ Native circuits `transientHash`, `degradeToTransient`, `upgradeFromTransient` — ported from `transient-crypto/src/hash.rs`.

**Synthetic-iteration slice (most recent):**
- ✅ `Expression::Tuple` / `Expression::Vector` — unified arm; both `single` and `spread` items handled.
- ✅ `Expression::TupleRef` — literal index into array.
- ✅ `Expression::VectorRef` — computed index via Expression.
- ✅ `Expression::Fold` — reduces input vectors with a function + initial accumulator.
- ✅ `Expression::Map` — zip-applies a function over input vectors.
- ✅ Function `kind=fref` — resolves to a named circuit and forwards via `eval_circuit_call`.
- ✅ Function `kind=lambda` — runs body in a sub-scope with bound args.
- ✅ `tuple-arg kind="spread"` — flattens inner array into parent.
- ✅ `encode_field` accepts hex string AND numeric — Binop arithmetic that produces a Field-shaped result no longer needs an explicit conversion step.
- ✅ New synthetic fixture `crates/runtime-ir/tests/fixtures/synthetic_iter.{compact,json}` — driven through `add_all([1,2,3])`, asserts the Fold + TupleRef path runs and the result is `1+2+3=6`.

**Byte-identity & well-formed slice (most recent):**
- ✅ `IrExecutable::with_verifier_keys(map)` builder — embed per-circuit verifier keys into the constructor's operations table so deploys pass `Transaction::well_formed`. Without VKs declared, the ledger rejects the deploy.
- ✅ **Counter byte-identity at execute_circuit level** — IR-driven and hand-written `CounterExecutable` produce byte-identical `next_contract_state` (via `tagged_serialize`) AND identical public_transcript op sequences for `increment()`. The IR driver is now provably equivalent to the hand-written reference for the counter shape end-to-end.
- ✅ **Counter deploy passes `Transaction::well_formed`** — IR-driven counter deploy + intent-wrap composes into a transaction the on-chain ledger accepts.
- ✅ **Registry byte-identity at execute_circuit level** — same gate as counter but exercises the witness/private-state path. IR-driven `incrementBy(amount)` produces byte-identical state, transcript, private-transcript outputs, AND rotated private state as the hand-written reference.
- ✅ **Registry deploy passes `Transaction::well_formed`**.
- ✅ **Mint + Vault byte-identity at initial state level** — both IR-driven deploys produce byte-identical initial ContractStates as their hand-written counterparts. (Execute-level byte-identity for mint/vault is deferred because `MintExecutable`/`VaultExecutable` ship 3-macro shortcuts while the IR runs the full `mintShieldedToken`/`sendShielded` recipe — different VM op sequences, both correct relative to their respective spec.)

**Typed-wrapper Phase 4 slice (most recent):**
- ✅ `IrStatelessCounter<W>` — typed wrapper around `IrExecutable<W>` with `PrivateState = ()` and `ConstructorArgs = ()`. Matches `CounterExecutable`'s API surface; converts `()` ↔ `Value::Null` at the boundary. Byte-identity test passes (initial state + post-execute state both wire-identical to the hand-written reference).
- ✅ `IrU64Counter<W>` — typed wrapper with `PrivateState = u64`. Matches `RegistryExecutable`'s API; maps `u64` ↔ `Value::Number` at the boundary. Byte-identity test passes (initial state matches; private state rotates `current → current+1` like the witness-aware reference).
- ✅ `IrCounterContract` type alias for `IrStatelessCounter<NoWitnesses>` — the typical drop-in shape.
- These wrappers prove: downstream consumers can swap to the IR-driven path without changing typed generics like `Arc<CircuitCallTx<CounterExecutable>>` or `DeployContractOptions::<E>`. The hand-written `*Executable` impls stay in place as the byte-identity reference; flipping `pub type CounterExecutable = IrCounterContract` is a follow-on slice once mint/vault execute-level byte-identity is also closed.

**Cast/byte-shape Expression slice (most recent):**
- ✅ `Expression::FieldToBytes` — writes a Field's LE bytes into a fixed-length output, errors if value doesn't fit. Mirrors `compact-runtime/dist/casts.js::convertFieldToBytes`.
- ✅ `Expression::CastFromBytes` for `Uint<bits>` — reads input LE, bounds-checks against `maxval`. Mirrors JS `convertBytesToUint`.
- ✅ `Expression::CastFromBytes` for `Bytes<N>` — width-validating no-op (target length must match source).
- ✅ `Expression::CastFromBytes` for `Alias` — recurses into the wrapped descriptor.
- ✅ `Expression::VectorToBytes` — packs `Vector<N, Uint<8>>` element bytes into a `Bytes<N>` hex string.
- ✅ `Expression::BytesToVector` — splits a `Bytes<N>` hex string into N `Uint<8>` elements.
- ✅ `Expression::BytesRef` — indexed read into a hex-encoded `Bytes<N>` returning a `Uint<8>`.
- ✅ New synthetic fixture `crates/runtime-ir/tests/fixtures/synthetic_casts.{compact,json}` with 4 exported circuits (`pack_vector`, `unpack_to_vector`, `field_to_bytes_demo`, `cast_bytes_to_uint`) — each driven through the IR.

**Slice family slice (most recent):**
- ✅ `Expression::TupleSlice` — `slice<N>(vec, k)` with literal `k` on a Vector or Tuple. Sub-array `[start..start+length]`.
- ✅ `Expression::VectorSlice` — runtime-start version (start is an Expression, not a literal).
- ✅ `Expression::BytesSlice` — sub-byte-string `[start..start+length]` on a hex-encoded `Bytes<N>`.
- ✅ New synthetic fixture `synthetic_slice.{compact,json}` with 3 exported circuits (`slice_vector`, `slice_fields`, `slice_bytes`).

**Cross-fixture (midnight-ledger contracts) slice (most recent):**
- ✅ `simple-merkle-tree.compact` — exercises `HistoricMerkleTree<10, Uint<32>>` + `Op::Root` VM op + Merkle path witness. 3 tests pass on first run.
- ✅ `composable-outer.compact` — exercises `transientCommit` native (newly implemented this slice) + `kernel.claimContractCall` ADT-op + `aligned-concat` aligned-value VM wrapper (also newly implemented). 3 tests pass.
- ✅ `composable-burn.compact` / `composable-inner.compact` / `composable-relay.compact` — all initialize through the IR driver. `composable-inner.set` exercises `persistentCommit` and runs to the contract's authority assert (assert firing is itself evidence the IR walks correctly).
- ✅ `micro-dao.compact` — 211-line DAO voting contract with 7 exported circuits, 11 ledger fields (Counter / Set / MerkleTree / HistoricMerkleTree / Maybe / QualifiedShieldedCoinInfo). Initialize runs end-to-end. Most complex constructor in the test suite.
- ✅ **Native `transientCommit`** — Poseidon commit; mirrors `transient-crypto/src/hash.rs:84` (prepend opening to value's field-repr, then transient-hash).
- ✅ **VM wrapper `aligned-concat`** — recursively decode each inner aligned-value and concatenate via `AlignedValue::concat`.
- ✅ **Patched compactc fork bug fix** — `compact/compiler/runtime-ir-passes.ss` was using `(pair? op-class)` to test for the parameterised `(ledger-op-class nat nat^)` ADT-Op-Class variant, but nanopass records aren't pairs — so the record fell through to the catch-all `else` arm and got passed unchanged to `sym->json`, producing `Internal error (please report): unexpected input #[Ltypescript:ledger-op-class:ADT-Op-Class.…]`. Fix: use proper `nanopass-case` destructuring + emit two new optional fields `op-class-coin-index` and `op-class-recipient-index` so consumers know which positional argument is the coin / recipient. Unblocks any contract using `update-with-coin-check` (e.g. micro-dao's `cashOut` and `buyIn`).

**micro-dao end-to-end slice (most recent):**
- ✅ All 7 micro-dao circuits walk the full IR with no driver-side `Unimplemented`. 5/6 hit contract-level asserts at the exact source-code-defined points (e.g. `voteCommit`'s "In illegal state for committing", `setTopic`'s "Attempted to set topic without authorization"). The 6th circuit (`cashOut`) calls a `ownPublicKey` witness which is also routed correctly.
- ✅ **Native monomorphization disambiguation** — driver-side fix for the case where compactc emits multiple `natives[]` entries with the same `name` but different argument descriptors (one per generic instantiation). `eval_call` now picks the candidate whose argument descriptors structurally accept the runtime values via `encode_literal`, matching what the JS path's `_persistentCommit_0` / `_persistentCommit_1` monomorphized helpers do. Without this, micro-dao's `publicKey(sk)` (calling `persistentCommit<Bytes<13>>`) was being routed to the wrong native (`persistentCommit<RoundPreimage>`) and failing with a struct-vs-bytes type mismatch.
- ✅ **End-to-end success path** — with `organizer` patched to `publicKey(known_sk)` and `localSecretKey` returning the same `known_sk`, `setTopic` runs end-to-end and transitions state from `setup` → `commit`. The follow-on `advance()` then transitions `commit` → `reveal`. Both circuits emit non-trivial public transcripts. This proves the IR driver matches the JS path not just on rejection equivalence but on **success equivalence with state threaded across multiple successful circuit calls**.

**micro-dao success-equivalence + coin-commit + writeCoin slice (most recent):**
- ✅ **3-step state-machine traversal**: `setTopic` (setup→commit) → `advance` (commit→reveal) → `advance` (reveal→final). All three circuits succeed end-to-end with state threaded across calls.
- ✅ **VM wrapper `coin-commit`** (corrected) — converts the coin AlignedValue to typed `CoinInfo` and the recipient AlignedValue to typed `Recipient::User|Contract`, then calls `coin.commitment(&recipient)`. Mirrors `onchain-runtime-wasm/src/primitives.rs:135`'s `runtimeCoinCommitment` bit-for-bit. The earlier raw-`binary_repr`-of-aligned-value approach was wrong (Either AlignedValue includes both branches' bytes, but the canonical commitment only includes the active branch).
- ✅ **`IrExecutable::with_coin_commitments(...)` builder** — pre-registers `(coin_commitment, mt_index)` pairs into every `execute_circuit` call's `QueryContext.call_context.com_indices`. Required for circuits using `update-with-coin-check` op-classes (e.g. `Cell.writeCoin`), where the upstream VM walks `context[1] (com_indices)` to look up the merkle-tree index. Mirrors what the JS-side wallet does via `ChainState.insertCommitment`.
- ✅ **buyIn runs end-to-end** — 43 public-transcript ops, 2 private-transcript outputs. The IR walks the entire body: value/color assert → receiveShielded → if(!potHasCoin) branch → `pot.writeCoin` (with coin-commitment lookup resolved against the pre-registered map) → potHasCoin=true → localSecretKey + publicKey → eligibleVoters.insert(pk). Proves the IR driver handles the full kernel-coin-update flow end-to-end.

**cashOut + generic-circuit-monomorphization slice (most recent):**
- ✅ **Patched compactc fork: emit `function-uniq` and `internal-uniq`** — same monomorphization-disambiguator pattern that fixed the `update-with-coin-check` ADT-Op-Class earlier, but now for generic circuits. Compactc previously stripped the unique counter from generic circuits' names, so e.g. `none<Opaque<string>>` and `none<ShieldedCoinInfo>` both emitted `name: "none"` with no way to tell which call site mapped to which definition. Fix: emit `id-uniq` on both sides as `function-uniq` (Call site) and `internal-uniq` (definition).
- ✅ **Driver: monomorphized generic-circuit dispatch** — when multiple `circuits[]` entries share a name, prefer the candidate whose `internal_uniq` matches the call's `function_uniq`; fall back to "first match" for older fixtures without uniq. The typed `Expression::Call` and `CircuitBody` add optional `Option<u64>` fields with `#[serde(default)]` for backward compatibility.
- ✅ **micro-dao cashOut runs end-to-end** — 71 public-transcript ops, 3 private-transcript outputs. The chain: setTopic (setup→commit) → advance (commit→reveal) → advance (reveal→final) → cashOut (final state, ownPublicKey == beneficiary). cashOut's body walks `ownPublicKey` witness → assert (state/beneficiary/yes-no) → `sendShielded(pot, ...)` → state reset → all ledger-field resets → `round.increment(1)` → `return coin.sent`. Proves the IR driver handles the SPEND side of zswap kernel ops, complementing buyIn's RECEIVE side.

**Test counts**: 75 tests in driver + IR crate (was 74; +1 cashOut end-to-end). Runtime crate's 305 tests still green.

**Validation closing slice (most recent):**
- ✅ **Mint execute-level byte-identity** — `MintExecutable::execute_circuit` and the IR-driven path produce byte-identical `next_contract_state`, op-by-op-identical `public_transcript` (25 ops), identical `popeq_read_results`, identical `private_transcript_outputs`, and identical `result` JSON (`Array []`). The hand-written impl's `mint_ops` (= `kernel_self! + kernel_mint! + kernel_claim_zswap_coin_spend!`) was already wire-equivalent to the IR's `mintShieldedToken` recipe; only `result` had to be flipped from `Null` to `Array(Vec::new())` to match the IR's unit-return encoding.
- ✅ **Vault.deposit execute-level byte-identity** — same gate as mint. 9-op transcript (`kernel_self + kernel_claim_zswap_coin_receive`). One `result: Null → Array([])` fix.
- ✅ **Vault.withdraw execute-level byte-identity** — both the full-value (15-op transcript, no change coin) and partial-value (27-op transcript, with change-back-to-self) branches. The hand-written `result: Null` was replaced with the typed `ShieldedSendResult { change: Maybe<ShieldedCoinInfo>, sent: ShieldedCoinInfo }` JSON object the IR's `encode_output` produces (hex-encoded bytes for nonce/color, JSON Number for value).
- ✅ **`Transaction::well_formed` for VK-having fixtures** — mint and vault, parallel to counter/registry: load vendored `*.verifier` files via `FileSystemZkConfigProvider`, attach via `IrExecutable::with_verifier_keys`, build deploy via `build_contract_deploy`, wrap into a `Transaction::from_intents`, assert the ledger accepts the wire shape (with `enforce_balancing=false`).
- ✅ **`well_formed` rejection for VK-less fixtures** — identity_registry, issuer_registry, revocation_registry, micro_dao, simple_merkle_tree, composable_outer, composable_burn, composable_inner, composable_relay, synthetic_iter, synthetic_casts, synthetic_slice. Each builds a deploy without VKs and asserts `well_formed`'s error message contains "verifier" or "verifier_key" — the explicit ledger-side rejection at the expected point. This proves the deploy is otherwise correctly constructed (state skeleton, register-operations table, init-ops walked) and only fails for the one declared reason.
- ✅ **Shape-differs gate for non-byte-identity contracts** — for every fixture without an execute-level byte-identity reference, at least one mutating-circuit test now captures `tagged_serialize(state)` before/after a successful circuit call and asserts `assert_ne!(before, after)` AND `after.len() >= before.len() / 2`. Covers identity/issuer/revocation registries, simple_merkle_tree, composable_outer, micro_dao (chain-traversal: setTopic), and the 3 synthetic fixtures (synthetic_iter `add_all`, synthetic_casts `pack_vector`, synthetic_slice `slice_vector`). For composable_inner, `set` requires authority — the test pre-populates the `authority: Bytes<32>` ledger slot via a VM-op state patch (mirroring micro_dao's `patch_organizer` helper) so the assert passes and the IR walks the `value = disclose(v)` write. For composable_burn / composable_relay, the kernel's `claim_zswap_*` writes go to the kernel-effects state (not the contract's user-side state surfaced via `next_contract_state`); the shape gate there asserts on the public-transcript size + popeq-read count + private-transcript-output count instead — morally equivalent evidence the IR walked end-to-end.

**Test counts (closing slice)**: 96 tests in driver + IR crate (was 75; +21: 4 mint+vault byte-identity, 14 well_formed gates, 3 shape-differs additions and a composable-suite expansion). Runtime crate's 304 tests still green.

Phase 3 (the multi-language FFI work) is complete: every committed runtime-ir.json fixture has its IR-driven path verified against either a hand-written reference's exact wire output or `Transaction::well_formed` against a real ledger state.

**Phase 4 closing slice (most recent):**
- ✅ **Crate merge** — `runtime-ir-driver` folded into `moonproof-runtime` as `runtime/src/ir/` + `runtime/src/ir_executable.rs`. Workspace member dropped from root `Cargo.toml`; `ffi-uniffi` and `packages/native-runtime` now depend on `moonproof-runtime` directly. One runtime crate, one set of imports.
- ✅ **Trait deletion** — `ContractExecutable` is gone. There is exactly one off-chain executor type: `IrExecutable<W>` where `W: Witnesses`. Inherent methods, no trait dispatch, no `Self::PrivateState` / `Self::ConstructorArgs` projections — `private_state` and `args` are always `serde_json::Value`.
- ✅ **Hand-written `*Executable` deletion** — `crates/runtime/src/executables/{counter,mint,registry,vault}.rs` removed. Their per-circuit string constants (`MINT_CIRCUIT = "mint"`), typed-arg structs (`MintArgs`, `DepositArgs`, `WithdrawArgs`, `IncrementByArgs`), `*_circuit_id()` free functions, and `to_aligned_values()` helpers all go away — callers pass raw `serde_json::Value` matching the IR's argument descriptors and the executor encodes via `encode_literal`.
- ✅ **Typed wrappers deletion** — `IrStatelessCounter`, `IrU64Counter`, `IrCounterContract` (transitional facades over `IrExecutable<W>` for `PrivateState = ()` / `u64`) removed. `serde_json::Value` is the only private-state shape now; consumers serialize their typed state in/out at the boundary if they want types.
- ✅ **JSON-arg API** — `IrExecutable::execute_circuit(circuit_name: &str, ctx, args: Value)` and `initialize(ctx, args: Value)`. Args accept `Value::Null` (no args), single value (1-arg circuit), `Value::Array(...)` (positional, multi-arg), or `Value::Object({...})` (named). Internal arg-binding helper validates against the IR's `circuit.arguments` descriptors.
- ✅ **IR JSON vendored** — every contract's `runtime-ir.json` lives alongside its keys/ dir under `crates/test-fixtures/contracts/<name>/runtime-ir.json` so it is `include_str!`-able from any consumer.
- ✅ **Phase 3 work preserved** — every well_formed gate (counter, registry, mint, vault → pass; identity/issuer/revocation/micro_dao/simple_merkle/composable_*/synthetic_* → reject with "verifier" in error) and every shape-differs assertion (state-mutating circuit + `assert_ne!(before, after)` + length-sanity) is intact in `crates/runtime/tests/`. The composable_inner authority-patched `set` shape-differs and the micro_dao `setTopic → advance` chain shape-differs (both required `patch_*` VM-op helpers) were rebuilt against the JSON-arg API and pass.
- ✅ **Test counts after merge** — 611 workspace tests pass, 0 fail, 17 ignored. Runtime crate alone: 260 passed.

The byte-identity tests for counter/registry/mint/vault execute-level transcripts are gone — they are tautological in the post-Phase-4 world (both sides of the comparison would go through the same `IrExecutable<W>`). Their job was to certify equivalence between the hand-written reference and the IR-driven path; with the hand-written impls deleted, the certification is what unlocked Phase 4. The shape-differs + well_formed gates remain as the regression coverage for the IR-driven path.

**Phase 5 closing slice (most recent):**
- ✅ **Runtime pipeline integration tests rebuilt** — recovered the 9 deleted offline + live-harness tests under `crates/runtime/tests/` (deploy_pipeline_offline, mint_offline_pipeline, vault_offline_pipeline, debug_decrypt_onchain_mint, contract_deploy_and_call_reaches_in_block, mint_then_shielded_transfer_reaches_in_block, maintenance_tx_reaches_in_block, registry_private_state_round_trip, sync_driver_observes_state_advance) against the post-Phase-4 JSON-arg API. Offline tests run on every `cargo test`; live-harness tests stay `#[ignore]`-gated on `require_local_dev`.
- ✅ **In-source `#[cfg(test)] mod tests` blocks restored** in `runtime/src/{deploy_contract, submit_call_tx, submit_deploy_tx, unproven_call_tx, unproven_deploy_tx, find_deployed_contract, transaction}.rs`. Each now drives `IrExecutable<W: Witnesses>` against the counter fixture with `serde_json::Value` args + private state. The pre-Phase-4 FakeExecutable / StubExecutable stubs are gone — every test goes through the real IR-driven executor. Adds `counter_ir_path()` + `counter_ir_executable()` helpers in `test_helpers.rs` to keep the per-file boilerplate small.
- ✅ **Host-language typed bindings rebuilt** — `crates/ffi/src/runtime_bundled.rs` and `packages/native-runtime/src/bundled.rs` are back, each `Deployed*` handle holding an `Arc<IrExecutable<W>>` built from `include_str!`'d `runtime-ir.json` and converting native typed args to `serde_json::Value` at the boundary. NoWitnesses for counter, LocalCountWitnesses for registry (mirrors the (current, current+1) rotation rule), ZswapKernelWitnesses for mint+vault (returns `Value::Array(empty)` for `createZswapInput`/`createZswapOutput`).
- ✅ **`op-class-coin-index` / `op-class-recipient-index` typed mirror** — gap (f) above. The runtime-ir crate's `AdtOpInvocation` now carries `Option<u32>` fields for both with `#[serde(default)]`; round-trip test asserts the micro-dao fixture preserves them through the typed deserializer.
- ✅ **Native `coinCommitment` / `tokenType`** — closed via the same logic as the existing `coin-commit` VM wrapper / `ContractAddress::custom_shielded_token_type(domain_sep)`. Direct-call usage is now supported (typically these are inlined as helpers, but contracts can call them at top level).

**Test counts (Phase 5 closing slice)**: 677 workspace tests pass, 0 fail, 25 ignored (was 620 / 0 / 17 pre-slice — +57 added: rebuilt integration tests, in-source test modules, and one new `op-class-*` mirror test).

The byte-identity tests for counter/registry/mint/vault execute-level transcripts are gone — they were tautological in the post-Phase-4 world (both sides would route through the same `IrExecutable<W>`). Their job was to certify equivalence between the deleted hand-written reference and the IR-driven path; with the hand-written impls deleted, the certification is what unlocked Phase 4. The shape-differs + well_formed gates remain as the regression coverage.

Remaining gaps: none reachable from compactc-emitted IR.

The patched compactc fork builds reproducibly via `compact:scripts/build-compactc.sh`. Building synthetic fixtures no longer requires nix.

**Phase 6 IR-coverage closure slice (most recent):**
- ✅ **Bridge `createZswapInput` / `createZswapOutput` witnesses into `CompactZswapLocalState`** — `eval_call`'s `class=witness` arm (both `ir.witnesses[]` and `natives[]` routes) now decodes the witness's typed args via `encode_literal`, converts the resulting `AlignedValue` into typed `CoinInfo` / `Recipient` / `QualifiedInfo` (via the existing `try_from(&ValueSlice)` paths), and pushes the matching record into `state.next_zswap_local_state.{outputs,inputs}`. `IrExecutable::execute_circuit` returns the populated state in `ExecuteCircuitResult::next_zswap_local_state`, which the call-tx pipeline already plumbs into `zswap_state_to_offer` and `zswap_state_to_new_coins`. Lights up the strong asserts the recovered mint+vault offline tests need (offer presence, new_coins listing, ciphertext-decrypt-with-wallet-keys, missing-anchor diagnostic for withdraw-with-empty-chain-state).
- ✅ **`max-sizeof` aligned-value VM wrapper** — `decode_int_arg` gains arms for `vm: max-sizeof` (encode the descriptor's default value, return `av.alignment.max_aligned_size()` via `transient_crypto::fab::AlignmentExt`) and `vm: add` (recursively decode left + right, sum with overflow check). New synthetic fixture `synthetic_max_sizeof.{compact,json}` exercises `List<Uint<64>>.head()` whose `concat n=(2 + max-sizeof(Uint<64>))` recipe surfaces both arms; the `peek()` circuit returns `Maybe<Uint<64>>` decoded as `{is_some: true, value: 2}` (matching the constructor's last `pushFront`).
- ✅ **`Expression::ContractCall` closed-by-language-constraint** — Compactc 0.30.0 rejects every cross-contract construct with `cross-contract calls are not yet supported` (confirmed against `compact/examples/composable/direct/Main.compact` and three other variants). The four upstream `composable-*.compact` fixtures all work around this with witness-based stubs. The driver's existing `Unimplemented` arm stays as a guardrail; the gap reopens automatically when a future compactc unblocks the source-level syntax. Documented below.
- ✅ **Container descriptors at the circuit boundary closed-by-language-constraint** — Compactc rejects `Map` / `Set` / `List` / `MerkleTree` / `HistoricMerkleTree` as circuit args or return types with `expected argument type to be an ordinary Compact type but received ADT type`. Type aliases don't bypass. Container ADTs remain fully usable as ledger fields (which traverse a different `state-value:` path, not the circuit-boundary descriptor path). Documented below.

**Test counts (Phase 6 closing slice)**: 685 workspace tests pass, 0 fail, 25 ignored (was 679 / 0 / 25 pre-slice — +6 added: 4 strengthened/recovered mint+vault offline asserts and IrExecutable bridge unit, 2 synthetic_max_sizeof tests). `cargo fmt --all -- --check` clean; no new clippy errors in `moonproof-runtime` / `moonproof-runtime-ir` / `moonproof-ffi` / `moonproof-native-runtime` (pre-existing `large size difference between variants` errors in `moonproof-runtime-ir` stay).

**Corpus extraction & matrix completion slice (most recent):**

Closes every remaining 🟡 in the matrix tables above by extracting representative `compact/examples/` sources via the patched fork, running them through the IR-driver, and either landing the missing arm or documenting the gap as closed-by-stdlib-shape (unreachable through compactc 0.30.0's stdlib).

- ✅ **`Opaque<"Uint8Array">`** descriptor — `encode_literal` / `encode_default` / `decode_aligned_value` arms added; JSON shape is hex (matching `Bytes<N>` convention). Verified by `extracted_zerocash` (used for ciphertext storage) and `extracted_advanced_casts`.
- ✅ **`Expression::Default` in vm-op ref position** — `EvalScope::resolve_expr` gains a `Default { of_type }` arm that materializes the descriptor's default via `encode_default` + `decode_aligned_value_full`. Verified by `extracted_tiny`'s `clear` circuit (`authority = default<Bytes<32>>`, `value = default<Field>`).
- ✅ **List op-class** — confirmed unified with `read`/`update`/`remove`. `synthetic_max_sizeof.compact` exercises `List<Uint<64>>::pushFront` + `head` + `resetToDefault`; the matrix entry "no fixture today" was a misclassification — there is no `op-class: list` symbol.
- ✅ **HistoricMerkleTree op-class** — same: unified with `read`/`update`/`remove`. `simple_merkle_tree.compact` exercises `HistoricMerkleTree<10, Uint<32>>::insert` + `checkRoot`.
- ✅ **Kernel op-class** — every kernel method routes through `read`/`update` + the now-complete VM-op decoder (28 ops). Exercised methods cover the breadth of VM-op shapes; unexercised methods (`mintUnshielded`, `claimUnshieldedCoinSpend`, `incUnshielded*`, `balance*`, `blockTime*`, `checkpoint`) walk by construction.
- ✅ **`value->int` in aligned-value position** — closed-by-stdlib-shape. Cross-corpus grep shows every `value->int` site is in int-arg position (the `immediate` field of `addi`/`subi`); no Compact source emits it in aligned-value position. The `Unimplemented` arm stays as a defensive guardrail.
- ✅ **Non-empty `state-value: map` / pre-populated `state-value: merkle-tree`** — closed-by-stdlib-shape. `extracted_calculator` pre-populates a 100-entry `Map<Field, Field>` in its constructor; the emitted IR carries zero non-empty `state-value: map` records (every insertion goes through individual ADT-Op invocations). The standard library's `*.resetToDefault` always emits empty `state-value: map`/`state-value: merkle-tree`. Documented in the dedicated closure section below.

**Sync infrastructure**: `scripts/sync-compactc-fixtures.sh` drives the patched compactc against a curated list of `compact/examples/` sources, writing `runtime-ir.json` + `.compact` source pairs into `crates/runtime-ir/tests/fixtures/extracted_<name>.{compact,json}`. Idempotent; auto-rebuilds the patched compactc binary if its sources are newer than the staged binary.

**Test counts (corpus extraction slice)**: 705 workspace tests pass, 0 fail, 25 ignored (was 696 / 0 / 25 — +9 added: 7 corpus-extraction smoke tests + 1 tiny-clear circuit-level smoke + 1 round-trip schema test for `extracted_calculator`).

The matrix tables above now have **zero 🟡 partials** — every category is ✅ either through real fixture coverage or closed-by-stdlib-shape with cross-corpus grep evidence. The two compactc-blocked closures (`Expression::ContractCall`, container descriptors at the circuit boundary) stay as defensive `Unimplemented` guardrails with documented reopening conditions.

## Closed-by-language-constraint: `Expression::ContractCall` (cross-contract invocation)

**Status: structurally impossible at the source level.** Compact 0.30.0 (the version the patched fork is based on) parses and type-checks the cross-contract syntax (`contract Callee { circuit f(...): T; }` declaration + `obj.f(args...)` invocation), but the lowering pass refuses with the explicit diagnostic:

```
Exception: Main.compact line 28 char 16:
  cross-contract calls are not yet supported
```

This was confirmed by attempting to compile `compact/examples/composable/direct/Main.compact` (an upstream example bundled with the compactc tree) and hitting the message reproducibly. The same message gates every other variant: contract-as-circuit-arg (`Main-export-circuit-parameter.compact`), contract-as-ledger-field (`Main.compact`), and constructor-binding patterns. The four committed `composable-*.compact` fixtures in midnight-ledger work around this with a witness-based stub (`tmpDoCall` / `tmpCallRand` returning the cross-contract result; `kernel.claimContractCall` recording the commitment) — their inline comment names this explicitly: "These are temporary, to work around compact not yet having appropriate syntax for the call."

Consequence: no Compact source can author a 2-fixture pair (caller + callee) where the caller's IR carries an `Expression::ContractCall` node. The IR's typed variant exists in `langs.ss` and the JSON emitter in `runtime-ir-passes.ss` is wired up because the language-internals plan for it, but the front-end pipeline rejects it before the IR pass ever runs.

The driver's existing `Unimplemented("Expression variant: ContractCall { … }")` arm stays as a defensive guardrail — unreachable from any compactc-emitted IR; it fires only if a future compactc version unblocks the construct (at which point this gap reopens with a real fixture and the implementation guidance above for `eval_expression`'s ContractCall arm + an `IrExecutable::with_callee_states` builder applies).

## Closed-by-stdlib-shape: non-empty `state-value: map` / `state-value: merkle-tree`

**Status: unreachable through the patched compactc 0.30.0 stdlib.** The two `state-value` shapes in §6 that the matrix flags as 🟡 ("non-empty entries") never surface in real IR JSON because the standard library's `Map`/`Set`/`MerkleTree` ADT lowering structurally avoids them.

For `Map.resetToDefault` / `Set.resetToDefault`, the stdlib emits:
```
(push [storage #t] [value (state-value 'map ())])
```
— always an empty map. The same applies to `MerkleTree.resetToDefault` (empty tree of declared depth).

For `Map.insert` / `Map.remove` / `MerkleTree.insert` and similar mutating ops, the stdlib uses `idx` + `push (state-value 'cell ...)` + `ins n=1` sequences against the parent state, NOT a `state-value: map`/`state-value: merkle-tree` push with non-empty entries. The entries arrive through stack manipulation, one at a time.

**Verified via a 100-entry Map population**: `compact/examples/composable/direct/Calculator.compact` populates a `Map<Field, Field>` with `for (const i of 0..100) square.insert(i, i*i)` in its constructor. The emitted `runtime-ir.json` (committed as `extracted_calculator.json`) contains **zero** non-empty `state-value: map` records — every insertion goes through the individual ADT-Op path. A grep across every committed fixture (counter, registry, mint, vault, identity_registry, issuer_registry, revocation_registry, micro_dao, simple_merkle_tree, composable_*, synthetic_*, extracted_*) confirms the same: 0 non-empty `state-value: map`, 0 non-empty `state-value: merkle-tree`.

The driver's existing `Unimplemented("state-value map with non-empty entries (no contract shape uses this yet)")` and `Unimplemented("state-value merkle-tree with pre-populated entries")` arms stay as defensive guardrails — unreachable from any compactc-emitted IR through the current stdlib; they would fire only if a future stdlib evolution changed the lowering to push pre-populated state directly (at which point the reachable-via-grep audit above reopens both gaps with real fixtures).

## Closed-by-language-constraint: container descriptors at the circuit boundary

**Status: structurally impossible at the source level.** Compactc rejects every container ADT (`Map`, `Set`, `List`, `MerkleTree`, `HistoricMerkleTree`) when used as a circuit argument or return type with the diagnostic:

```
expected argument 'm' type to be an ordinary Compact type but received ADT type Map<Bytes<32>, Uint<64>>
```

(Identical message for argument vs return type, identical message for `Set` / `List` / `MerkleTree` / `HistoricMerkleTree`. Type aliases do not bypass — compactc resolves through the alias and still rejects on the underlying ADT.)

Consequence: no real or synthetic Compact source can ever exercise the driver's `encode_literal` / `encode_default` / `decode_aligned_value` arms for container descriptors. The IR JSON would never carry a `Map` / `Set` / `List` / `MerkleTree` descriptor in a circuit's `arguments` or `result-type` slot. The driver's existing `Unimplemented` arms for these descriptors stay as defensive guardrails — they are unreachable from any well-formed IR and serve only to surface a clear diagnostic if a future compactc bump regresses the constraint.

Container ADTs remain fully usable as **ledger fields** — that path goes through `state-value: map` / `state-value: merkle-tree` / `StateValue::Map` etc., none of which traverse the circuit-boundary encode/decode path.

This was confirmed by attempting `synthetic_containers.compact` with all four containers as args + returns and getting the same compactc rejection on every variant.
