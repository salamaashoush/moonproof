---
title: Wallets, Faucet & Networks
description: Encrypted Argon2id/AES-256-GCM keystores, BIP44 Midnight HD derivation, all 28 wallet CLI commands, Blockfrost credentials, faucets, and local devnet management.
---

# Wallets, Faucet & Networks

Moonproof provides a native Rust CLI wallet (`moonproof-wallet` + `moonproof-keystore`) alongside dedicated web, HTTP server, desktop/mobile, and browser extension layers. Every layer supports unshielded NIGHT, shielded ZSwap coins, and DUST fee generation on all Midnight networks.

## Keystore security model & OS keychain

CLI and desktop vaults encrypt the raw **64-byte BIP39 seed** into a versioned JSON envelope (`version: 1`, `kind: "encrypted_seed"`):

| Security Layer | Implementation |
| --- | --- |
| Key derivation | Argon2id (`v0x13`) with fixed floor costs: **64 MiB** memory (`65536` KiB), **3** passes, **1** lane, a random 16-byte salt, and a 32-byte AES-256 key. |
| Authenticated encryption | AES-256-GCM with a 96-bit random IV and 16-byte tag. AAD is computed as `SHA-256(version\|kind\|name\|kdf\|m_kib\|t\|p\|salt\|created_at)`, so out-of-band file renames or KDF downgrades fail decryption. |
| Public address cache | Derived public addresses and ZSwap public keys live alongside the ciphertext and are covered by `checksum_sha256`, letting `wallet address` and `wallet export-pubkeys` run without a password while `wallet verify-file` catches hand edits. |
| Crash-safe atomic writes | Keystores write to a temp file in the target directory, call `sync_all`, force `0600` permissions on POSIX systems, atomically rename into place, and fsync the parent directory. |
| OS keychain seed cache | With `--cache-in-keychain`, Moonproof caches the **decrypted 64-byte seed** (not your password) under `org.moonproof.cli` (macOS Security.framework, Linux D-Bus Secret Service, Windows Credential Store), scoped to `<project_hash>:<wallet_name>` with a TTL (`--ttl 1h`) and bound to the keystore's AAD fingerprint so password rotation invalidates stale entries. |

For headless CI or automation, bypass the OS keychain with `--no-keychain` and supply the vault password via `MOONPROOF_WALLET_PASSWORD` (consumed once per process invocation).

## BIP44 HD derivation & Bech32m addresses

Moonproof derives keys identically to `@midnight-ntwrk/wallet-sdk-hd` over secp256k1 using BIP44 path layout:

```text title="Midnight BIP44 Derivation Path"
m / 44' / 2400' / account' / role / index
```

| Role Index | Role Name | Key Family |
| --- | --- | --- |
| `0` | `NightExternal` | External unshielded NIGHT keys and addresses |
| `1` | `NightInternal` | Internal change NIGHT keys |
| `2` | `Dust` | DUST fee-generation secret and public keys |
| `3` | `Zswap` | Shielded ZSwap coin and encryption keys |
| `4` | `Metadata` | Reserved internal wallet metadata keys |

Midnight addresses encode payloads with **Bech32m** using the `mn_<type>[_<network>]` human-readable prefix. The `_<network>` suffix is omitted on `mainnet`:

| Prefix (`mainnet` / non-mainnet) | Meaning |
| --- | --- |
| `mn_addr` / `mn_addr_<network>` | Unshielded NIGHT address (32 bytes) |
| `mn_shield-addr` / `mn_shield-addr_<network>` | Shielded address (64 bytes: coin PK concatenated with encryption PK) |
| `mn_dust` / `mn_dust_<network>` | DUST public key (SCALE-compact BLS12-381 scalar) |
| `mn_shield-cpk` / `mn_shield-epk` | Individual 32-byte shielded coin and encryption public keys |

## CLI wallet workflow & 28-command reference

