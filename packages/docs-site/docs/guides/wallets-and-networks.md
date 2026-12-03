---
title: Wallets, Faucet & Networks
description: Manage encrypted Rust keystores, OS keychain caching, unified local/testnet faucets, Midnight networks, and the universal web/mobile wallet stack.
---

# Wallets, Faucet & Networks

Moonproof pairs a native Rust CLI wallet (`moonproof-wallet` + `moonproof-keystore`) with a universal web, React, Chrome extension, and Flutter wallet stack for Midnight dApps. All wallet layers support unshielded NIGHT, shielded ZSwap assets, and DUST fee generation with explicit mainnet safety guardrails.

## Encrypted CLI keystores & OS keychain

CLI keystores are encrypted at rest with **Argon2id + AES-256-GCM**. Unlocked passphrases can be cached in your OS keychain (macOS Keychain Access, Linux Secret Service, Windows Credential Manager); pass `--no-keychain` or set `MOONPROOF_WALLET_PASSWORD` in headless CI.

```bash title="Shell"
# Create a new HD wallet (prompts for encryption password)
moonproof wallet new dev

# Import an existing mnemonic or seed
moonproof wallet import deployer --from mnemonic

# Set the active default wallet (user-scoped by default)
moonproof wallet use dev

# Show NIGHT unshielded, shielded, and DUST addresses and public keys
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

Declare reusable simulator, script, and CLI accounts in `moonproof.toml` or manage them via `moonproof wallet account`:

```bash title="Shell"
moonproof wallet account add alice --mnemonic-env ALICE_MNEMONIC
moonproof wallet account add deployer --wallet dev
moonproof wallet account list
```

Every declared account is accessible by name in simulator tests, scripts, and `moonproof faucet`.

## Unified `moonproof faucet`

`moonproof faucet` selects its funding backend automatically from the active network's `chain_kind`:

- **`localdev` (`undeployed`):** Mints NIGHT directly from the genesis seed and automatically registers DUST for immediate contract deployments.
- **`preview` / `preprod`:** Prints the public Midnight testnet faucet Cloudflare Turnstile browser URL and recipient address for manual completion in your browser, then polls the indexer until funds land (configure with `--no-wait` or `--timeout <SECS>`).
- **`mainnet`:** Refuses with an explicit error.

```bash title="Shell"
# Localdev: fund a keystore wallet (50,000 NIGHT + auto-DUST registration)
moonproof faucet --wallet dev

# Localdev: fund a named project account or raw Bech32m address
moonproof faucet --account alice
moonproof faucet --address mn_addr_undeployed1...

# Testnet: request a public faucet drip on preview or preprod
moonproof faucet --address mn_addr_preview1... --network preview
```

## Managing networks & local devnet

```bash title="Shell"
# Inspect built-in presets (localdev, preview, preprod, mainnet) and custom networks
moonproof network list

# Switch the active default network
moonproof network use preview
moonproof network use localdev

# Manage the local Docker Midnight devnet (node + indexer + proof server)
moonproof dev start
moonproof dev status
moonproof dev logs node
moonproof dev stop
```

## Mainnet safety guardrails

Irreversible mainnet actions (deployments, transfers, circuit calls) prompt for interactive `[y/N]` confirmation by default. For non-interactive mainnet automation, pass `--yes` (`-y`) or set `MOONPROOF_ASSUME_YES=1`.

## Universal Web & Mobile Wallet Stack

For browser dApps, desktop companions, and mobile apps, Moonproof ships a modular wallet stack built around CAIP-372 `window.midnight` discovery and zero-Node transports:

| Package / Target | Purpose |
| --- | --- |
| **`@moonproof/wallet`** | Headless Midnight wallet protocol with zero `node:*` imports (works in browsers, Web Workers, Deno, Bun, and Node). Implements CAIP-372 `window.midnight` provider discovery, `MidnightWalletRegistry`, built-in adapters (Moonproof, Lace, Eternl, Gero, Ctrl), and automatic transport selection (`injected` -> `loopback` -> `deep-link` / Universal QR). |
| **`@moonproof/wallet-ui`** | Framework-agnostic connect modal, wallet picker, and account popover rendered inside an isolated Shadow DOM so host CSS never collides with wallet controls. |
| **`@moonproof/react`** | React provider (`MoonproofProvider`), hooks (`useMoonproof`, `useWallet`, `useWallets`, `useBalances`), and drop-in `ConnectButton` and `ConnectModal` components backed by `@moonproof/wallet` and `@moonproof/wallet-ui`. |
| **`@moonproof/extension`** | Zero-key Chrome MV3 companion extension that injects CAIP-372 `window.midnight`, bridges browser tabs to Moonproof Desktop/Mobile without storing private keys in the browser, and provides universal Midnight address autofill. |
| **Flutter Wallet (`crates/flutter-sdk`, `apps/moonproof_wallet`)** | Native Dart/Flutter bindings over Rust `moonproof-wallet` and `moonproof-keystore` powering iOS, Android, macOS, Linux, and Windows wallet apps. See the [Dart & Flutter SDK guide](/sdks/dart-flutter). |

### Connecting a React dApp

```tsx title="src/App.tsx"
import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletStatus() {
  const { isConnected, address } = useWallet();
  const { night, dust } = useBalances();

  if (!isConnected) return <ConnectButton />;
  return (
    <div>
      <p>Address: {address}</p>
      <p>NIGHT: {night.toString()} · DUST: {dust.toString()}</p>
    </div>
  );
}

export function App() {
  return (
    <MoonproofProvider>
      <WalletStatus />
    </MoonproofProvider>
  );
}
```
