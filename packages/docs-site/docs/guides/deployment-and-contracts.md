# Deployment & Contracts

Moonproof's deployment engine is built around a **pure sans-I/O `DeployMachine`** with dependency ordering, constructor argument sentinels, automatic incremental multi-transaction splitting, and crash-safe atomic journaling.

## Declaring a contract dependency graph

Declare all contracts and their deployment order in `moonproof.toml`:

```toml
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

### Supported constructor & call sentinels

| Sentinel | Resolves to |
| --- | --- |
| `@wallet` | Active signing wallet's coin public key (`Either<ZswapCoinPublicKey, ContractAddress>` or `ZswapCoinPublicKey`). |
| `@contract:<name>` | Deployed on-chain `ContractAddress` of `<name>` on the target network. |
| `@now` | Current Unix timestamp in seconds. |
| `@nonce` | Cryptographically random 32-byte value. |
| `@domain:<label>` | Zero-padded 32-byte domain separation tag. |

## Planning, deploying & resuming

```bash
# 1. Preview topological order, constructor args, and incremental pass count (no submission)
moonproof deploy --plan --network preprod

# 2. Execute deployment
moonproof deploy --network preprod --wallet deployer

# 3. Resume cleanly after a network interruption or DUST top-up
moonproof deploy --resume --network preprod --wallet deployer

# 4. Force redeploy even if an address is already recorded
moonproof deploy --force --network localdev
```

### How incremental deployment works

Large Midnight contracts (such as multi-circuit registries with 14–19 verifier keys) often exceed Midnight's per-transaction `bytes_written` cap (~32 KB). When `incremental = true` is set:
1. Moonproof packs as many verifier keys as fit safely inside the deploy transaction's 5D block budget.
2. Remaining verifier keys are automatically batched into sequential `MaintenanceUpdate` (`VerifierKeyInsert`) transactions signed by the contract maintenance authority.
3. Every completed pass is journaled atomically to `.moonproof/deployments/<network>.toml` (temp file + `sync_all` + rename), so `--resume` picks up at the exact next pass without ever re-deploying the contract.

## Calling, reading & inspecting contracts

```bash
# Call an exported circuit (typed CLI args + sentinels + --field overrides)
moonproof contract call counter increment --wallet dev
moonproof contract call identity_registry registerIdentity 0x... 0x... 0x... --wallet dev

# Inspect the exact typed signature of a circuit before calling
moonproof contract call identity_registry registerIdentity --show-signature --json

# Read public ledger state (no wallet required)
moonproof contract read counter round
moonproof contract read trust_registry issuerCount --network preprod

# Inspect compiled ABI + deployed address + circuit signatures
moonproof inspect contract counter

# List deployed contracts and export .env addresses
moonproof contract list --network preprod
moonproof contract env --network preprod > .env.contracts
```

## On-chain verifier key verification

Verify that a live deployed contract's on-chain verifier keys match your local compiled build byte-for-byte:

```bash
moonproof verify --network preprod
moonproof verify identity_registry --network preprod --json
```

## Low-level transaction pipeline (`moonproof tx`)

For offline signing, air-gapped workflows, or custom relayers, compose transactions over pipes:

```bash
# Build & prove without submitting, then submit the proven transaction bytes
moonproof contract call counter increment --emit-proven-tx - \
  | moonproof tx submit --stage proven --wallet dev --network preprod

# Or emit a fully finalized transaction directly
moonproof contract call counter increment --emit-tx tx.bin \
  && moonproof tx submit tx.bin --network preprod

# Balance, prove, and submit step-by-step
moonproof tx balance <unproven-hex> --wallet dev \
  | moonproof tx prove \
  | moonproof tx submit --network preprod

# Inspect a transaction or watch finalization status
moonproof inspect tx --file tx.bin
moonproof tx status <tx_hash> --network preprod
```
