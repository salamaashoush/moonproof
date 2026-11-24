# Handover — one binary, both ledger generations

**Written**: 2026-08-16. **Status**: facade landed, both generations
compile *and* pass identical suites; the single-binary work has not
started.

**Update 2026-11-24**: every network now runs ledger 9 and ledger 9 is
the default build (`ledger8` is the opt-in feature). Ledger 8 is needed
only to read pre-fork history on mainnet and preprod, the way the wallet
SDK's v1 variant does before migrating to v2 at the fork block. Pins,
feature names and the RC-tag traps below are superseded by
[`ledger9-ga-revival.md`](ledger9-ga-revival.md).

Read [`RULES.md`](../RULES.md) first, then the ledger section of
[`CLAUDE.md`](../../CLAUDE.md). The fixture prerequisite is **done** —
[`compact-0.33-catchup.md`](compact-0.33-catchup.md) shipped the v7 key
sets, so ledger-9 contract work is unblocked.

## The requirement

**One binary that talks to ledger 8 and ledger 9. Two builds is not an
acceptable outcome.** This is a hard constraint from the user, not a
preference to be traded away. The current feature-selected design is a
stepping stone, not the destination.

## What already landed

`crates/ledger` (`moonproof-ledger`) is the single seam. Both crate
graphs already resolve and compile in one dependency graph — the two
ledgers are separate packages (`midnight-ledger` / `midnight-ledger-v9`)
and the five crates that went semver-major are declared twice at two
versions. **The binary could already contain both; our code just names
one.**

```
cargo check --workspace --all-targets                              0 errors
cargo check --workspace --all-targets --features moonproof-cli/ledger9   0 errors
cargo xtask check-ledger-boundary                                  clean
```

Ledger 8, live devnet (node 1.0.1 / indexer 4.4.0-rc.2 / proof-server 8.1.0),
all green after the migration:

| suite | result |
|---|---|
| indexer live smoke (11) | pass |
| deploy → call → in-block | pass, 100s |
| incremental deploy | pass, 147s |
| maintenance (3) | pass, 304s |
| mint → shielded transfer | pass, 99s |
| registry private-state round-trip | pass, 142s |
| sync driver observes state advance | pass, 106s |
| schnorr gate deploy + call | pass, 221s |
| genesis submission (2) | pass, 69s |
| unshielded chain integration | pass |
| node-client polkadot smoke | pass |
| shielded submission | pass standalone (46s); **failed once** inside the back-to-back sweep |
| workspace unit tests | 37/37 binaries |

`shielded_submission_integration` is worth watching. It passes on its own
but failed once when run immediately after six other live suites — most
likely contention over the shared genesis wallet's coins and dust rather
than a code fault, since every suite spends from the same funded wallet.
If it reappears, check whether the suite needs its own funded wallet or a
dust-availability wait before submitting.

Ledger 9: **1401 unit tests pass, 0 fail** — the same count as ledger 8.
The 39 failures this document originally recorded were the fixture
`verifier-key[v6]` / `v7` mismatch, and the 0.33 catch-up cleared them.
Clippy is clean on both generations with `--all-targets`.

Ledger 9 has also now been run against a live devnet, and two real
prover bugs were found and fixed there (generation-derived key roots;
v2 circuits must prove through `zkir::LocalProvingProvider`, not the 3.x
preimage). Proving works.

## Why it isn't one binary yet

The facade `cfg`-selects the generation:

```rust
#[cfg(feature = "ledger9")]
mod selected { pub use midnight_ledger_9 as ledger; … }
#[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
mod selected { pub use midnight_ledger_8 as ledger; … }
```

so a build sees one generation's concrete types. Every call site names
`moonproof_ledger::ledger::structure::Transaction` and gets whichever
one the feature picked.

## The design to build: generic over the era

Two routes were considered. **Take the era-generic one.**

### Rejected: `#[path]` double-include