```bash title="Shell"
# Create a 24-word HD wallet and set it as default
moonproof wallet new dev --show-mnemonic
moonproof wallet use dev

# Inspect addresses (no password required) and sync balances
moonproof wallet address --wallet dev
moonproof wallet sync --wallet dev
moonproof wallet balance --wallet dev

# Register NIGHT UTXOs to generate DUST for transaction fees
moonproof wallet register-dust --wallet dev

# Transfer 1 NIGHT (amounts are atomic STARs: 1 NIGHT = 1,000,000 STARs)
moonproof wallet transfer mn_addr_undeployed1... 1000000 --wallet dev
```

:::warning Atomic units on `moonproof wallet transfer`
`moonproof wallet transfer <address> <amount>` takes `<amount>` in **smallest atomic units**. Because `1 NIGHT = 1,000,000` STARs, passing `1000000` sends `1 NIGHT`, while passing `100` sends `0.0001 NIGHT`.
:::

### Lifecycle commands

| Command | Purpose | Key Flags |
| --- | --- | --- |
| `moonproof wallet new <NAME>` | Generate a fresh BIP39 mnemonic and encrypted keystore. | `--words 12..24`, `--scope`, `--show-mnemonic`, `--cache-in-keychain`, `--network` |
| `moonproof wallet import <NAME>` | Import a wallet from mnemonic, seed hex, file, or Ledger hardware ref. | `--from mnemonic\|seed-hex\|file\|hardware`, `--file`, `--hardware ledger`, `--scope`, `--cache-in-keychain` |
| `moonproof wallet use <NAME>` | Set `[wallet] default_wallet` for subsequent commands. | `--scope user\|project` |
| `moonproof wallet list` | List encrypted keystores across project and/or user scopes. | `--scope project\|user\|both`, `--format table\|json` |
| `moonproof wallet show <NAME>` | Display addresses, metadata, and lock state for a wallet. | `--format table\|json` |
| `moonproof wallet rename <OLD> <NEW>` | Rename a wallet and re-encrypt under the new name's AAD. | None |
| `moonproof wallet delete <NAME>` | Remove an encrypted keystore file from disk. | `--confirm` |
| `moonproof wallet unlock <NAME>` | Decrypt a keystore and optionally cache the 64-byte seed in the OS keychain. | `--cache-in-keychain`, `--ttl <DURATION>` |
| `moonproof wallet lock <NAME>` | Purge a cached seed unlock from the OS keychain. | None |
| `moonproof wallet account <SUB>` | Manage named `[accounts.*]` aliases (`add`, `list`, `show`, `remove`). | `--mnemonic`, `--mnemonic-env`, `--wallet`, `--scope`, `--show-resolution` |

### Inspection & sync commands

| Command | Purpose | Key Flags |
| --- | --- | --- |
| `moonproof wallet address` | Print Bech32m addresses for the active or chosen wallet. | `--wallet`, `--role night\|dust\|shielded\|all` |
| `moonproof wallet export-pubkeys <NAME>` | Print public keys and addresses without unlocking the vault. | `--format bech32\|hex\|json` |
| `moonproof wallet balance` | Sync and print NIGHT, DUST, and shielded token balances. | `--wallet`, `--network` |
| `moonproof wallet coins` | List shielded coins (`nonce`, `color`, `value`, `mt_index`). | `--wallet`, `--token`, `--network`, `--include-spent` |
| `moonproof wallet sync` | Resume sync against the indexer and persist a disk snapshot. | `--wallet`, `--network`, `--watch`, `--interval 30s` |
| `moonproof wallet pending` | List pending and finalized submissions recorded in disk state. | `--wallet`, `--network`, `--only-pending` |
| `moonproof wallet history` | List transaction history entries recorded by prior submissions. | `--wallet`, `--network` |

### Transfers & DUST commands

