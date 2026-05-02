# Building dApps on Moonproof

Moonproof exposes two distinct integration paths for application
authors. Pick based on whether your app **embeds** the wallet or
**talks to a separate wallet process**.

## TL;DR — which path do I want?

| If you are building… | Path | Why |
|----------------------|------|-----|
| A backend service / bot / hosted app that owns its keys | **A: in-process SDK** | Smallest moving parts; no separate wallet UI. |
| A CLI tool / batch script that holds keys for the run | **A: in-process SDK** | Same. |
| A browser dApp that wants the user's existing Moonproof Wallet | **B: dApp connector via `@moonproof/sdk`** (or `@moonproof/midnight-js-provider` for midnight-js dApps) | User keeps custody; wallet pops approval modals; works on every Moonproof platform. |
| A native mobile / desktop dApp that calls out to the user's wallet | **B: dApp connector** | Same — uses deep-link transport when loopback isn't available. |

> Don't mix. If your app embeds the wallet (Path A) it owns the
> keys; never delegate the same calls to an external wallet process.

## Path A — embed Moonproof in your app

Your app links the moonproof core directly. The "wallet" is a
library inside your binary; there is no separate UI.

### TypeScript / Bun / Node

```ts
import {
  MoonproofProver,
  localProvingProvider,
  localProofProvider,
} from "@moonproof/sdk";

// Build proofs locally — no external proof server.
const proofProvider = await localProofProvider({});
const tx = await proofProvider.proveTx(unprovenTx);
```

For the wallet half — HD derivation, addresses, signing — depend
on `@moonproof/native-wallet`:

```ts
import { HdWallet } from "@moonproof/native-wallet";

const hd = HdWallet.fromMnemonic("abandon …");
const account = hd.account(0);
// Sign with `account.signingKey`, derive addresses, etc.
```

### Swift / Kotlin / Python / Ruby / C# / Go

UniFFI bindings live under `crates/ffi-uniffi`. Each language gets
the same surface generated from the Rust trait. See
`tests/bindings/<lang>/` for working examples.

### Same-process Rust

Depend on `moonproof-wallet` + `moonproof-prover` from the
workspace. The CLI binary in `crates/cli` is the canonical example.

### When NOT to use Path A

- Your users want to keep their keys in **their** Moonproof Wallet
  app, not your app.
- You're building a public-facing dApp on the Midnight ecosystem
  and want the standard `connect → makeTransfer → submit` UX.
- You can't safely store the user's keys in your process.

In any of those cases, use Path B.

## Path B — talk to the user's Moonproof Wallet

Your dApp imports `@moonproof/sdk`'s `connectWallet()`. The SDK
auto-selects the best transport at runtime:

1. **Loopback HTTP** — wallet is running on the same machine and
   the bridge listens on `127.0.0.1:6301`. Best UX (background
   approval modal, no app-switch).
2. **Deep link** — `moonproof://rpc?…` URL handed to the OS,
   which launches the wallet. Works on mobile + desktop. Heavier
   UX (each call yanks the user to the wallet and back via a
   callback URL).

### Quick start

```ts
import { connectWallet } from "@moonproof/sdk";

const wallet = await connectWallet({
  origin: "https://my-dapp.com",
  networkId: "undeployed",
  // Required for the deep-link fallback. Mount a route at this
  // URL that calls `DeepLinkTransport.handleCallback(url)` with
  // the incoming URL.
  deepLinkCallback: "https://my-dapp.com/wallet-callback",
});

const { unshieldedAddress } = await wallet.getUnshieldedAddress();
const { tx } = await wallet.makeTransfer([
  {
    kind: "unshielded",
    type: "0000000000000000000000000000000000000000000000000000000000000000",
    value: 1_000_000n, // 1 NIGHT (6 decimals)
    recipient: "mn_addr_undeployed1…",
  },
]);
await wallet.submitTransaction(tx);
```

### Deep-link callback handler

Your dApp must mount a route the wallet can redirect to:

```ts
// e.g. /wallet-callback page
import { DeepLinkTransport } from "@moonproof/sdk";

if (typeof window !== "undefined") {
  DeepLinkTransport.handleCallback(window.location.href);
}
```

The handler resolves the in-flight `connectWallet`-returned Promise
matching the URL's `id`. After it runs, your app can route the user
back to the page they came from.

### midnight-js dApps

If you already wrote against `@midnight-ntwrk/dapp-connector-api`,
use the compatibility shim:

```ts
import { moonproofMidnightProvider } from "@moonproof/midnight-js-provider";

const initial = await moonproofMidnightProvider({
  deepLinkCallback: "https://my-dapp.com/wallet-callback",
});
const api = await initial.connect("undeployed");
const { unshieldedAddress } = await api.getUnshieldedAddress();
```

The shim returns objects with the **exact same** field names and
method signatures `@midnight-ntwrk/dapp-connector-api` v4 expects.
Drop-in over `window.midnight['lace-mn']` (or whichever wallet you
detected before).

### Browser-extension companion (post-v1)

Browser dApps using midnight-js's `window.midnight['…']` injection
require a **companion browser extension** to bridge that injection
into Moonproof's loopback HTTP. The extension is tracked as a v1.x
follow-up. Without it, browser dApps must use
`@moonproof/midnight-js-provider` directly (Path B above).

## Architecture reference

See [`docs/adrs/0002-dapp-connectivity.md`](./adrs/0002-dapp-connectivity.md)
for the full design — three transports, single approval pump, security
properties.
