# Handover — remaining catch-up with the Midnight ecosystem

**Written**: 2026-08-16. Everything upstream shipped that moonproof does
not have yet, after the 2026-08-16 sweep. Ordered by what blocks what.

The two workstreams with their own docs are
[`compact-0.33-catchup.md`](compact-0.33-catchup.md) and
[`ledger-dual-single-binary.md`](ledger-dual-single-binary.md). This file
is everything else.

## Already done in the 2026-08-16 session — do not redo

| | |
|---|---|
| ledger crates | crates.io `=8.1.1` (ledger 8) + git tag `crate-ledger-9.1.0.0-rc.4` (ledger 9), both in one graph |
| midnight-node image | 1.0.0 → **1.0.1** |
| indexer-standalone image | 4.2.1 → **4.4.0-rc.2** (one image serves both ledger generations — it indexes the 8→9 crossing) |
| indexer GraphQL schema | v4.2.1 → **v4.4.0-rc.2** (1439 → 2531 lines). What an earlier note called the 4.3.5 schema was always this one: re-vendoring from 4.4.0-rc.2 is byte-identical. The 4.3.x line carries only 68 of its 104 definitions |
| `@midnight-ntwrk/ledger-v8` (npm) | 8.0.3 → **8.1.1** |
| ZK stack | zk-stdlib 1.3, proofs 0.7.3, curves 0.2.1, circuits 6.3 |
| `dustGenerations` subscription | rewritten for the 4.3.3 snapshot-at-block-hash API + `DustGenerationDtimeUpdateItem` |
| `dustNullifierTransactions` | field rename to `*LeBytes` |
| `BridgeClaimTransaction` | threaded through client → FFI → node bindings |
| indexer start race | node readiness now waits for `chain_getBlockHash(1)`; dependants start only after their deps are ready |
| indexer SPO config | `SPO_NODE__URL` + dummy Blockfrost id (matches upstream local-dev) |
| SDK `proveTx` per-call timeout | fixed — was silently discarded, same bug midnight-js fixed in #1054 |
| SDK options-object factory | `httpClientProofProvider({ url, zkConfigProvider, timeout })` added alongside the positional form |
| compactc | fork rebased to **0.33.122**, released, installed, fixtures regenerated — see [`compact-0.33-catchup.md`](compact-0.33-catchup.md) |
| OpenZeppelin compact-contracts | v0.0.1-alpha.1 → **v0.3.0-alpha.2**, with a refresh script |
| MIP triage | all fourteen read: only **0001** (process), **0002** (done) and **0003** (ECDSA) are Accepted; the other eleven are Draft or Proposed |
| `crates/dapp-bridge` vs `midnight-dapp-connector-api` | compared — the `Method` enum already mirrors `WalletConnectedAPI` exactly, `hintUsage` included. Params/return shapes not yet field-by-field checked |
| repos cloned | the eight from the survey are now under `~/Workspace` |

## Still outstanding

### 1. MIP-0002 contract events — medium, partially unblocked

The schema we already vendor (v4.4.0-rc.2) **carries all eleven event types**;
we query none. `grep -r contractEvents crates/ packages/` returns nothing.

- Query + subscription: `contractEvents(filter, id)` with
  `ContractEventFilter`, cursors, and a `toBlock` terminator.
- Eleven variants: shielded and unshielded spend / receive / mint / burn,
  plus `Paused`, `Unpaused`, `Misc { name, payload }`. The `Unshielded*`
  ones carry `sender` / `recipient` as `AddressOrContract { kind, value }`.
- Upstream also surfaces them on the **local execution** path —
  midnight-js 5.0 adds `CallResultPublic.events`, a single execution-wide
  list in emission order, each tagged with its emitting contract.
- **The indexer half needs nothing from Compact** — build it now.
  Contract-side *emission* needs compactc 0.33.

