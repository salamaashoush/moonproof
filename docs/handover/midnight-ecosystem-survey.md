# Handover — finishing the Midnight ecosystem catch-up

**Written**: 2026-08-16, from a live survey of the GitHub orgs and the
npm registry rather than from what happens to be cloned under
`~/Workspace`. Read [`RULES.md`](../RULES.md) first.

The earlier [`midnight-ecosystem-backlog.md`](midnight-ecosystem-backlog.md)
covered what upstream had shipped *in the repos we already track*. This
document covers the rest: the repos nobody has looked at, the
proposal pipeline, and where wallet-sdk / midnight-js actually stand.

## How to re-run this survey

Everything below is reproducible; do this first rather than trusting the
numbers, which age fast:

```bash
gh api 'orgs/midnightntwrk/repos?per_page=100&sort=pushed' \
  --jq '.[] | "\(.name)\t\(.pushed_at[0:10])"'
gh api 'repos/midnightntwrk/<repo>/releases?per_page=3' --jq '[.[].tag_name]'
curl -s https://registry.npmjs.org/<pkg> | jq '."dist-tags"'
```

## Ecosystem state, measured 2026-08-16

| repo | latest release | cloned locally? |
|---|---|---|
| `midnight-js` | `v5.0.0-beta.6` | yes, current |
| `midnight-wallet` (wallet-sdk) | `wallet-sdk@2.0.0-beta.2` | yes, current |
| `midnight-ledger` | `crate-ledger-9.1.0.0-rc.4` | yes |
| `midnight-node` | `node-2.0.0-rc.4`, image `2.1.0-…` | yes |
| `midnight-indexer` | 4.4.0-rc.2 | yes |
| `LFDT-Minokawa/compact` | `compactc-v0.33.0-rc.2` | yes (fork, rebased; our release `compactc-v0.33.122-runtime-ir.1`) |
| `midnight-dapp-connector-api` | `v4.1.0-beta.1` | yes (2026-08-16) |
| `midnight-sdk` | `compact-js-v2.5.5-rc.7` | yes (2026-08-16) |
| `compact-js` | no releases | yes (2026-08-16) |
| `midnight-improvement-proposals` | no releases (14 MIPs) | yes (2026-08-16) |
| `midnight-passport-sdk` | no releases | yes (2026-08-16) |
| `midnight-zk` | no releases | yes (2026-08-16) |
| `midnight-did` | `v0.5.0` | yes (2026-08-16) |
| `midnight-reserve-contracts` | — | **no** |
| `midnight-architecture`, `midnight-engineering` | docs | **no** |
| `example-battleship`, `example-locker`, `example-kitties`, `example-shielded-chips` | — | **no** |

npm, both scopes (`@midnight-ntwrk` legacy, `@midnightntwrk` new):

| package | dist-tags |
|---|---|
| `@midnight-ntwrk/midnight-js-contracts` | `latest=4.1.1`, `beta=5.0.0-beta.6` |
| `@midnight-ntwrk/compact-runtime` | `latest=0.16.0`, `rc=0.18.0-rc.1` |
| `@midnight-ntwrk/ledger-v8` | `latest=8.1.1` |
| `@midnightntwrk/ledger-v9` | `latest=0.1.0-rc.1`, `rc=1.0.0-rc.4` |
| `@midnightntwrk/wallet-sdk` | `latest=1.2.0`, `beta=2.0.0-beta.2` |
| `@midnight-ntwrk/dapp-connector-api` | `latest=4.0.1`, `beta=4.1.0-beta.1` |

moonproof pins exactly one npm Midnight package —
`@midnight-ntwrk/ledger-v8@8.1.1`, current.

Note `compact-runtime` npm `rc` is **0.18.0-rc.1** while the compact fork
now reports runtime-version **0.18.107** (upstream `main`). The published
runtime lags `main`, same as the node lags the ledger crates. Assume
nothing is in lockstep; check each.

## The MIPs — triaged 2026-08-16, and the surface is small

`midnightntwrk/midnight-improvement-proposals` is cloned, and every
MIP's status field has now been read. **Only three are Accepted:**

