# Moonproof — Multi-Network Wallet Refactor: Session Handoff

State at the time of this commit:

- Branch: `main`, tip = the commit this doc lands in.
- `cargo check --workspace`: clean (warnings only, all pre-existing).
- `cargo test --workspace --lib`: 1089 passed, 0 failed.
- Local-dev devnet: still functional (verified via `contract_deploy_and_call_reaches_in_block` and `schnorr_gate_deploy_and_call_reaches_in_block`).
- Preview network: partial — sync hits indexer schema drift past the `block(None)` fix; faucet integration ready but gated on manual Cloudflare Turnstile solve.

## What changed (this session)

### Multi-network wallet support (drops mainnet refusal)

- **`crates/wallet/src/session/network.rs`**: deleted `assert_not_mainnet`. `is_mainnet()` now flags ONLY `mainnet`; new `is_fund_class()` covers `mainnet | preprod`. Match upstream pattern in `midnight-wallet/packages/abstractions/src/NetworkId.ts` — SDK treats every network as plain config.
- **`crates/session/src/wallet/confirm.rs`** (new): host-side `confirm_irreversible_op(network, op_label)` — prompts `[y/N]` only on mainnet, TTY-aware, bypassed by global `--yes`/`-y` flag or `MOONPROOF_ASSUME_YES=1` env var. Uses `AtomicBool` (crate-wide `forbid(unsafe_code)`).
- **CLI flag**: global `--yes` / `-y` added in `crates/cli/src/cli.rs`; `crates/cli/src/commands/mod.rs::dispatch` flips the process-wide flag via `set_global_assume_yes()`.
- **Call sites**: `wallet transfer` / `register-dust` / `deregister-dust` / `deploy` / `contract call` / `contract submit` / `console use_network` now call `confirm_irreversible_op` instead of refusing mainnet.
- **`moonproof faucet`**: refuses anything except `NetworkId::Undeployed` (genesis mint wallet only exists on local-dev). Suggests `network faucet --request` for public faucets.

### Network presets (verified against Lace wallet)

- **`crates/wallet/src/session/presets.rs`**: presets = `localdev`, `localdev-emulator`, `preview`, `preprod`, `mainnet`. URLs verified against Lace's `packages/contract/midnight-context/src/const.ts::DEFAULT_NETWORKS_CONFIG`. `devnet` / `testnet` / `qanet` intentionally NOT presets — Lace source marks devnet+testnet as "Copy of NetworkId.NetworkId.Undeployed added for type safety" and the dapp-connector filters them out.
- **`mainnet()`** added: `rpc.mainnet.midnight.network`, `indexer.mainnet.midnight.network/api/v4/graphql`. No remote proof server (Lace ships none for mainnet).
- **`faucet_url(name)`**: returns `https://faucet.<NETWORK>.midnight.network/api/drips` for `preview` and `preprod`. NOT `/api/request-tokens` (testkit-js path is stale — preview returns 404).
- **`faucet_browser_url(name)`** (new): `https://faucet.<NETWORK>.midnight.network/` for `--print-url` UX.

### `moonproof network faucet` subcommand (new)

- Flags: `--address` or `--wallet`, `--network`, `--captcha <TOKEN>`, `--print-url`, `--amount` (default `"1000"`).
- Posts to `<faucet_url>` with body `{recipientAddress, amount}` + header `X-Captcha-Token: <token>`. Polls `<faucet_url>/<dripId>` every 5s until `CONFIRMED` / `FAILED` / 180s timeout.
- Wire format mirrors the faucet SPA's live API (extracted from the UI bundle). testkit-js `faucet-client.ts` documents an older shape (`{address, captchaToken}` + `x-turnstile-token` header) that the live faucet rejects.
- Cloudflare Turnstile token must be solved in the browser — print-url path tells the operator where to go.

### Smart-default submission stage

- **`crates/wallet/src/session/submit.rs::default_submission_stage(network)`**: returns `Finalized` for `is_fund_class()` networks, `InBlock` otherwise.
- Wired into `register-dust`, `deregister-dust`. `wallet transfer --wait` is now `Option<WaitMode>` — `None` resolves via `default_submission_stage(session.network)`.

### Indexer subscription reconnect + backoff

- **`crates/wallet/src/session/sync.rs`**: all three drains (`drain_shielded_from`, `drain_unshielded_from`, `drain_dust_from`) wrapped in reconnect loops driven by `ExponentialBackoff` (100ms→30s). `MAX_RECONNECTS = 5` per drain; cursor / `last_applied` / `max_id` tracked so a re-opened subscription resumes from `cursor + 1`.
- `ExponentialBackoff` was previously dead code in `crates/wallet/src/runtime/backoff.rs` — now wired.