| Command | Purpose | Key Flags |
| --- | --- | --- |
| `moonproof wallet transfer <ADDR> <AMOUNT>` | Build, prove, sign, and submit a token transfer (atomic units). | `--token NIGHT\|dust\|<hex>`, `--memo`, `--wait submitted\|in-block\|finalized`, `--wallet` |
| `moonproof wallet register-dust` | Register unregistered NIGHT UTXOs for DUST generation. | `--wallet`, `--no-wait` |
| `moonproof wallet deregister-dust` | Deregister NIGHT UTXOs so they stop generating DUST. | `--wallet`, `--no-wait` |

### Signing & maintenance commands

| Command | Purpose | Key Flags |
| --- | --- | --- |
| `moonproof wallet sign <MSG>` | Sign an off-chain message with the wallet's signing key. | `--encoding text\|hex\|base64\|file`, `--wallet` |
| `moonproof wallet verify <MSG>` | Verify an off-chain signature (`schnorr_bip340` or `ecdsa_secp256k1_sha256`). | `--signature`, `--verifying-key`, `--encoding`, `--scheme` |
| `moonproof wallet rotate-password <NAME>` | Re-encrypt a keystore under a new password (invalidates keychain cache). | None |
| `moonproof wallet export-seed <NAME>` | Print the raw 64-byte seed in hex (handle offline). | `--confirm` (required) |
| `moonproof wallet migrate <NAME>` | Re-encrypt a keystore under the current default Argon2id parameters. | None |
| `moonproof wallet verify-file <NAME>` | Verify AAD layout and `checksum_sha256` without decrypting. | None |
| `moonproof wallet path <NAME>` | Print the resolved on-disk path of a keystore file. | None |

### Headless HTTP server command

| Command | Purpose | Key Flags |
| --- | --- | --- |
| `moonproof wallet serve` | Run the continuously synced JSON HTTP wallet host (`127.0.0.1:6310`). | `--wallet`, `--network`, `--bind`, `--token`, `--sync-interval` |

## Named project accounts (`[accounts.*]`)

Declare reusable simulator, test, and faucet accounts in `moonproof.toml` via `moonproof wallet account`:

```bash title="Shell"
moonproof wallet account add alice --mnemonic-env ALICE_MNEMONIC
moonproof wallet account add deployer --wallet dev
moonproof wallet account list --show-resolution
```

## Built-in network presets & Blockfrost credentials

Moonproof ships **five** built-in network presets in `crates/wallet/src/session/presets.rs`:

| Preset | Network ID | Node WebSocket | Indexer HTTP | Proof Server Default | Auth Required |
| --- | --- | --- | --- | --- | --- |
| `localdev` (alias `undeployed`) | `Undeployed` | `ws://127.0.0.1:9944` | `http://127.0.0.1:8088/api/v4/graphql` | `http://127.0.0.1:6300` (local) | None |
| `localdev-emulator` | `Undeployed` | `ws://10.0.2.2:9944` | `http://10.0.2.2:8088/api/v4/graphql` | `http://10.0.2.2:6300` (local) | None |
| `preview` | `Preview` | `wss://rpc.preview.midnight.network` | `https://indexer.preview.midnight.network/api/v4/graphql` | `http://127.0.0.1:6300` (remote: `proof-server.preview.midnight.network`) | None |
| `preprod` | `PreProd` | `wss://rpc.midnight-preprod.blockfrost.io` | `https://midnight-preprod.blockfrost.io/api/v0` | `http://127.0.0.1:6300` (remote: `proof-server.preprod.midnight.network`) | **Blockfrost Project ID** |
| `mainnet` | `MainNet` | `wss://rpc.midnight-mainnet.blockfrost.io` | `https://midnight-mainnet.blockfrost.io/api/v0` | `http://127.0.0.1:6300` (no remote proof server) | **Blockfrost Project ID** |

Use `localdev-emulator` when running the Flutter wallet inside an Android emulator against a `moonproof dev start` harness on your host machine (`10.0.2.2` maps to host loopback).

### Setting Blockfrost credentials for `preprod` and `mainnet`