What `midnight-node` does — `midnight-node/ledger/src/lib.rs` includes
the same `versions/` sources twice, once per `mod ledger_8` / `mod
ledger_9`, each binding `*_local` aliases to a different stack, with
per-generation files where they truly differ. Read it; it is the
reference implementation and worth understanding.

It does not transpose cleanly here: node applies it inside **one** crate,
and you cannot `#[path]`-include a whole crate twice. Our era-dependent
code is ~1385 references across five crates, so this route means
reshuffling five crates' file layout — and it breaks the boundary check's
premise.

### Chosen: `trait LedgerEra` with associated types

```rust
// crates/ledger/src/lib.rs
pub trait LedgerEra: 'static {
    type Transaction;
    type Intent;
    type ContractState;
    type SigningKey;
    type Signature;
    type VerifyingKey;
    type MaintenanceVerifyingKey;
    type ProofPreimage;
    type VerifierKey;
    // … ~30 in total; enumerate from the facade's current re-exports
    //   plus the helper fns already there.

    const ERA: LedgerGeneration;

    fn schnorr_signing_key(bytes: &[u8]) -> Result<Self::SigningKey, …>;
    fn maintenance_verifying_key(sk: &Self::SigningKey) -> Self::MaintenanceVerifyingKey;
    fn versioned_verifier_key(vk: Self::VerifierKey) -> …;
    fn contract_operation(vk: Option<Self::VerifierKey>) -> …;
    fn zswap_post_block_update(state: &…, tblock: Timestamp) -> …;
    fn system_distribute_reserve(amount: u128) -> Self::SystemTransaction;
}

pub struct V8;
pub struct V9;
```

The helper functions already on the facade (`signatures::*`,
`contract_operation`, `versioned_verifier_key`,
`zswap_post_block_update`, `system_distribute_reserve`) are **exactly**
the trait's method set — they were written as the per-generation
divergence points, so this is a transcription, not a redesign.

Then `crates/contracts`, `crates/runtime`, `crates/wallet`,
`crates/simulator`, `crates/ffi` become generic over `E: LedgerEra`.
Rust monomorphizes both instantiations into one binary. The CLI picks at
runtime — query the node/indexer for its protocol version, then dispatch
into the `V8` or `V9` instantiation.

Coupling to expect, re-measured 2026-08-16 against the facade as it
now stands (`grep -rho "moonproof_ledger::[a-z_]*" crates/*/src`):

| crate | ledger refs |
|---|---|
| `crates/contracts` | 427 |
| `crates/wallet` | 309 |
| `crates/ffi` | 177 |
| `crates/runtime` | 146 |
| `crates/simulator` | 76 |
| `crates/prover` | 44 |
| `crates/cli` | 20 |
| `crates/console` | 11 |

Everything else is single digits and needs no generic parameter.

Split by module, which is what decides how much actually needs a seam:

| facade module | refs | era-dependent? |
|---|---|---|
| `ledger` | 191 | **yes** |
| `base_crypto` | 190 | no — one shared version |
| `coin_structure` | 183 | **yes** |
| `transient_crypto` | 170 | **yes** |
| `serialize` | 163 | no |
| `storage` | 129 | no |
| `signatures` | 117 | **yes** |
| `onchain_runtime` | 112 | **yes** |
| `zswap` | 73 | **yes** |
| `zkir` | 4 | no |

So ~850 era-dependent references against ~486 that need no seam at all.

One naming note before you start: `LedgerEra` is already taken — it is
the *enum* the facade exports (`V8` / `V9`, with `as_str`). The sketch
above therefore renames that enum to `LedgerGeneration` and gives the
trait the `LedgerEra` name.

Two things make this cheaper than the number suggests:

- **The public surface has zero ledger types.** Verified: no uniffi
  record or napi export names a `midnight_*` type — the boundary is
  bytes / hex / strings throughout. So the FFI and npm surfaces do not
  change shape at all, only internals.
- **46% of ledger references need no seam.** `base_crypto` (365),
  `serialize` (214), `storage` (147) and `zkir` (3) are one shared
  version across both generations. Only `ledger` (245),
  `coin_structure` (222), `transient_crypto` (182), `onchain_runtime`
  (133) and `zswap` (76) are era-dependent.