### Sync timeout scaling

- **`resolve_indexer_sync_timeout(network)`**: env override `MOONPROOF_INDEXER_SYNC_TIMEOUT_SECS`, else network-aware: 60s for Undeployed, 600s for MainNet, 300s for everything else. Consumed by `wait_for_native_balance` and `wait_for_dust_balance`.

### Post-tx confirmation polling

- `register-dust` calls `wait_for_dust_balance(&session, 1)` after submit (skip with `--no-wait`).
- `deregister-dust` polls `sync_wallet` until no UTxO has `registered_for_dust_generation == true` (skip with `--no-wait`).

### Wallet type rename: `FundedTestWallet` → `Wallet`

- Production wallet was named `FundedTestWallet` and lived in `crates/wallet/src/testing.rs`. Renamed to `Wallet` via sed across `crates/`, `packages/`, `apps/`. The struct still lives in `testing.rs` for now — moving the file requires touching the auto-gen dart binding, deferred.
- `RustFundedTestWallet` alias in `crates/sdk-ffi/src/wallet/testing.rs` and `packages/node-wallet/src/testing.rs` renamed to `RustWallet`.
- NAPI export is now `Wallet`; `packages/node-wallet/__test__/wallet.test.ts` updated.
- Generated bindings (`packages/node-wallet/index.d.ts`, `.js`) still carry the old name — they regenerate on next `bun run build`.

### Indexer schema fix (preview compatibility)

- **`crates/indexer-client/graphql/queries/block.graphql`**: dropped `zswapMerkleTreeRoot` from the `block(offset:)` query. Preview's `Block` type doesn't expose this field — local-dev indexer does. Field was only used for diagnostics; the wallet-sync path (`fetch_chain_parameters`) only needs `timestamp` + `ledgerParameters`.
- Mirrored in `crates/indexer-client/src/types.rs::Block` (field removed), `crates/indexer-client/src/client.rs` (struct init), `crates/sdk-ffi/src/indexer.rs::Block`.

### Misc

- `wallet new` accepts `--network <NAME>` so the printed addresses are bech32-encoded for the chosen chain instead of always `mn_addr_undeployed1...`.
- `sdk-ffi` and `packages/node-wallet` now expose `network_is_mainnet(network)` + `network_is_fund_class(network)` instead of the deleted `assert_not_mainnet`.

## What carried over from previous sessions in this commit

- Cargo deps bumped to `midnight-ledger` `94391bc7` on the `ledger-8` branch (small fix: `communication_commitment` hashes value-only repr).
- Image pins: `proof-server` → `8.1.0`, `midnight-node` → `1.0.0` in `crates/harness/src/spec.rs` and `harness/standalone.yml`.
- JubJub native arms (`jubjubPointX`/`Y`, `constructJubjubPoint`, `ecAdd`, `ecMul`, `ecMulGenerator`, `hashToCurve`, `jubjubScalarFromNative`) wired into `crates/runtime/src/ir/interp.rs::eval_native_circuit`. `Opaque<'JubjubPoint'>` encode/decode in `crates/runtime/src/ir/descriptor.rs`. `crates/codegen-core/src/types.rs` maps `Opaque<'JubjubPoint'>` → `::moonproof_runtime::JubjubPoint`.
- Fixtures + tests: `schnorr.compact` IR fixture (`crates/runtime-ir/tests/fixtures/schnorr.cbor`), off-chain executor test (`crates/runtime/tests/schnorr_ir_executable.rs`), on-chain wrapper (`crates/test-fixtures/contracts/schnorr_gate/`), devnet e2e (`crates/contracts/tests/schnorr_gate_deploy_and_call_reaches_in_block.rs`).
- Wallet fixes ported from midnight-wallet upstream: PR #416 (Night UTxO booking at registration build) in `crates/wallet/src/facade/registration.rs`; PR #383 (zero-value coin skip in dust balancer) in `crates/wallet/src/dust/transacting.rs`.

This commit also includes the user's in-progress workstreams not authored in this session: `crates/dapp/`, `crates/test/`, `crates/test-macros/`, init template work under `templates/rust/counter/`, the contract-testing RFC at `docs/rfcs/0009-contract-testing.md`, `crates/runtime-ir/tests/fixtures/extracted_empty_vector.*`, and various codegen / runtime-ffi adjustments. These were already modified at session start and have been bundled rather than stashed.

