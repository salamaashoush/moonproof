# Handover — ledger 9 GA, compactc 0.36, upstream catch-up

**Written**: 2026-11-24. Read [`RULES.md`](../RULES.md) first.

## Where upstream is

Every public network has run ledger 9 since the November 2026 hard fork:
mainnet on 6 Nov, preview on 7 Nov (relaunched as a new chain, ledger-8
history gone), preprod on 9 Nov (upgraded in place, history kept). Node
2.1.101 (`specVersion` 2001100, `transactionVersion` 4), indexer 4.4.101,
proof-server 9.0.2. Ledger 8 transactions are rejected; node 1.0.400 was
the last 1.0.x release.

The Midnight-hosted indexer and RPC for **mainnet and preprod are
decommissioned** (HTTP 410). Blockfrost serves both, with a
`project_id` on every request:
`https://midnight-{mainnet,preprod}.blockfrost.io/api/v0` for GraphQL,
`rpc.midnight-{mainnet,preprod}.blockfrost.io` for the node. Preview
stays Midnight-hosted. `midnight-local-dev` is archived; the reference
local network now ships with every example in `midnight-examples`.

Every ledger crate is on crates.io. `midnight-zkir-v3` is gone: ZKIR v3
is published as `midnight-zkir` 3.x from its own repository
(`midnightntwrk/midnight-zkir`), and proof-server 9.0.2 links it beside
`midnight-zkir` 2.2. `midnight-storage` went semver-major with ledger 9,
so it is no longer shared between the generations.

compactc is at 0.36.1 (language 0.28.0, runtime 0.21.0), now developed
at `LFDT-Minokawa/compact`. 0.36 removed the ZKIR v2 backend: it emits v3
keys only.

## What changed here

- Ledger 9 is the default build; `--features moonproof-cli/ledger8` is
  the opt-in for the pre-fork generation. Pins match the `ledger-9.1.0.2`
  release and the ledger-8 side of node 2.1.101. The `[patch.crates-io]`
  block, and the machinery that copied it into scaffolded projects, are
  gone.
- Harness: node 2.1.101 / indexer 4.4.101 / proof-server 9.0.2 by
  default; node 1.0.400 / proof-server 8.1.3 for `--ledger 8`.
  `harness/standalone.yml` is vendored from `midnight-examples` by the
  new `scripts/sync-local-dev.sh`. `moonproof dev` now finds the docker
  socket through the active docker CLI context (Colima, Docker Desktop).
- Indexer schema re-vendored at v4.4.101 (additive: `stateAt`,
  `BlockReference`, dust snapshot `protocolVersion`).
- Contract calls are partitioned against the ledger parameters of the
  block they are built against, read in one request with
  `contractZswapState` and `contract { state }` as the schema prescribes.
  Partitioning against the initial parameters made the node reject every
  call with "ran out of gas budget" once fee prices moved. Missing
  parameters now fail the build of the call instead of falling back.
- Verifier-key removal names `ContractOperationVersion::V4` on ledger 9,
  the slot `ContractOperation::new` fills; `V3` is the empty
  zk-stdlib-v1 slot and the removal failed with `VerifierKeyNotFound`.
- `onchain-runtime` now requires canonical values in `Push` and path
  keys (`AlignedValueChecked`); the IR decoder converts at its boundary.
- compactc 0.36: fork rebased (see below), fixtures regenerated,
  `schnorr_gate` finally has a v3 key set (upstream fixed the jubjub
  keygen crash). The lifter reads 0.36's explicit
  `convertNumericToJubjubScalar` cast and `CompactTypeJubjubScalar`
  descriptor, and recognises curve-point defaults; the differential gate
  now compares descriptors exactly. The interpreter reduces `x as
  JubjubScalar` modulo the scalar field, which is 0.36's semantics.