`preprod` and `mainnet` endpoints are hosted by Blockfrost and require a Blockfrost project ID on every HTTP and WebSocket request. Moonproof reads credentials exclusively from environment variables so API keys never land in a committed `moonproof.toml`.

Set per-network variables (`BLOCKFROST_PROJECT_ID_PREPROD` for `preprod` and `BLOCKFROST_PROJECT_ID_MAINNET` for `mainnet`), which take precedence, or set `BLOCKFROST_PROJECT_ID` as a fallback.

```bash title="Shell"
# Separate keys per network (recommended)
export BLOCKFROST_PROJECT_ID_PREPROD="your-preprod-project-id"
export BLOCKFROST_PROJECT_ID_MAINNET="your-mainnet-project-id"

# Inspect presets and switch active default network
moonproof network list
moonproof network use preprod
moonproof network use localdev
```

## Unified `moonproof faucet`

`moonproof faucet` inspects the active network's `network_id` and selects the right funding flow automatically:

| Network | Faucet Behavior |
| --- | --- |
| `localdev` (`Undeployed`) | Transfers from the local genesis mint seed (default `50,000 NIGHT` = `50,000,000,000` STARs) and automatically registers DUST for `--wallet`, `--account`, or `--batch`. When targeting a raw `--address`, NIGHT is sent without DUST registration because the CLI does not hold the recipient's key. |
| `preview` / `preprod` | Prints the public testnet faucet URL (`https://faucet.preview.midnight.network/` or `https://faucet.preprod.midnight.network/`) for manual browser completion, then polls the indexer until funds arrive (`--timeout 180` default, or `--no-wait`). |
| `mainnet` | Refuses with an explicit error. |

```bash title="Shell"
# Localdev: fund a keystore wallet (50,000 NIGHT + auto-DUST)
moonproof faucet --wallet dev

# Localdev: fund a single project account or raw Bech32m address
moonproof faucet --account alice
moonproof faucet --address mn_addr_undeployed1... --amount 10000000000

# Localdev: batch-fund the first N accounts in [accounts.*] (default 3, max 10)
moonproof faucet --batch --count 5

# Public testnet: print faucet link and wait for funds to arrive
moonproof faucet --address mn_addr_preview1... --network preview --timeout 180
```

## Local devnet management (`moonproof dev`)

Manage the local Docker Midnight harness (node, indexer, and optional proof server) with `moonproof dev`:

```bash title="Shell"
# Start the local devnet (default ledger generation)
moonproof dev start

# Skip the ~2 GiB proof-server container (use in-process proving or `moonproof prove serve`)
moonproof dev start --no-proof-server

# Pin ledger generation 8 (mainnet) or 9 (release candidate)
moonproof dev start --ledger 8
moonproof dev start --ledger 9

# Inspect status, stream service logs, wipe volumes, or full reset
moonproof dev status
moonproof dev logs node --follow --tail 200
moonproof dev stop --volumes
moonproof dev reset
```

## Mainnet safety guardrails

Irreversible mainnet operations (deployments, transfers, circuit calls) default to `finalized` submission waits and prompt for interactive `[y/N]` confirmation before broadcasting. For non-interactive automation on mainnet, pass `--yes` (`-y`) or export `MOONPROOF_ASSUME_YES=1`.

## Deep-dive wallet guides

Explore each part of the Moonproof wallet stack in detail:

- [Wallet SDK, Shadow DOM UI & React](/wallet/web-and-react): `@moonproof/wallet`, `@moonproof/wallet-ui`, `@moonproof/react`, and `@moonproof/midnight-js-provider`.
- [HTTP Wallet Server](/wallet/wallet-server): Headless `moonproof wallet serve` and `moonproof-wallet-server` JSON API for backend services.
- [Desktop/Mobile App & Chrome Extension](/wallet/desktop-mobile-and-extension): Native 5-platform Flutter vault and zero-key MV3 browser companion.
- [Dart & Flutter SDK](/sdks/dart-flutter): Embedding Moonproof's Rust wallet and contract bindings in custom Flutter apps.
