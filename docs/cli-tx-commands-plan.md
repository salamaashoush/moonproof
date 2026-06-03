# CLI `moonproof tx` subcommands — implementation plan

Goal: expose the wallet's balance / prove / submit / sign primitives as ergonomic CLI verbs, so people (and dApps/scripts) can balance, prove, submit, and sign transactions from the command line — mirroring Lace's wallet API (`balanceTransaction`, `proveTransaction`, `submitTransaction`, `signData`). Today these only exist behind the dapp-bridge HTTP surface (consumed by the Flutter app); the CLI has only `wallet transfer` (atomic NIGHT send) and `tx <hash>` (status lookup).

## Locked design decisions

- **Command group**: `moonproof tx <sub>`. The existing `tx <hash>` status lookup moves under `tx status <hash>`.
- **I/O format**: raw tagged-serialized transaction as **hex**; read from positional arg, `--file <path>`, or stdin; write hex to stdout (or `--out <path>`). Pipe-friendly: `build-tx | moonproof tx balance | moonproof tx prove | moonproof tx submit`.
- **`tx sign` = `signData`**: signs an arbitrary message payload (NOT transaction-offer signing). Transaction-offer signing (`sign_recipe`) is internal to `balance`/`send`.

## Command shape

```
moonproof tx status  <hash>                          # = current tx <hash>; indexer lookup
moonproof tx balance <TX>  --wallet w                # add dust-fee spend -> balanced unproven tx
moonproof tx prove   <TX>  --wallet w                # finalize (prove preimages) -> sealed tx
moonproof tx submit  <TX>  --wallet w [--wait stage] # submit sealed tx, wait for stage -> tx hash
moonproof tx sign    <PAYLOAD> --wallet w [--encoding text|hex] [--key-type unshielded]
moonproof tx send    <TX>  --wallet w [--wait stage] # combined: balance -> sign_recipe -> prove -> submit
```

Shared flags: `--wallet/--keystore`, `--network` (defaults to `[dev] default_network`), `--file`, `--out`. `--wait` reuses the existing `WaitMode` enum (in-block | finalized | submitted), defaulting via `default_submission_stage(network)`.

## Reusable primitives (no new crypto)

All already exist; mirror the dapp-bridge logic in `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs`:

- Deserialize/serialize: `midnight_serialize::tagged_deserialize` / `tagged_serialize`.
- **balance**: `moonproof_wallet::balance_dust_fee(rng, facade.dust.clone(), &dust_sk, &recipe.transaction, block_ts, ttl_from(block_ts), &network_label)` -> `(new_dust, balanced)`. Wrap input as `UnprovenTransactionRecipe { transaction }`. Needs a synced facade for `facade.dust` (unlock keystore -> session -> `sync_wallet` like `wallet transfer` does). Canonical: `balance_serialized_tx` (dapp.rs ~930).
- **prove**: `moonproof_wallet::finalize_recipe(&signed_recipe, prover)` with `prover = moonproof_wallet::session::submit::build_engine_provider()` (in-process `ProverEngine::from_env`), then `serialize_finalized`. Honor the per-network proving backend (`crate::api::prover::read_proving_backend` analog / `crates/cli` proving backend resolution) — in-process default, or HTTP proof server.
- **submit**: `moonproof_wallet::submit_finalized(node.as_ref(), bytes, SubmissionOptions { stage })`. Needs `connect_node`.
- **sign (signData)**: `moonproof_wallet::DataEncoding::from_label(encoding).decode(payload)` then `moonproof_wallet::sign_data(&signing_key, &decoded)` -> `{ data_hex, signature_hex, verifying_key_hex }`. No network/node needed. Canonical: `sign_data` (dapp.rs ~734).
- **send (combined)**: balance -> `sign_recipe(recipe, &signing_key, &mut rng)` -> `finalize_recipe` -> `submit_finalized`. Same pipeline as `wallet transfer` (`crates/cli/src/commands/wallet.rs` transfer) but starting from an externally-supplied tx instead of building one.

## Files to touch

- `crates/cli/src/cli.rs`: turn `TxArgs { hash, network, json }` into a subcommand group: `TxArgs { #[command(subcommand)] command: TxCommand }`; `TxCommand { Status(TxStatusArgs), Balance(..), Prove(..), Submit(..), Sign(..), Send(..) }`. `TxStatusArgs` keeps the current `{ hash, network, json }` fields. Add a `tx_input` helper (arg | `--file` | stdin) + `tx_output` (stdout | `--out`).
- `crates/cli/src/commands/tx.rs`: dispatch `TxCommand`. Keep current logic as the `status` handler (`run_async` -> `status`). Add `balance` / `prove` / `submit` / `sign` / `send` handlers reusing the primitives above. Session setup (unlock keystore -> derive wallet -> connect node -> sync) mirrors `commands/wallet.rs::transfer`.
- `crates/cli/src/commands/mod.rs`: `Command::Tx(args) => tx::run(args)` stays; `tx::run` now matches on the subcommand.

## Notes / gotchas

- `balance` and `send` need a synced facade (dust state) -> unlock + `chain::sync_wallet` (now resumable/persisted after this session's work). `prove`/`submit`/`sign` for the granular path don't strictly need a full sync (`submit` needs the node; `prove` needs the prover + `MIDNIGHT_DATA_DIR`/`~/.midnight` SRS; `sign` needs only the unlocked key).
- Fees are paid in DUST -> `balance`/`send` require the wallet to already hold spendable DUST (register-dust + accrual first), else `balance_dust_fee` returns `InsufficientFunds` (same as the deregister-138 fix this session).
- Amount/value units stay raw atomic (Stars/Specks); the tx bytes are opaque to the CLI.
- `tx status` JSON output keeps the existing `--json` shape.
- Mainnet confirmation: `send`/`submit` should route through `moonproof_session::wallet::confirm::confirm_irreversible_op` (like `wallet transfer`).
- Sanity: build a real tx with `wallet transfer`'s internals or a dApp, then round-trip `tx balance | tx prove | tx submit` against preview to validate the wire shapes.