- Codegen: a generic struct used at a second shape inside another struct
  (`Maybe<Either<…>>`, new in 0.36's stdlib) named a type nothing
  declared. The Swift gate's stubs were stale against the bindings; on
  Linux it skipped for lack of `swiftc`.
- macOS fixes: the keychain store feature was never enabled, and the
  shared redb registry keyed paths through `/var` → `/private/var`
  inconsistently.

## The fork

`~/Workspace/compact`, branch `catchup/0.36`: the 14 runtime-ir commits
rebased onto `compactc-v0.36.1`, plus two CI commits (ship `zkir-v3`
only; stamp the release version, since upstream now commits a `-dev`
marker). Built locally with `scripts/build-compactc.sh` (needs
`brew install chezscheme`) and staged at
`~/.compact/versions/0.36.1-runtime-ir.1/`. **Not pushed and not
released.** `DEFAULT_FORK_VERSION` already names
`0.36.1-runtime-ir.1`, so `moonproof toolchain install --source fork`
fails until the release exists.

## Second pass: features and behaviour upstream shipped since

- **Fees against live parameters.** `FacadeState` carries the ledger
  parameters of the block it synced to; every fee estimate and dust
  balance (transfer, swap, registration, `balanceTx`, contract calls)
  reads them through `FeeContext`. The NAPI and FFI facades take
  `ledgerParametersBytes`. Checked-in UniFFI bindings under
  `bindings/` are not regenerated (needs `scripts/generate-ffi-packages.sh`
  on Linux).
- **Registration fee coverage.** A first registration whose generated
  Dust cannot pay its own fee fails with
  `WalletError::InsufficientDustForFee` and a `FeeCoverageEstimate`
  (when it will be covered, or why it never will), as wallet-sdk 5 does.
- **Releasing booked spends.** `FacadeState::revert_transaction` (and
  `revert_serialized_transaction`, exposed to Node and FFI) releases the
  coins, UTxOs and Dust a rejected transaction booked. `wallet-server`
  releases on a rejected `submitTx`; the Flutter bridge now books the
  Dust its dApp `balanceTransaction` spends and the inputs of dApp
  transfers (built from the session's facade, not a fresh sync), and
  releases them on a rejected `submitTransaction`.
- **Dust across the fork.** A fresh ledger-9 dust sync starts at the
  first dust event emitted at or past protocol version 2 000 000
  (`find_dust_timeline_start`, a binary search like wallet-sdk's), so
  mainnet and preprod wallets skip ledger-8 history they cannot read.
- **Contract key locations.** On ledger 9 a call names its proving keys
  `contract:<address>/<circuit>?vk=<sha256 of the deployed key>`, as
  midnight-js 5 does; `key_location::resolve_key_location` picks the
  artifact source whose verifier key matches and refuses drifted
  artifacts. Calls to operations without a verifier key are refused.
- **ZK artifact integrity.** `FileSystemZkConfigProvider::with_integrity`
  verifies artifacts against compactc's `contract-manifest.json`.
  Fixture layout: `keys/` and `zkir/` hold the v3 (0.36) output,
  `keys-v2/` and `zkir-v2/` the frozen v2 set the ledger-8 build reads.
- **Contract events and block info.** `PublicDataProvider` gains
  `query_block`, `query_contract_events` and `contract_events_stream`
  over the indexer's `contractEvents`; `CallResultPublic.events` carries
  what a call emitted.
- **Indexer transport.** Subscriptions negotiate
  `graphql-transport-ws+deflate` (inflated size capped at 16 MiB) and
  ping after 15 s of silence, failing when the next 15 s bring nothing,
  so a half-open connection no longer hangs a sync forever.
  Mainnet and preprod presets point at Blockfrost; the project id comes
  from `BLOCKFROST_PROJECT_ID_<NETWORK>` or `BLOCKFROST_PROJECT_ID` and
  is redacted from logs. Not verified live (no project id here).
- **DApp connector 4.1.** `signData` reports its `scheme`
  (`schnorr_bip340` or `ecdsa_secp256k1_sha256`); `verify_data` checks
  either. Unaffordable requests map to `InsufficientFunds` (-32007).
- **Proof server.** `POST /check` resolves a built-in circuit's IR
  (`midnight/...`) when the request carries none, as the official server
  does; midnight-js sends none for built-ins, so every zswap and dust
  check used to fail with 400. `moonproof prove check` now runs the
  check (it only decoded its input) and emits the `/check` response with
  `--out`.
- **Compact 0.36 foreign curves.** The runtime-ir path runs
  `Secp256r1*` and `Curve25519*` fields and points beside secp256k1,
  the `keccak256`, `sha512` and `ecNeg` natives, per-curve `Neg`/`Inv`,
  `PointX/Y`, `Add`, `Mul` and `MulGenerator`, byte-vector casts into
  foreign fields, and the stdlib's ECDSA, Ed25519 and Ethereum-address
  checks, against vectors computed by compact-runtime 0.21
  (`crates/runtime-ir/tests/fixtures/sources/foreign_curves_vectors.mjs`).
  Curve arithmetic goes through `moonproof_ledger::foreign_curve` (ZKIR
  v3's off-circuit ops); the ledger-8 build refuses it. The fork now
  tags each native with its `internal-uniq`, so the executor dispatches
  on the compact-runtime function rather than guessing among
  same-named natives across curves; `ownPublicKey` reads the caller's
  coin key from the call context instead of a witness. The fork change
  (`compiler/runtime-ir-passes.ss`) is uncommitted on `catchup/0.36`.
- **Other.** Block time reaches circuits (`blockTimeGt/Lt` saw time
  zero); a deploy over 256 operations is refused on ledger 9; private
  state stores verify the password with a key-check record; node error
  codes 140-255 described.
- **TypeScript SDK** on midnight-js 5.0.3 and ledger-v9: providers
  implement the ledger's `ProvingProvider` (with `lookupKey`), resolve
  keys through `ZKConfigRegistry` (contract key locations, integrity
  errors propagate), and `createProofProvider` serves both eras through
  `createProofProviderFromHandlers` so a per-call `proveTx` timeout
  reaches every circuit (`createProofProviderFromProvingProviders`
  refuses timeouts). Verified by proving a ledger-9 transaction through
  proof-server 9.0.2, `moonproof-server` and the native prover.

## Not done

- **Latent bug:** `DiskPrivateStateProvider::rotate_password` rotates
  the salt but re-encrypts only private states and signing keys; the
  sibling tables (pending transactions, history, wallet store) become
  unreadable. Only tests reach it today.
- **Partial success.** Node events carry no segment results, so a
  partially successful transaction's failed segments are released only
  when sync observes the result, not at submission.
- **Foreign curves, remaining:** no proof-level check (the fixture's
  circuits are pure, so compactc emits no ZKIR for them); `compact-lift`
  has no entries for the new natives; codegen'd bindings have no host
  types for `Secp256r1Point` and `Curve25519Point`.
- **Cross-contract calls.** Key locations are ready for several
  contracts per transaction; executing a call tree (midnight-js 5's
  `contractModuleProvider`) is not implemented.
- **Cross-fork single binary**: see
  [`ledger-dual-single-binary.md`](ledger-dual-single-binary.md). Its
  motivation narrowed: only reading pre-fork history on mainnet and
  preprod needs ledger 8 now. The wallet SDK's v1/v2 variants with a
  migration at the fork block are the upstream model.
- Clippy reports ~375 pedantic warnings under the 1.100 toolchain, none
  in the lines this change touched; they predate it.
