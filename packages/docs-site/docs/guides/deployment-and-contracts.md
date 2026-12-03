---
title: Deployment & Contracts
description: Deploy multi-contract dependency graphs with constructor sentinels, automatic incremental verifier-key passes, crash-safe resume journals, on-chain VK verification, and piped transaction workflows.
---

# Deployment & Contracts

Moonproof's deployment engine (`crates/contracts` and `crates/session`) runs a **sans-I/O `DeployMachine`** that resolves contract dependency graphs, expands constructor and call sentinels, splits large contracts into incremental verifier-key maintenance passes, and journals per-contract state transitions atomically so interrupted deployments resume cleanly.

## Scaffolding & declaring contracts

Create a new `.compact` contract and register it in `moonproof.toml` automatically with `moonproof contract new`:

```bash title="Shell"
# Scaffold contracts/vault.compact, register [contracts.vault], and compile
moonproof contract new vault

# Use a specific template or skip the initial compile pass
moonproof contract new vault --template counter --no-compile
```

Define multi-contract `depends_on` edges and constructor arguments in `moonproof.toml`:

```toml title="moonproof.toml"
[contracts.trust_registry]
source = "contracts/trust_registry.compact"
env_var = "MIDNIGHT_TRUST_REGISTRY_ADDRESS"
incremental = true
[contracts.trust_registry.constructor_args]
initialOwner = "@wallet"

[contracts.identity_registry]
source = "contracts/identity_registry.compact"
depends_on = ["trust_registry"]
env_var = "MIDNIGHT_IDENTITY_REGISTRY_ADDRESS"
incremental = true
[contracts.identity_registry.constructor_args]
initialOwner = "@wallet"
initialTrustRegistry = "@contract:trust_registry"
```

### Constructor & call sentinels

| Sentinel | Resolves to |
| --- | --- |
| `@wallet` | Active signing wallet's public key matching the target parameter type: `ZswapCoinPublicKey`, `EncPublicKey`, or `Either<ZswapCoinPublicKey, ContractAddress>`. |
| `@wallet:<name>` | Same resolution as `@wallet`, targeting a specific named wallet from your keystore. |
| `@contract:<name>` | Deployed on-chain `ContractAddress` of `<name>` on the active target network. |
| `@contract:<name>@<network>` | Deployed `ContractAddress` of `<name>` explicitly looked up on `<network>`. |
| `@now` | Current Unix timestamp in seconds. |
| `@nonce` | Cryptographically random 32-byte value. |
| `@domain:<label>` | 32-byte `SHA-256(label)` domain separation digest. |
| `@hex32:<value>` | Hex bytes right-zero-padded to 32 bytes. |

## Planning, deploying & resuming

`moonproof deploy` supports two offline inspection modes plus incremental and resumable execution:

- **`--dry-run`:** Prints a human-readable deployment table without submitting transactions.
- **`--plan`:** Emits a deterministic JSON plan (one object per contract, with `plan_hash` and `cache_state`) for CI gating. `--plan` performs zero wallet or network I/O, keeps `constructor_args` raw/symbolic, and does not compute incremental maintenance passes.

```bash title="Shell"
# 1. Preview deployment order as a human table (--dry-run) or CI JSON (--plan)
moonproof deploy --dry-run --network preprod
moonproof deploy --plan --network preprod

# 2. Build stale contracts before deploying, forcing an IR source if needed
moonproof deploy --build --ir-source auto --network preprod --wallet deployer

# 3. Deploy with explicit incremental mode, tighter per-tx byte cap, and wait stage
moonproof deploy --incremental --max-tx-bytes 28000 --wait finalized --network preprod --wallet deployer

# 4. Resume an interrupted multi-contract deploy cleanly
moonproof deploy --resume --network preprod --wallet deployer

# 5. Force redeploy even if an address or diverged plan_hash is already journaled
moonproof deploy --force --network localdev
```

### How incremental deployment & journaling work

Multi-circuit Midnight contracts frequently exceed the per-transaction `bytes_written` cap (~32 KB) when all verifier keys are bundled into one deploy transaction.