Upstream reference: `midnight-js/docs/releases/v5.0.0/release-notes.md`
(#988, #1083), and the `ContractEvent` types in
`crates/indexer-client/graphql/schema.graphql`.

### 2. Cross-contract calls — large, blocked on Compact 0.33

Nothing in our runtime: no call tree, no per-contract Zswap state, no key
registry. Needs, from midnight-js 5.0 (#967) and Compact 0.33.119:

- `CircuitContext.zswapLocalStates` — a per-contract-address record so a
  callee can run `receiveShielded` during a call; each contract keeps its
  own `currentIndex` / inputs / outputs, sharing only the submitter's
  coin public key. Recorded on `CallProofData.zswapLocalState`.
- `ZKConfigRegistry` — resolves artifacts across a *set* of compiled
  sources by joining the deployed verifier-key hash against each source's
  local key. No address registration; immune to redeploys and to two
  deployments of the same contract.
- Canonical key grammar `contract:<address>/<circuitId>?vk=<sha-256>`.
- `PublicDataProvider.queryBlock(config?) -> BlockInfo` so state resolves
  as-of a block at assembly time.
- Note `ownPublicKey()` always names the transaction submitter, never the
  calling contract — a callee paying its caller wants the caller's
  `ContractAddress`.

### 3. Wallet dust-registration hardening — medium, independent

Our `allow_fee_payment` is computed from unregistered generated dust with
**no build-time fee estimate** (`crates/wallet/src/dust/transacting.rs`
around the `sum_unregistered_generated_dust` call, and
`crates/wallet/src/facade/registration.rs`). That is exactly the shape
upstream fixed in wallet-sdk facade **4.1.0**, where the value could land
below the registration's own fee and the chain rejected it with
`BalanceCheckOverspend` (node error 138).

Missing, from facade 4.0.1 + 4.1.0:

- Estimate the fee at build time, revert the booking, throw *before*
  submission.
- `waitForGeneratedDust(utxos, requiredAmount, opts?)` and
  `estimateRegistration` so callers can defer registration until enough
  dust accrues.
- Book NIGHT UTXOs available → pending at build time, so a concurrent
  build fails fast with `SpendUtxoError` instead of at submission.
- `rotateUtxos`, `splitNightUtxosForDustRegistration`,
  `attachDustRegistration`.

**Status: probably fixed by the indexer bump, not yet proven.**

`shielded_transfer_reaches_in_block` used to pass standalone (~42 s) and
fail when run immediately after the other live suites, rejected with
`custom error: 170` — `MalformedError::InvalidDustSpendProof`, not the
`BalanceCheckOverspend` (138) this item was written against. A balance
shortfall is fee arithmetic; an invalid dust *spend proof* means the
proof is bound to dust state that moved underneath it between build and
validation.

On indexer 4.4.0-rc.2 it passes inside the full back-to-back sweep — the
exact condition that reproduced it twice before. That is evidence, not
proof: the failure was always intermittent, so one green sweep is
consistent with a fix rather than demonstrating one. Run the sweep a few
more times before closing this.

Correction to an earlier reading of the same failure: it was **not**
caused by us pinning an indexer that predated the dust `tblock` fix. The
indexer CHANGELOG puts that fix in **4.3.4 / 4.3.5**, and 4.3.5 is what
we pinned — 4.3.7 merely backports it onto a clean v8 base. If 4.4.0 did
fix this, the credit belongs to something else it carries, most likely
#1346 (dispatch runtime API and storage calls by state runtime version
at upgrade enactment blocks) or #1378 (`ledger-db get_root_count`).

Reproduce by running the whole `-- --ignored` sweep, never the suite
alone.

### 4. ZK artifact integrity verification — small, independent

midnight-js 5.0 (#1015) made both ZK config providers verify every
artifact against compactc's `contract-manifest.json`, **fail-closed by
default** (`verify: 'require'`, opt down to `'warn'` / `'off'`), with an
optional pinned `expectedManifestHash` (SHA-256 of the manifest bytes) to
defend against a coordinated swap of artifacts *and* their co-located
manifest. Errors surface as `ZkArtifactIntegrityError`.

Ours load artifacts unverified:
`crates/runtime/src/providers/{fs_zk_config,zk_config}.rs`, and the SDK's
zk-config path.

### 5. Smaller parity items

- **Deflate subscriptions** — the indexer offers a
  `graphql-transport-ws+deflate` subprotocol we do not negotiate.
  Upstream inflates with `DecompressionStream` and caps inflated payloads
  at 16 MiB against compression bombs (#977).
- **Structured `SigningKey`** — ledger 9 makes signing keys / signatures
  / verifying keys enums over schnorr | ECDSA. The facade already models
  this (`moonproof_ledger::signatures`), but nothing in moonproof can
  yet *use* an ECDSA maintenance authority end to end. Upstream also hit
  a real bug worth checking against our code: the runtime wrote
  `KEYS_SIGNINGKIND` where the reader expected `KEYS_SIGNING_KIND`, so
  `signingKind` silently fell back to schnorr and later ECDSA-signed
  updates were rejected as `Malformed(InvalidCommitteeSignature)` (#999).
- **Async signers** — wallet-sdk 5.0.0-beta.2 made every signing entry
  point take `(data) => Promise<Signature>` so MPC coordinators and
  HSM/PKCS#11 devices plug into the normal path. Introduces a
  `SigningService` alongside proving and submission; pure transforms stay
  in `TransactionOps` (`collectSignableData`, `attachSignatures`).
- **OpenZeppelin compact-contracts** — vendored copy is v0.0.1-alpha.1,
  upstream is v0.3.0-alpha.2. See the Compact handover.

## Ecosystem shape, for orientation

Two release trains. Ledger 8 is what **mainnet, preview and preprod all
run** (docs.midnight.network, checked 2026-08-16) and what docker
`latest` points at for both proof-server (8.1.0) and indexer (4.3.5).
Ledger 9 is release-candidate everywhere — `midnight-ledger-v9` is not on
crates.io at all, npm `@midnightntwrk/ledger-v9` latest is `0.1.0-rc.1`,
node is `2.1.0-beta.1`, proof-server `9.0.0-rc.7`. No hardfork announced.

npm packages now dual-publish under **`@midnightntwrk`** (no hyphen) as
well as the old `@midnight-ntwrk`. midnight-js 5.0-beta and wallet-sdk
5.0-beta have moved to the new scope and to ledger 9; `midnight-js-*` and
`compact-runtime` are not yet in the new scope.

`compact` moved org to **LFDT-Minokawa** (Linux Foundation Decentralized
Trust). Ledger 7 was decommissioned upstream on 2026-08-16 — it never
produced a mainnet transaction.

## Local checkouts

All thirteen Midnight repos under `~/Workspace` were fetched and
fast-forwarded on 2026-08-16: `compact`, `compact-contracts`,
`create-mn-app`, `example-bboard`, `example-counter`, `lace`,
`midnight-indexer`, `midnight-js`, `midnight-ledger`, `midnight-local-dev`,
`midnight-node`, `midnight-wallet`, plus the personal `midnight-explorer`.
`~/Workspace/compact` `main` is the runtime-ir fork (19 ahead, 193 behind
`upstream/main`).
