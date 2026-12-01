# Wallets, Faucet & Networks

Moonproof includes a native Rust Midnight wallet (`moonproof-wallet`) with encrypted keystores (`moonproof-keystore`), OS keychain caching, unshielded + shielded + DUST sub-wallets, and mainnet safety guardrails.

## Encrypted keystores & OS keychain

Keystores are encrypted at rest with **Argon2id + AES-256-GCM**. Once unlocked, passphrases can optionally be cached in your OS keychain (macOS Keychain Access, Linux Secret Service, Windows Credential Manager); pass `--no-keychain` or set `MOONPROOF_WALLET_PASSWORD` in headless CI environments.

```bash
# Create a new HD wallet (prompts for encryption password)
moonproof wallet new dev

# Import an existing mnemonic or seed
moonproof wallet import deployer --from mnemonic

# Set the active default wallet (user-scoped by default)
moonproof wallet use dev

# Show addresses (NIGHT unshielded, shielded, DUST) and public keys
moonproof wallet address --wallet dev
moonproof wallet export-pubkeys dev --format hex

# Sync and inspect balances (NIGHT + DUST)
moonproof wallet sync --wallet dev
moonproof wallet balance --wallet dev

# Register unshielded NIGHT UTXOs to generate DUST for transaction fees
moonproof wallet register-dust --wallet dev

# Transfer NIGHT or sign arbitrary data
moonproof wallet transfer <recipient-address> 100 --wallet dev
moonproof wallet sign "hello midnight" --wallet dev
```

## Named project accounts (`[accounts.*]`)

Declare reusable test/script accounts in `moonproof.toml` or manage them with `moonproof wallet account`:

```bash
moonproof wallet account add alice --mnemonic-env ALICE_MNEMONIC
moonproof wallet account add deployer --wallet dev
moonproof wallet account list
```

Every account is available by name in simulator tests (`bob`, `alice`, etc.), scripts, and `moonproof faucet`.

## Unified `moonproof faucet`

`moonproof faucet` automatically routes based on the active network's `chain_kind`:

- **On `localdev` (`undeployed`):** Mints NIGHT directly from the genesis seed and automatically registers DUST for immediate contract deployments.
- **On `preview` / `preprod`:** Talks to the public Midnight faucet API (prints the browser Turnstile URL and accepts `--captcha <TOKEN>` when required, then polls the indexer until funds arrive).
- **On `mainnet`:** Refuses with a clear error.

```bash
# Localdev: fund a keystore wallet (50,000 NIGHT + auto-DUST registration)
moonproof faucet --wallet dev

# Localdev: fund a named project account or raw Bech32m address
moonproof faucet --account alice
moonproof faucet mn_addr_undeployed1...

# Testnet: request a public faucet drip on preview or preprod
moonproof faucet mn_addr_preview1... --network preview
```

## Managing networks & local devnet

```bash
# Inspect built-in and custom networks
moonproof network list

# Switch your active default network
moonproof network use preview
moonproof network use localdev

# Manage the local Docker Midnight devnet (node + indexer + proof-server)
moonproof dev start
moonproof dev status
moonproof dev logs node
moonproof dev stop
```

## Mainnet safety guardrails

Irreversible mainnet operations (deployments, transfers, circuit calls) require explicit interactive `[y/N]` confirmation by default. For non-interactive automation against mainnet, pass `--yes` (`-y`) or set `MOONPROOF_ASSUME_YES=1`.