### Runtime dispatch point

The CLI already resolves a network. Extend that: read the protocol
version off the chain (the indexer reports `protocolVersion` per block;
`crates/harness/src/spec.rs::Ledger` already models the generation for
image pins), pick the instantiation once per session, and thread it. The
generations are never needed *simultaneously* in one operation — a
session targets one network — so a top-level dispatch is enough. Do not
build an enum over every ledger type.

## Traps — all of these bit during the facade work

1. **Every ledger-9 patch entry must point at the SAME tag**
   (`crate-ledger-9.1.0.0-rc.4`). `zkir-v3` and `zswap` reference their
   siblings by `path`, and a path dep inside a git checkout is always
   *that checkout's* copy, so mixing per-crate tags silently forks
   `serialize` and `transient-crypto` into two incompatible instances.
   The one deliberate exception is `midnight-transient-crypto-2` aliased
   to `transient-crypto-2.2.0-rc.1`, because zkir 2.2 needs `^2.2` and
   crates.io stops at 2.1.0; that tag uses version deps, so it forks
   nothing.

2. **ZKIR v3 is ledger-9 only.** No ledger-8 release references it
   (`zkir_v2` only). `moonproof_ledger::HAS_ZKIR_V3` is the signal. A v3
   circuit hitting a ledger-8 prover gets an explanatory error, not
   "unrecognized".

3. **Ledger 9's `Resolver::resolve_key` is an `async fn` in trait**, so
   the ledger's whole proving future is `!Send` and infects `#[napi]`,
   `#[uniffi::export]`, `#[async_trait]` and axum handlers.
   `moonproof_prover::prove_offthread` runs proving on its own thread
   with a current-thread runtime. Applied at all five proving sites; it
   is also the right shape on ledger 8 (proving is CPU-bound, and it
   removed a per-call `BuiltinResolver::new()`). Keep it.

4. **Do not name a `midnight-*` package outside `crates/ledger`.**
   `cargo xtask check-ledger-boundary` fails the build on it, runs in CI
   before the compile step, and has unit tests for the false-positive
   cases (our own `midnight_keys` module, `send_midnight_transaction`,
   the `@midnight-ntwrk` npm scope). When the era trait lands, that
   check stays exactly as valuable.

## Commands

```bash
cargo build --workspace                                    # ledger 8 (default today)
cargo build --workspace --features moonproof-cli/ledger9    # ledger 9
cargo xtask check-ledger-boundary
moonproof dev start                # pins follow the built generation
moonproof dev start --ledger 9     # node 2.1.0-beta.1 / indexer 4.4.0-rc.2 / proof-server 9.0.0-rc.6
```

Live suites need the harness up and `-- --ignored`:

```bash
cargo test -p moonproof-contracts --test contract_deploy_and_call_reaches_in_block -- --ignored --nocapture
cargo test -p moonproof-indexer-client --test integration_smoke -- --ignored
```

`--features moonproof-cli/ledger9` is the single switch because
`moonproof-cli` sits above every crate carrying a generation `cfg`
(`prover`, `wallet`, `contracts`) and cargo unifies features. When the
era trait lands, this whole feature apparatus goes away — that is the
point.

## Not yet verified

A ledger-9 stack **has** now been started and proved against, so this
document's original "never been started" note is retired. What remains
unconfirmed is narrower. The indexer question is settled: both
generations now run 4.4.0-rc.2, which indexes the ledger 8->9 hardfork
crossing and therefore reads either side. Verified against a ledger-8
node — the 11 live indexer smoke tests pass and the full sweep is green.

Ledger 9 still cannot transact against any *published* node — every
published node builds against `crate-ledger-9.1.0.0-rc.3` and we need
rc.4, because ledger 8.1.1 requires `storage ^2.0.2` and rc.3 ships
2.0.1. That is recorded in the root `Cargo.toml`; do not re-attempt rc.3.