## Known blockers (preview e2e not closed)

1. **Faucet Turnstile**: programmatic token solving not possible. Operator must run `moonproof network faucet --print-url`, open the URL, solve the challenge, then re-invoke with `--captcha <TOKEN>`. CI integration would need a Turnstile bypass header from IOG.
2. **Indexer schema drift beyond `Block`**: only the `block` query has been audited against preview. The four streaming subscriptions (`subscribe_unshielded_transactions`, `subscribe_shielded_transactions`, `subscribe_dust_ledger_events`, `subscribe_contract_actions`) and the `transactions` query share the same `.graphql` source as local-dev indexer-standalone — likely contain other preview-incompatible fields. Needs a full schema diff between preview's GraphQL introspection and our `crates/indexer-client/graphql/queries/*.graphql`.
3. **NAPI bindings re-generation pending**: `packages/node-wallet/index.{js,d.ts}` still expose `FundedTestWallet`. Run `bun run build` from `packages/node-wallet/` to refresh.

## Suggested next steps (priority order)

1. **Audit remaining indexer queries against preview's GraphQL introspection**. Run `__schema { types { name fields { name } } }` against `https://indexer.preview.midnight.network/api/v4/graphql`, diff against `crates/indexer-client/graphql/queries/*.graphql`, drop fields preview doesn't have or split queries by chain version. This unblocks `wallet balance` on preview.
2. **Solve Turnstile manually and verify `moonproof network faucet --captcha <TOKEN>` round-trips** against preview. If the endpoint or shape has shifted, adjust `crates/cli/src/commands/network.rs::faucet_request_async`.
3. **Once 1 and 2 land**, walk the full preview e2e: `wallet new --network preview` → `network faucet --captcha` → `wallet balance` (should see drip) → `wallet register-dust` → `wallet transfer <addr> 100` → `wallet deregister-dust`. Verify each step against the indexer.
4. **Move the `Wallet` struct out of `crates/wallet/src/testing.rs`**. The file name still misleads. Suggested target: `crates/wallet/src/wallet.rs`, leaving `testing.rs` for `GENESIS_MINT_WALLET_SEED_HEX` and any deterministic-test helpers.
5. **Regenerate `packages/node-wallet/index.d.ts`** so JS consumers see `Wallet` instead of `FundedTestWallet`. The Rust + NAPI annotation already names it correctly.
6. **Typed `WalletError` variants** for sync / submission error paths (currently `anyhow!` strings, matched via substring in `crates/session/src/wallet/chain.rs::is_stale_snapshot_error`). Tracked but not started.
7. **Advisory file-lock on keystore writes** to harden the rotate-password concurrent-invocation case.

## Useful commands

```bash
# Set active network (writes ~/.config/moonproof/config.toml)
moonproof network use preview

# Request NIGHT from the public faucet: prints the recipient address +
# faucet URL, waits, then polls the indexer until the drip lands. Solve
# the Cloudflare Turnstile in the browser when prompted.
moonproof network faucet --wallet preview-e2e --network preview
# ...or by raw address (no keystore unlock needed):
moonproof network faucet --address <BECH32> --network preview

# Dev test wallet — PREVIEW TESTNET ONLY, holds no real funds.
#   keystore name: preview-e2e
#   password:      MoonproofPreview2026!
MOONPROOF_KEYSTORE_PASSWORD='MoonproofPreview2026!' \
  moonproof wallet balance --wallet preview-e2e --network preview

# Create a wallet for a specific network (addresses encoded for that chain)
moonproof wallet new preview-e2e --scope user --network preview

# Override the indexer sync timeout for deeper-history runs
MOONPROOF_INDEXER_SYNC_TIMEOUT_SECS=600 moonproof wallet balance --wallet preview-e2e

# Bypass the mainnet confirmation prompt for automation
moonproof --yes wallet transfer <ADDR> 1000 --wallet myw

# Or via env
MOONPROOF_ASSUME_YES=1 moonproof wallet transfer <ADDR> 1000 --wallet myw
```

## Files most worth re-reading first

- `crates/session/src/wallet/confirm.rs` — the new policy surface.
- `crates/wallet/src/session/sync.rs` — reconnect/backoff is the largest non-trivial logic change.
- `crates/wallet/src/session/presets.rs` — pulls together which networks ship, with citation comments to the Lace source.
- `crates/cli/src/commands/network.rs` — the new `network faucet` subcommand + the wire format that disagrees with testkit-js.
- `HANDOFF.md` — this doc.