| MIP | status | bearing on moonproof |
|---|---|---|
| 0001 mip-process | Accepted | process only |
| 0002 public-contract-log-emission | Accepted | emitting side done in the 0.33 IR; the indexer query side is item 1 of the backlog |
| **0003 ecdsa-support** | **Accepted** | the one Accepted MIP with real work outstanding — the spec behind "structured `SigningKey`" |

The other eleven are Draft or Proposed, so engineering against them is
speculative:

```
Draft:    0004 fungible-token-standard-with-utxo
          0008 caip-2-network-identifiers
Proposed: 0005 offer-files          0010 aura-to-babe-migration
          0006 p2p-atomic-swaps     0011 native-shielded-token
          0007 name-service-registry-and-resolver
          0009 query-contract-state-rpc
          0012 native-asset-custody 0013 account-authorisation
          0014 native-unshielded-token
```

That reorders the ecosystem work considerably: what looked like
fourteen proposals to assess is one (0003) to implement and eleven to
watch. The notes below on which ones touch code we own still hold as
*orientation*, but none of them is a commitment upstream has made.

Ones that plainly touch code moonproof already owns:

- **0003 ECDSA** — the facade already models schnorr|ECDSA signing keys
  (`moonproof_ledger::signatures`) and compactc 0.33 shipped in-circuit
  `secp256k1EcdsaVerify`. Read this before finishing the "structured
  SigningKey" item in the other backlog; it is the spec behind it.
- **0009 query-contract-state RPC** — a node RPC for contract state.
  `crates/node-client` and the indexer public-data provider both fetch
  state today; this may replace or supplement that path.
- **0004 / 0011 / 0014 token standards** — moonproof's wallet models
  shielded + unshielded + dust. These proposals define the token
  semantics those balance against.
- **0013 account authorisation** — bears on the keystore + signing path.
- **0010 Aura→BABE** — would change block production. Our live suites
  assume Aura's fixed 6 s slot (see "Test latency" below).

## midnight-js — where it actually stands

Local checkout is current (`b739c24d`, beta.6). Release notes live in
`docs/releases/v5.0.0/`; earlier lines are `v4.0.2` … `v4.1.1`.

