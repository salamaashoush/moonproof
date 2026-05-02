# Path B — loopback dApp

dApp talks to the running Moonproof Wallet over loopback HTTP
(`127.0.0.1:6301`). Demonstrates the full connect → read → sign →
makeTransfer → submitTransaction flow.

## Run

```bash
# 1. Start the wallet app (in another terminal):
scripts/wallet-dev.sh
# 2. Unlock a wallet inside the app (the dApp bridge mounts on
#    the active session).
# 3. Run the example:
cd examples/loopback-dapp
bun install
bun run start
```

For each privileged call the wallet pops an `ApprovalSheet`.
Tap **Approve** to continue. **Reject** propagates to the dApp as
`Moonproof rpc -32001: User rejected the request`.

## Environment

- `MOONPROOF_DEMO_RECIPIENT` — bech32 address. When set, the
  example exercises `makeTransfer` (build) + `submitTransaction`.
  When unset, it stops before any privileged write.

## What you'll see in the wallet UI

| Step          | Wallet shows                                      |
|---------------|---------------------------------------------------|
| connect       | First-use approval for the dApp's origin          |
| getUnshieldedAddress / getUnshieldedBalances | First-use approval per method |
| signData      | Approval sheet w/ payload preview                 |
| makeTransfer  | Approval sheet w/ amount + recipient summary      |
| submitTransaction | Approval sheet w/ truncated tx hex            |
