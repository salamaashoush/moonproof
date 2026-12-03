---
title: Deployment & Contracts
description: Deploy multi-contract dependency graphs with constructor sentinels, automatic incremental verifier-key passes, crash-safe resume journals, on-chain VK verification, and piped transaction workflows.
---

# Deployment & Contracts

Moonproof's deployment engine runs a **sans-I/O `DeployMachine`** that resolves contract dependency graphs, expands constructor sentinels, splits large contracts into incremental verifier-key maintenance passes, and journals every completed step atomically so interrupted deployments resume cleanly.

## Declaring a contract dependency graph

Define contracts, topological `depends_on` edges, and constructor arguments in `moonproof.toml`:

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
| `@wallet` | Active signing wallet's coin public key (`Either<ZswapCoinPublicKey, ContractAddress>` or `ZswapCoinPublicKey`). |
| `@contract:<name>` | Deployed on-chain `ContractAddress` of `<name>` on the target network. |
| `@now` | Current Unix timestamp in seconds. |
| `@nonce` | Cryptographically random 32-byte value. |
| `@domain:<label>` | Zero-padded 32-byte domain separation tag. |

## Planning, deploying & resuming

```bash title="Shell"
# 1. Preview topological order, resolved constructor args, and incremental passes
moonproof deploy --plan --network preprod

# 2. Execute deployment
moonproof deploy --network preprod --wallet deployer

# 3. Resume cleanly after a network interruption or DUST top-up
moonproof deploy --resume --network preprod --wallet deployer

# 4. Force redeploy even if an address is already journaled
moonproof deploy --force --network localdev
```

### How incremental deployment works

Multi-circuit Midnight contracts frequently exceed the per-transaction `bytes_written` cap (~32 KB) when all verifier keys are bundled into one deploy transaction. With `incremental = true`:

1. **Pack initial deploy:** Moonproof fits as many verifier keys as allowed inside the 5D block budget of the initial deploy transaction.
2. **Batch maintenance passes:** Remaining verifier keys are automatically split into sequential `MaintenanceUpdate` (`VerifierKeyInsert`) transactions signed by the contract maintenance authority.
3. **Journal atomically:** Each confirmed pass is written via temp file, `sync_all`, and atomic rename to `.moonproof/deployments/<network>.toml`, so `--resume` continues at the exact next pass without re-deploying the contract.

:::tip
Run `moonproof profile` before deploying to see whether a contract fits in a single transaction or requires incremental maintenance passes, along with exact DUST estimates.
:::

## Calling, reading & inspecting contracts

```bash title="Shell"
# Call an exported circuit (supports typed CLI args, sentinels, and --field overrides)
moonproof contract call counter increment --wallet dev
moonproof contract call identity_registry registerIdentity 0x... 0x... 0x... --wallet dev

# Inspect the exact typed circuit signature before building a call
moonproof contract call identity_registry registerIdentity --show-signature --json

# Read public ledger state (no wallet required)
moonproof contract read counter round
moonproof contract read trust_registry issuerCount --network preprod

# Inspect compiled ABI, deployed address, and circuit signatures
moonproof inspect contract counter

# List deployed contracts and export .env addresses
moonproof contract list --network preprod
moonproof contract env --network preprod > .env.contracts
```

## On-chain verifier key verification

Confirm that a deployed contract's on-chain verifier keys match your local compiled build byte-for-byte:

```bash title="Shell"
moonproof verify --network preprod
moonproof verify identity_registry --network preprod --json
```

## Low-level transaction pipeline (`moonproof tx`)

For offline signing, air-gapped environments, or custom relayers, compose transaction stages over Unix pipes:

```bash title="Shell"
# Build and prove without submitting, then submit proven bytes
moonproof contract call counter increment --emit-proven-tx - \
  | moonproof tx submit --stage proven --wallet dev --network preprod

# Emit a finalized transaction to disk, then submit separately
moonproof contract call counter increment --emit-tx tx.bin \
  && moonproof tx submit --file tx.bin --network preprod

# Balance, prove, and submit step by step
moonproof tx balance <unproven-hex> --wallet dev \
  | moonproof tx prove \
  | moonproof tx submit --network preprod

# Inspect a serialized transaction or check finalization status
moonproof inspect tx --file tx.bin
moonproof tx status <tx_hash> --network preprod
```
