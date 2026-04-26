# @moonproof/native-wallet

Native NAPI-RS bindings for [`moonproof-wallet`](../../crates/wallet) — BIP32/BIP44
hierarchical deterministic wallet derivation, address types, and key
material handling for the Midnight blockchain.

## Surface

- `HDWallet` — BIP32/BIP44 derivation with support for BIP39 mnemonics
  and raw seeds. Mirrors the layering of `moonproof_wallet::hd::HDWallet`.
- `Role` — derivation role enum (`NightExternal`, `NightInternal`, `Dust`,
  `Zswap`, `Metadata`).
- `NetworkId` — `Undeployed` / `DevNet` / `TestNet` / `MainNet`.
- `encodeUnshieldedAddress(ownerBytes, network)` — Bech32m encoding for
  unshielded addresses.
- `decodeUnshieldedAddress(encoded)` — round-trip back to the 32-byte payload.
- `encodeShieldedAddress(coinPublicKey, encryptionPublicKey, network)` —
  Bech32m encoding for shielded `mn_shield-addr_<network>...` addresses.

The full `moonproof-wallet` surface (sub-wallet state machines, facade
composition, balancer, etc.) is exposed through the UniFFI binding in
[`crates/ffi-uniffi`](../../crates/ffi-uniffi). This NAPI-RS package
intentionally targets the read-only / key-material-only flows that
don't need a live chain or proving provider.

## Install

```sh
npm install @moonproof/native-wallet
# or
bun add @moonproof/native-wallet
```

## Usage

```typescript
import { HDWallet, Role, NetworkId, encodeUnshieldedAddress } from '@moonproof/native-wallet';

const wallet = HDWallet.fromMnemonic(
  'abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about',
);

// Derive m/44'/2400'/0'/NightExternal/0
const sk = wallet.derive(0, Role.NightExternal, 0);

// Bech32m address for an unshielded transfer recipient
const ownerBytes = Buffer.from('aa'.repeat(32), 'hex');
const address = encodeUnshieldedAddress(ownerBytes, NetworkId.TestNet);
console.log(address); // mn_shield-addr_test1q...
```

## Build

```sh
cd packages/native-wallet
bun run build           # native cdylib for host target
bun run build:wasm      # wasm32-wasip1-threads
```

## License

MIT
