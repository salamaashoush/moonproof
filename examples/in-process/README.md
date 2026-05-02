# Path A — in-process dApp on `@moonproof/sdk`

Demonstrates the embed-the-wallet pattern: the dApp depends on
`@moonproof/sdk` + `@moonproof/native-wallet` directly. No external
wallet process, no IPC. Best fit for backend services, CLI tools,
batch scripts.

## Run

```bash
cd examples/in-process
bun install
bun run start
```

## What it shows

1. HD derivation from a mnemonic (`HdWallet.fromMnemonic`).
2. Deriving addresses + signing keys for a network
   (`FundedTestWallet.fromHexSeed`).
3. `signData` — Schnorr signing of arbitrary bytes, matching
   `@midnight-ntwrk/dapp-connector-api`'s `signData` contract.
4. Local prover initialization via `@moonproof/sdk`'s
   `localProvingProvider`.

The end-to-end prove + submit flow against a live network lives in
`examples/loopback-dapp` — that example talks to a running wallet
through the loopback bridge.
