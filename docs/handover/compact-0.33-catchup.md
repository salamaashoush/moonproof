# Handover — catching Compact up to 0.33

**Written**: 2026-08-16. **Status**: done, released, installed. Nothing
left in this workstream.

Read [`RULES.md`](../RULES.md) first.

## What shipped

| | |
|---|---|
| fork branch | `catchup/0.33` — rebased onto upstream `main` (`56c3b77`), runtime-ir re-applied, 22 ahead, pushed to `origin` |
| toolchain | compiler **0.33.122**, language 0.25.107, runtime 0.18.107 |
| release | `compactc-v0.33.122-runtime-ir.1` — three targets, all green |
| `DEFAULT_FORK_VERSION` | **`0.33.122-runtime-ir.1`** |
| `crates/compact-lift` | reads the stock 0.33 emit; differential gate 14/14 |
| fixtures | all 11 recompiled at 0.33.122 with dual key sets |
| OpenZeppelin compact-contracts | v0.0.1-alpha.1 → **v0.3.0-alpha.2** |

Both paths work: the fork emits `runtime-ir.cbor` directly, and the
lifter recovers the same IR from stock compactc's `index.js`.

### Release-tag naming

Tags carry the version the binary self-reports — `compactc --version`
prints `0.33.122`, so the tag is `compactc-v0.33.122-runtime-ir.1`. That
matches the `0.31.101` / `0.31.103` precedent and keeps
`~/.compact/versions/<v>/` agreeing with the binary inside it. Upstream
names its own releases by release line (`compactc-v0.33.0-rc.2`); we do
not.

## Correction to this document's original premise

It claimed "only a 0.33 compactc emits `verifier-key[v7]`". Measured,
that is half the story — the emitting flag matters as much as the
version:

| compiler | zkir mode | key |
|---|---|---|
| 0.32 fork | default | v6 |
| 0.32 fork | `--feature-zkir-v3` | **v6** |
| 0.33 | default | **v6** |
| 0.33 | `--feature-zkir-v3` | **v7** |

Both conditions are required. The consequence is structural: one
compile cannot serve both generations, so every fixture is built
twice — `keys/` + `zkir/` (v6, ledger 8) and `keys-v3/` + `zkir-v3/`
(v7, ledger 9). `FileSystemZkConfigProvider` prefers the `-v3` sibling
when the build proves v3, so a single-generation project needs no extra
layout.

One contract cannot get a v7 set: compactc 0.33's `zkir-v3` panics with
`ZkStdLibArch must enable jubjub` on any contract using the jubjub
natives (reproduced with the **stock** binary, so it is upstream, not
the fork). `schnorr_gate` keeps a v6 set only; `compile-fixtures.sh`
reports that as a visible skip rather than failing.

Pure library modules — the vendored OpenZeppelin ones — have no
provable circuits and so no keys in *either* generation. The script no
longer lists them as v3 skips; only a contract that has a v6 set but no
v7 one is reported.

## The OpenZeppelin bump was not a file swap

`Pausable` and `Initializable` are surface-identical between
v0.0.1-alpha.1 and v0.3.0-alpha.2, and `Utils` only gains
`selfAsRecipient()`. `Ownable` is breaking:

- `Either<ZswapCoinPublicKey, ContractAddress>` → `Either<Bytes<32>, ContractAddress>`
- new `witness wit_OwnableSK(): Bytes<32>`; the owner's identity is
  `persistentHash(secretKey)`, not a coin public key
- new `export ledger _isInitialized: Boolean`

`predicate_registry.compact` uses `initialize` / `transferOwnership` /
`owner` / `assertOnlyOwner`, so all four moved to the new identity
model. It still compiles to 13 circuits, and `wit_OwnableSK` now leads
its witness list. `owner_arg` in
`crates/contracts/tests/incremental_deploy_reaches_in_block.rs` builds
the left branch as bare `Bytes<32>` rather than a `ZswapCoinPublicKey`
struct.

Vendoring now has a refresh script —
[`scripts/sync-openzeppelin-lib.sh`](../../scripts/sync-openzeppelin-lib.sh),
per RULES rule 8. Its absence is why the copy drifted three minor
versions.

### It also exposed a `compact-lift` gap

The new `Utils` circuits use `default<Bytes<32>>`. The fork keeps that
as an `Expression::Default` node carrying its type; stock compactc has
already folded it to a zero-bytes constant by the time it reaches
`index.js`, so the lifter can only ever see the constant. The two
evaluate identically —
`moonproof_runtime::ir::interp::default_value_for_descriptor` gives
`Bytes<N>` exactly `N` zero bytes.

The differential gate folds the fork's side down (`settle_defaults`)
rather than teaching the lifter to guess a `default` back out of a zero
constant, which would relabel genuine all-zero literals. Same reasoning
as the existing `Field` / `JubjubScalar` unification.

The weaker-lens ratchet in the same file used to assert a match *count*
(`matched >= 22`). A count floor has to be lowered every time the corpus
grows, and lowering it is how a real regression slips through, so it is
now an explicit set of expected-mismatch circuit names: a circuit that
starts diverging fails even if the total happens to hold, and one that
starts matching fails until it is removed from the list.

## Breaking changes absorbed

From `~/Workspace/compact` `CHANGELOG.md`:

**Language / type system**
- `JubjubPoint`, `Secp256k1Point`, `JubjubScalar`, `Secp256k1Base`,
  `Secp256k1Scalar` are no longer opaque builtins — they are standard
  library names, imported from `CompactStandardLibrary`, and can no
  longer be exported from a contract's top level.
- `ecMul` now requires a `JubjubScalar` second argument, not `Field`;
  `ecMulGenerator` likewise.
- `Opaque<'Uint8Array'>` equality is length + element-wise, not
  reference equality.
- Generated JS type-checks `Opaque<'string'>` / `Opaque<'Uint8Array'>`
  circuit arguments and witness returns.
- `Uint<0>` is legal; `Uint<0..1>` alignment corrected to `bytes:1`.
- `secp256k1PointX` / `Y` error on the identity point.

**Runtime layout** — split into `compact-types.ts`, `built-ins.ts`,
`utils.ts`.

**New surface** — in-circuit ECDSA (`secp256k1EcdsaVerify`,
`secp256k1EcdsaRecover`), secp256k1 field arithmetic operators, ZKIR 3.1
with secp256r1 and Curve25519. All ZKIR v3 only.

**Cross-contract** — `CircuitContext` gained `zswapLocalStates`, a
per-contract-address record. Not yet consumed by moonproof; see
[`midnight-ecosystem-backlog.md`](midnight-ecosystem-backlog.md).

## Known gaps this surfaced, not yet closed

- **`Secp256k1Point` has no FFI type.** The emitters render the name
  for that descriptor (`descriptor_kt` and friends), but `crates/ffi`
  defines only `JubjubPoint` (`compact_types.rs`). A 0.33 contract using
  secp256k1 points emits host bindings that reference a type the uniffi
  surface does not export. No fixture exercises it yet.
- **`Alias` descriptors have no nominal declaration.** `descriptor_*`
  renders the alias name, but `collect_nominals` recurses *through*
  aliases without emitting one, so the name resolves to nothing. Again
  unexercised by the current fixtures.
