# midnight-js compatibility — dApp via `@moonproof/midnight-js-provider`

Demonstrates that an existing midnight-js dApp written against
`@midnight-ntwrk/dapp-connector-api` works against the Moonproof
Wallet by swapping the provider import.

## Run

```bash
# Wallet app running + unlocked, then:
cd examples/midnight-js-dapp
bun install
bun run start
```

The dApp code uses `InitialAPI.connect(networkId)` followed by
`ConnectedAPI` calls — same method names + signatures the standard
Lace / Midnight browser extension provides. The shim transparently
routes through Moonproof's loopback bridge.

## Migrate an existing midnight-js dApp

Swap the wallet detection logic:

```diff
- const wallet = window.midnight?.["lace-mn"];
- const api = await wallet.connect("undeployed");
+ import { moonproofMidnightProvider } from "@moonproof/midnight-js-provider";
+ const initial = await moonproofMidnightProvider({
+   origin: window.location.origin,
+   forceTransport: "loopback",
+ });
+ const api = await initial.connect("undeployed");
```

The rest of the dApp (every `api.makeTransfer(...)`, `api.signData(...)`,
`api.submitTransaction(...)` call) stays unchanged.