The prior backlog mined the v5.0.0 notes and pulled out contract events
(#988, #1083), cross-contract calls (#967), ZK artifact integrity
(#1015) and deflate subscriptions (#977). **beta.5 and beta.6 landed
after that reading and have not been mined.** Diff them:

```bash
cd ~/Workspace/midnight-js && git log --oneline v5.0.0-beta.4..v5.0.0-beta.6
```

## wallet-sdk — the closest analogue to our biggest crate

`~/Workspace/midnight-wallet` is current (2026-08-16). It is a monorepo
whose package split maps almost one-to-one onto `crates/wallet/src/`:

| wallet-sdk package | moonproof |
|---|---|
| `facade` (v4.1.0) | `crates/wallet/src/facade/` |
| `hd` | `hd.rs` |
| `abstractions` | `abstractions.rs` |
| `runtime` | `runtime/` |
| `shielded-wallet` / `unshielded-wallet` / `dust-wallet` | `dust/`, shielded + unshielded modules |
| `indexer-client` / `node-client` / `prover-client` | `crates/indexer-client`, `crates/node-client`, `crates/prover` |
| `address-format` | `address.rs` |
| `capabilities`, `utilities`, `testkit`, `spec-reference` | — |

Two packages have **no moonproof counterpart** and are worth reading
before more wallet work: `spec-reference` (the normative behaviour spec —
likely the best single source for porting correctness) and
`wallet-sdk-testkit` (their test harness; may cover cases our suites
miss).

The outstanding wallet item from the other backlog — dust-registration
hardening, build-time fee estimation, `waitForGeneratedDust`,
`SpendUtxoError` booking — is specified against facade 4.0.1/4.1.0, and
the local checkout is at facade 4.1.0. The source to port against is
already on disk.

This is not hypothetical, and the later measurement is worse than the
first. An early run on 2026-08-16 reproduced
`Malformed(BalanceCheckOverspend)` (node error 138) in
`shielded_submission_integration` under back-to-back load. The full
sweep later the same day reproduced it again as **node error 170,
`MalformedError::InvalidDustSpendProof`** — the suite passes standalone
in ~42 s and fails only after the other live suites have run. An
invalid dust *spend proof* is not a fee shortfall: the proof is bound to
dust state that moved between build and validation. Port facade 4.1.0,
but treat snapshot staleness as the primary fault, not the fee
estimate.

## Repos cloned 2026-08-16, and what came of each

```bash
cd ~/Workspace
for r in midnight-improvement-proposals midnight-dapp-connector-api \
         midnight-sdk compact-js midnight-zk midnight-did \
         midnight-passport-sdk midnight-architecture; do
  git clone git@github.com:midnightntwrk/$r.git
done
```

- **midnight-improvement-proposals** — triaged; see above. Three
  Accepted, and only 0003 has outstanding work.
- **midnight-dapp-connector-api** (`v4.1.0-beta.1`) — compared against
  `crates/dapp-bridge`. Its `Method` enum already mirrors
  `WalletConnectedAPI` one-for-one, `hintUsage` included, and the
  doc-comment says so deliberately. What is *not* yet checked is
  whether each method's params and return shapes match field-by-field;
  only the method set was verified.
- **midnight-sdk** / **compact-js** — `compact-js-v2.5.5-rc.7` releases
  come out of `midnight-sdk`, and `compact-js` itself is
  terraform-managed with no releases. Work out which is canonical before
  depending on either. Relevant to `packages/sdk`'s drop-in claim.
- **midnight-zk** — the proving stack under the verifier keys. Worth
  reading if the v6/v7 verifier-key split needs deeper understanding
  than [`compact-0.33-catchup.md`](compact-0.33-catchup.md) gives.
- **midnight-did**, **midnight-passport-sdk** — identity layer; adjacent
  to the OwlID work but not on the critical path.
- **example-battleship / locker / kitties / shielded-chips** — new
  example dApps. Useful as differential-gate corpus for `compact-lift`
  and as scaffolding templates.

## Things this survey turned up that are not in any other doc

1. **The compact fork moved orgs and the installer had not.**
   `midnightntwrk/compact` stops at `compactc-v0.31.1`; everything since
   is `LFDT-Minokawa/compact`. Fixed on 2026-08-16, but check any other
   hard-coded `midnightntwrk/compact` references.
2. **`proof-server:9.0.0-rc.7` does not exist as a multi-arch tag** —
   only `-amd64` / `-arm64`. The harness pin is `9.0.0-rc.6`.
3. **Ledger-9 pin skew.** Every published node builds against
   `crate-ledger-9.1.0.0-rc.3`; moonproof needs rc.4 because ledger
   8.1.1 requires `storage ^2.0.2` and rc.3 ships 2.0.1. Ledger 9 can
   compile and unit-test here but cannot transact against any published
   node. Recorded in the root `Cargo.toml`; do not re-attempt rc.3
   without reading it.
4. **Test latency is structural.** `SLOT_DURATION` is a compile-time
   `const` (6 s) in the node runtime and `sc-consensus-manual-seal` is
   not a dependency, so there is no instant-seal path — local block time
   cannot be lowered without forking the node. Live suites are
   latency-bound, not CPU-bound: measured mid-run, the test process sat
   at ~5 % CPU while the indexer held ~140 %.

## Suggested order

Steps 1 and 3 of the original list are done (repos cloned, MIPs
triaged, `dapp-bridge` method set compared). What is left:

1. **Wallet dust-spend staleness.** The one reproduced live failure —
   node error 170 under back-to-back load. Read
   `wallet-sdk/spec-reference` first; it is the normative behaviour
   spec and has no moonproof counterpart. Then port facade 4.1.0.
2. Mine `midnight-js` beta.4 → beta.6 — still unread.
3. MIP-0003 ECDSA end to end. The facade already models the key enum;
   nothing can yet *use* an ECDSA maintenance authority. Check our
   runtime against upstream's `KEYS_SIGNINGKIND` / `KEYS_SIGNING_KIND`
   bug (#999) while in there.
4. Field-by-field param/return comparison of `crates/dapp-bridge`
   against `midnight-dapp-connector-api` — only the method set has
   been checked.
5. `wallet-sdk-testkit` — their harness may cover cases our suites miss.