- **Per-contract journal (`.moonproof/deployments/<network>.toml`):** Each contract's deployment transitions atomically (`in-flight` -> `completed` or `failed`) via temp file, `sync_all`, and atomic rename. Running `moonproof deploy --resume` skips `completed` contracts and retries `failed` or `in-flight` ones (verifying `plan_hash` unless `--force` is passed).
- **Per-circuit incremental passes (`incremental = true` or `--incremental`):** Inside an incremental contract deploy, `deploy_contract_incremental` packs as many verifier keys as fit within the initial deploy transaction's 5D block budget (and any `--max-tx-bytes` cap), then submits the remaining verifier keys in batched `MaintenanceUpdate` (`VerifierKeyInsert`) transactions signed by the contract maintenance authority. If an incremental deploy is retried, it queries live on-chain contract state via `filter_absent` to skip circuit verifier keys that are already installed on-chain.

:::tip
Run `moonproof profile` before deploying to see whether a contract fits in a single transaction or requires incremental maintenance passes, along with exact DUST estimates.
:::

## Calling, reading & inspecting contracts

```bash title="Shell"
# Call an exported circuit with typed positional args, sentinels, and nested --field overrides
moonproof contract call counter increment --wallet dev --wait in-block
moonproof contract call identity_registry registerIdentity 0x... 0x... 0x... --wallet dev
moonproof contract call vault deposit --field meta.owner=@wallet --field meta.tag=@domain:vault-v1

# Supply constant witnesses, a JSON-line stdio witness script in any language, or initial private state
moonproof contract call vault withdraw 100 \
  --witness secretKey=0xdeadbeef \
  --private-state '{"nonce":1}' \
  --wallet dev

moonproof contract call vault withdraw 100 \
  --witnesses-script ./scripts/witness_backend.py \
  --wallet dev

# Shielded coin inputs and deposits (--coin, --coin-color / --coin-token, --coin-value, --include-spent, --recipient)
moonproof contract call dex swap \
  --coin 0 --coin-color NIGHT --coin-value 100k \
  --recipient mn_shield-addr_... \
  --wallet dev

# Inspect the exact typed circuit signature before building a call
moonproof contract call identity_registry registerIdentity --show-signature --json

# Read public ledger state (no wallet required)
moonproof contract read counter round
moonproof contract read trust_registry issuerCount --network preprod

# Inspect compiled ABI, deployed address, or decode any Midnight Bech32m / hex address
moonproof inspect contract counter
moonproof inspect address mn_addr_preprod1... --network preprod

# List deployed contracts and export .env addresses (plain, shell `export`, or written to a file)
moonproof contract list --network preprod
moonproof contract env --network preprod --export
moonproof contract env --network preprod --write .env.contracts
```

## On-chain verifier key verification

Confirm that a deployed contract's on-chain verifier keys match your local compiled build byte-for-byte:

```bash title="Shell"
moonproof verify --network preprod
moonproof verify identity_registry --network preprod --json
```

## Low-level transaction pipeline (`moonproof tx`)

For offline signing, air-gapped environments, external proving, or custom relayers, compose transaction stages over Unix pipes. Always pass `--no-submit` with `--emit-proven-tx` or `--emit-tx` so the call command stops after writing the bytes instead of also submitting the transaction (`--emit-unproven-tx` implies `--no-submit`).

```bash title="Shell"
# Emit an unproven transaction for external proving (implies --no-submit)
moonproof contract call counter increment --emit-unproven-tx unproven.bin
moonproof tx send --file unproven.bin --wallet dev --network preprod

# Build and prove without submitting, then balance and submit proven bytes
moonproof contract call counter increment --no-submit --emit-proven-tx - \
  | moonproof tx submit --stage proven --wallet dev --network preprod

# Emit a finalized transaction to disk without submitting, then submit separately
moonproof contract call counter increment --no-submit --emit-tx tx.bin \
  && moonproof tx submit --file tx.bin --network preprod

# Balance, prove, and submit step by step
moonproof tx balance <unproven-hex> --wallet dev \
  | moonproof tx prove \
  | moonproof tx submit --network preprod

# Inspect a serialized transaction or watch indexer finalization status with a poll budget
moonproof inspect tx --file tx.bin
moonproof tx status <tx_hash> --network preprod --watch --timeout 2m
```
