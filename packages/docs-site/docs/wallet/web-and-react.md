---
title: Wallet SDK, Shadow DOM UI & React
description: Connect Midnight web dApps with @moonproof/wallet, isolated Shadow DOM components in @moonproof/wallet-ui, React 18+ hooks in @moonproof/react, and @moonproof/midnight-js-provider.
---

# Wallet SDK, Shadow DOM UI & React

Moonproof splits browser and web wallet integration into four modular packages. You can use the headless protocol layer directly, mount framework-agnostic Shadow DOM dialogs in any frontend, or wire up React 18+ hooks and drop-in components.

## Package overview

| Package | Role | Key Exports |
| --- | --- | --- |
| **`@moonproof/wallet`** | Zero-`node:*` headless protocol, CAIP-372 discovery, wallet registry, and transports | `connectWallet`, `MidnightWalletRegistry`, `builtinMidnightWallets`, `discoverMidnightProviders`, `announceMidnightProvider`, `createUniversalPairingSession` |
| **`@moonproof/wallet-ui`** | Framework-agnostic open Shadow DOM UI mounters and Barq JSX components | `mountConnectDialog`, `mountAccountPicker`, `WALLET_THEME_PRESETS`, `createWalletTheme`, `buildWalletThemeCss`, `ConnectDialog`, `AccountPicker` |
| **`@moonproof/react`** | React 18+ context provider, reactive hooks, and drop-in components | `MoonproofProvider`, `useWallet`, `useWallets`, `useBalances`, `useMoonproof`, `ConnectButton`, `ConnectModal` |
| **`@moonproof/midnight-js-provider`** | CAIP-372 v4.1.0 connector shim for existing Midnight.js apps | `moonproofMidnightProvider`, `connectedAPI`, `installWindowMidnight`, `API_VERSION` |

## `@moonproof/wallet`: headless protocol & CAIP-372

`@moonproof/wallet` has zero `node:*` imports and runs on standard Web APIs in browsers, Web Workers, Deno, Bun, and Node.js.

```mermaid
flowchart LR
  DAPP["dApp\n(@moonproof/react or\n@moonproof/wallet-ui)"]
  REG["MidnightWalletRegistry\n(CAIP-372 Discovery &\nDEFAULT_READ_HINTS)"]

  subgraph Transports ["Wallet Transports"]
    direction TB
    T_INJ["Injected\nwindow.midnight"]
    T_LOOP["Loopback\n127.0.0.1:6301"]
    T_QR["DeepLink & Universal QR\nmoonproof://pair"]
  end

  subgraph Wallets ["9 Built-In Midnight Wallets"]
    direction TB
    W_EXT["7 Injected Extensions\nMoonproof · Lace Midnight · 1AM\nGero · Eternl · NuFi · Ctrl"]
    W_DESK["Moonproof Desktop\nNative Rust Bridge"]
    W_MOB["Moonproof Mobile / QR\nDesktop-to-Mobile & Deep Link"]
  end

  DAPP --> REG
  REG --> T_INJ --> W_EXT
  REG --> T_LOOP --> W_DESK
  REG --> T_QR --> W_MOB

  class DAPP mpIndigo
  class REG mpTeal
  class T_INJ,T_LOOP,T_QR mpViolet
  class W_EXT,W_DESK,W_MOB mpSlate
```

### Automatic transport selection (`connectWallet`)

Calling `connectWallet(opts)` picks the first available transport in order:

1. `injected` opens a CAIP-372 extension on `window.midnight` (optionally filtered with `opts.injectedKey`, such as `"moonproof"` or `"mnLace"`).
2. `loopback` probes Moonproof Desktop at `http://127.0.0.1:6301/healthz` (overridable via `opts.loopbackUrl`) and sends JSON-RPC to `/rpc`.
3. `deep-link` opens `moonproof://rpc?...` URLs when `opts.deepLinkCallback` is set and resolves pending promises when the callback route invokes `DeepLinkTransport.handleCallback(url)`.

Pass `forceTransport: "injected" | "loopback" | "deep-link"` to skip probing and pin a single transport. Note that in-process Node N-API wallets live in `@moonproof/sdk`, not `@moonproof/wallet`.

```ts title="src/wallet-transport.ts"
import { connectWallet } from "@moonproof/wallet";

const transport = await connectWallet({
  networkId: "preprod",
  deepLinkCallback: "https://app.example.com/wallet-callback",
});

const { unshieldedAddress } = await transport.getUnshieldedAddress();
const { balance, cap } = await transport.getDustBalance();
console.log(unshieldedAddress, balance, cap);
```

### CAIP-372 discovery and permission batching

`@moonproof/wallet` implements both static `window.midnight` inspection and dynamic event discovery:

- `MIDNIGHT_REQUEST_PROVIDER_EVENT` (`"midnight:requestProvider"`): Dispatched by dApps to query providers that register asynchronously.
- `MIDNIGHT_ANNOUNCE_PROVIDER_EVENT` (`"midnight:announceProvider"`): Dispatched by wallets carrying `{ key, provider }`.
- `discoverMidnightProviders(onProvider, targetWindow?)`: Scans existing `window.midnight` entries, subscribes to announcement events, and returns a cleanup function.
- `announceMidnightProvider(key, provider, options?)`: Installs a provider on `window.midnight[key]` (unless `installGlobal: false`) and responds to discovery requests.
- `DEFAULT_READ_HINTS`: Batches the six read-only methods (`getUnshieldedAddress`, `getShieldedAddresses`, `getDustAddress`, `getUnshieldedBalances`, `getShieldedBalances`, `getDustBalance`) via `hintUsage()` during connection so wallets display a single approval prompt.

### Built-in wallet adapters (`builtinMidnightWallets`)

`builtinMidnightWallets(targetWindow?)` returns nine curated adapters covering the Midnight wallet ecosystem:

| Adapter ID | Name | Kind | RDNS | Detection Target |
| --- | --- | --- | --- | --- |
| `moonproof` | Moonproof Extension | `injected` | `com.moonproof.wallet` | `window.midnight.moonproof` |
| `moonproof-desktop` | Moonproof Desktop | `loopback` | `com.moonproof.wallet.desktop` | `http://127.0.0.1:6301/healthz` |
| `moonproof-mobile` | Moonproof Mobile / QR | `universal` | `com.moonproof.wallet.mobile` | Always available (`moonproof://pair`) |
| `mnLace` | Lace Midnight | `injected` | `io.lace.midnight` | `window.midnight.mnLace` / `lace-mn` / `lace` |
| `1am` | 1AM Wallet | `injected` | `io.1am.wallet` | `window.midnight["1am"]` / `oneam` / `mn1am` |
| `gero` | GeroWallet | `injected` | `io.gerowallet` | `window.midnight.gero` / `gerowallet` / `mnGero` |
| `eternl` | Eternl | `injected` | `io.eternl` | `window.midnight.eternl` / `mnEternl` |
| `nufi` | NuFi | `injected` | `fi.nu` | `window.midnight.nufi` / `mnNufi` |
| `ctrl` | Ctrl Wallet | `injected` | `xyz.ctrl` | `window.midnight.ctrl` / `xdefi` / `mnCtrl` |

Any other wallet that announces itself on `window.midnight` is wrapped automatically with `injectedWalletAdapter()`.

### `MidnightWalletRegistry` lifecycle and formatting

`MidnightWalletRegistry` manages discovery, connection state (`"disconnected" | "connecting" | "connected"`), cached addresses and balances, and change notifications. By default it persists the last connected wallet ID in `localStorage` under `"moonproof:wallet:v1"` (customizable via `storage` and `storageKey` options).

| Method | Behavior |
| --- | --- |
| `detect()` | Probes every registered and discovered adapter in parallel, returning `{ wallet, available }[]`. |
| `connect(walletId, networkId, opts?)` | Connects the adapter, loads configuration, addresses, and balances, persists `walletId`, and notifies listeners. |
| `cancelConnect()` | Increments the internal connect epoch and invokes the adapter's optional `cancelConnect()` hook to abort a slow sync. |
| `refresh()` | Re-fetches configuration, addresses, and balances from the active transport. |
| `reconnect(networkId)` | Reads `lastWalletId` from storage, checks `detect()`, and reconnects if available. |
| `disconnect()` | Clears active state and storage, notifies listeners, and closes the transport. |
| `onChange(listener)` | Subscribes to every state transition and returns an unsubscribe callback. |

Two formatting helpers convert atomic balances into display strings:

- `formatNightAmount(raw, networkId?)`: Divides live-network balances by `1e6` (STARs per NIGHT) with compact `K` and `M` suffixes. On `"simulator"`, prints raw units.
- `formatDustAmount(raw, networkId?)`: Divides live-network balances by `1e15` (SPECKs per DUST) with compact `K`, `M`, and `B` suffixes. On `"simulator"`, prints raw units.

### Universal QR pairing

`createUniversalPairingSession({ networkId, origin?, relayUrl? })` generates an ephemeral 16-byte `sessionId`, a 32-byte `publicKeyHex`, and a `moonproof://pair?v=1&session=...&pk=...&relay=...&network=...&origin=...` URI. The `moonproof-mobile` adapter uses this session to render a scannable QR code for desktop-to-mobile handoff or a direct deep link on mobile browsers.

### `MoonproofWalletAPI` v4.1.0 method surface

Every `WalletTransport` implements `MoonproofWalletAPI`, matching `@midnight-ntwrk/dapp-connector-api` v4.1.0. Privileged methods prompt the user in the wallet before resolving.

| Method | Category | Parameters | Returns |
| --- | --- | --- | --- |
| `getConfiguration()` | Metadata | None | `ConnectedConfiguration` (`indexerUri`, `indexerWsUri`, `proverServerUri?`, `substrateNodeUri`, `networkId`) |
| `getConnectionStatus()` | Metadata | None | `{ status: "connected", networkId } \| { status: "disconnected" }` |
| `hintUsage(methodNames)` | Metadata | `WalletMethodName[]` | `Promise<void>` |
| `getUnshieldedAddress()` | Read | None | `{ unshieldedAddress: string }` |
| `getShieldedAddresses()` | Read | None | `{ shieldedAddress, shieldedCoinPublicKey, shieldedEncryptionPublicKey }` |
| `getDustAddress()` | Read | None | `{ dustAddress: string }` |
| `getUnshieldedBalances()` | Read | None | `Record<TokenType, bigint>` |
| `getShieldedBalances()` | Read | None | `Record<TokenType, bigint>` |
| `getDustBalance()` | Read | None | `{ cap: bigint, balance: bigint }` |
| `getTxHistory(pageNumber, pageSize)` | Read | `number, number` | `HistoryEntry[]` (`txHash`, `txStatus`) |
| `makeTransfer(desiredOutputs, options?)` | Privileged | `DesiredOutput[], { payFees?: boolean }` | `{ tx: string }` |
| `makeIntent(desiredInputs, desiredOutputs, options)` | Privileged | `DesiredInput[], DesiredOutput[], { intentId: number \| "random", payFees: boolean }` | `{ tx: string }` |
| `balanceUnsealedTransaction(tx, options?)` | Privileged | `string, { payFees?: boolean }` | `{ tx: string }` |
| `balanceSealedTransaction(tx, options?)` | Privileged | `string, { payFees?: boolean }` | `{ tx: string }` |
| `signData(data, options)` | Privileged | `string, { encoding: "hex" \| "base64" \| "text", keyType: "unshielded" }` | `Signature` (`data`, `signature`, `verifyingKey`, `scheme?`) |
| `submitTransaction(tx)` | Privileged | `string` | `Promise<void>` |
| `getProvingProvider(km)` | Privileged | `KeyMaterialProvider` | `ProvingProvider` (`check`, `prove`) |

## `@moonproof/midnight-js-provider`

Existing Midnight.js applications can adopt Moonproof transports without changing contract code by importing `@moonproof/midnight-js-provider` (which implements API version `4.1.0`):

```ts title="src/midnight-js-shim.ts"
import {
  moonproofMidnightProvider,
  installWindowMidnight,
} from "@moonproof/midnight-js-provider";

const initial = await moonproofMidnightProvider({ networkId: "preprod" });
const connected = await initial.connect("preprod");
const { unshieldedAddress } = await connected.getUnshieldedAddress();

// Or register directly on window.midnight.moonproof:
await installWindowMidnight({ networkId: "preprod" });
```

## `@moonproof/wallet-ui`: Shadow DOM UI & theming

`@moonproof/wallet-ui` renders its modal and account picker inside an **open Shadow DOM** (`host.attachShadow({ mode: "open" })`). Host Tailwind resets, CSS frameworks, and global typography rules never leak into wallet controls, and wallet styles never affect the host page.

![Moonproof Wallet UI Shadow DOM Connect modal showing In-App WASM wallet, Lace Midnight, and Moonproof Desktop](/images/wallet-connect-modal.png)

### Framework-agnostic mounters

Import `mountConnectDialog` and `mountAccountPicker` from `@moonproof/wallet-ui` in React, Vue, Svelte, or vanilla JS without needing the Barq compiler. Both functions return a `MountHandle<P>`, which is a callable unmount function with an `.update(next)` method for reactive prop updates.

```ts title="src/vanilla-wallet-ui.ts"
import { MidnightWalletRegistry } from "@moonproof/wallet";
import { mountAccountPicker, mountConnectDialog } from "@moonproof/wallet-ui";

const registry = new MidnightWalletRegistry();
const mountNode = document.getElementById("wallet-slot")!;

const unmountPicker = mountAccountPicker(mountNode, {
  registry,
  networkId: "preprod",
  theme: {
    preset: "midnight",
    mode: "auto",
    accentColor: "#6366f1",
    radius: "lg",
  },
  branding: {
    appName: "Acme Vault",
    connectLabel: "Connect Midnight",
    triggerVariant: "pill",
    showBalance: true,
    showAvatar: true,
    showNetwork: true,
  },
});

// Update props later without remounting the shadow root:
unmountPicker.update({ networkId: "mainnet" });

// Clean up when leaving the page:
// unmountPicker();
```

If you omit the `container` argument (`mountConnectDialog(undefined, props)`), the mounter creates a host `<div>` on `document.body` and removes it on unmount.

### Theme presets, tokens, and dark mode sync

Five presets ship in `WALLET_THEME_PRESETS`:

| Preset | Default Mode | Base / Accent | Surface | Radius |
| --- | --- | --- | --- | --- |
| `midnight` | `dark` | `neutral` / `indigo` (`#6366f1`) | `glass` | `0.625rem` |
| `default` | `auto` | `neutral` / `indigo` | `solid` | `0.5rem` |
| `violet` | `auto` | `zinc` / `violet` (`#7c3aed`) | `solid` | `0.625rem` |
| `emerald` | `auto` | `neutral` / `emerald` | `solid` | `0.5rem` |
| `minimal` | `auto` | `neutral` / `neutral` | `solid` | `0.375rem` |

Pass a preset name or a `WalletUiTheme` object (`preset`, `mode`, `base`, `accent`, `accentColor`, `accentForeground`, `surface`, `radius`, `density`, `fontFamily`, `monoFontFamily`, and `tokens.light` / `tokens.dark`).

When `mode` is `"auto"`, `@moonproof/wallet-ui` watches `<html class="dark">` / `<html class="light">`, `data-theme="dark"` / `data-theme="light"` via `MutationObserver`, and `prefers-color-scheme: dark` via `matchMedia`.

### Branding and CSS Shadow parts

`WalletUiBranding` customizes copy and visuals (`appName`, `appIcon`, `title`, `description`, `connectLabel`, `disclaimer`, `learnMoreUrl`, `triggerVariant`, `showBalance`, `showAvatar`, `showNetwork`, `walletDescriptions`, `walletIcons`).

For fine-grained styling from host stylesheets, components expose four CSS Shadow `part` attributes:

- `part="dialog"`: The `ConnectDialog` modal card.
- `part="footer"`: The `ConnectDialog` footer row.
- `part="trigger"`: The `AccountPicker` connect or connected-account button.
- `part="popover"`: The connected-account dropdown panel.

```css title="src/wallet-overrides.css"
#wallet-slot::part(trigger) {
  border-width: 2px;
}

#wallet-slot::part(dialog) {
  max-width: 440px;
}
```

## `@moonproof/react`: hooks & components

`@moonproof/react` wraps `MidnightWalletRegistry` with `useSyncExternalStore` and mounts the Shadow DOM UI through declarative React 18+ components.

### `MoonproofProvider` props

| Prop | Type | Default | Purpose |
| --- | --- | --- | --- |
| `networkId` | `string` | `"undeployed"` | Default target network (`"undeployed"`, `"preview"`, `"preprod"`, `"mainnet"`, `"simulator"`). |
| `registry` | `MidnightWalletRegistry` | Auto-created | Supply a shared registry instance instead of creating one internally. |
| `wallets` | `readonly MidnightWalletAdapter[]` | `[]` | Additional adapters registered when `registry` is omitted. |
| `registryOptions` | `MidnightWalletRegistryOptions` | `{}` | Options forwarded to `new MidnightWalletRegistry(...)`. |
| `autoReconnect` | `boolean` | `false` | Automatically call `registry.reconnect(networkId)` on mount. |
| `theme` | `WalletUiTheme \| WalletThemePresetName` | `"midnight"` | Shared theme inherited by `<ConnectButton>` and `<ConnectModal>`. |
| `branding` | `WalletUiBranding` | `undefined` | Shared branding inherited by `<ConnectButton>` and `<ConnectModal>`. |

### React hooks reference

| Hook | Returned Fields |
| --- | --- |
| `useWallet()` | `status`, `isConnected`, `isConnecting`, `wallet`, `transport`, `networkId`, `configuration`, `addresses`, `address`, `shieldedAddress`, `dustAddress`, `balances`, `accountLabel`, `connect`, `cancelConnect`, `disconnect`, `refresh`, `openConnectModal` |
| `useWallets()` | `wallets`, `detected`, `isDetecting`, `refresh` |
| `useBalances()` | `balances`, `night`, `dust`, `dustCap`, `formattedNight`, `formattedDust`, `refresh` |
| `useMoonproof()` | `networkId`, `registry`, `theme`, `branding`, `connectModalOpen`, `openConnectModal`, `closeConnectModal`, `setConnectModalOpen` |

### `ConnectButton` and `ConnectModal`

`<ConnectButton />` renders the Shadow DOM account picker and manages the connect dialog automatically (you do not need to mount `<ConnectModal />` separately unless you omit `<ConnectButton />` and trigger `openConnectModal()` from your own custom UI):

```tsx title="src/App.tsx"
import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletHeader() {
  const { isConnected, address, shieldedAddress, disconnect, refresh } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  return (
    <header>
      <ConnectButton />

      {isConnected && (
        <div>
          <p>NIGHT: {address} ({formattedNight})</p>
          <p>Shielded: {shieldedAddress}</p>
          <p>DUST: {formattedDust}</p>
          <button type="button" onClick={() => void refresh()}>Refresh</button>
          <button type="button" onClick={() => void disconnect()}>Disconnect</button>
        </div>
      )}
    </header>
  );
}

export function App() {
  return (
    <MoonproofProvider
      networkId="preprod"
      autoReconnect
      theme="midnight"
      branding={{ appName: "My Midnight dApp" }}
    >
      <WalletHeader />
    </MoonproofProvider>
  );
}
```

If you want full control over the trigger button markup while keeping `<ConnectModal>` wired automatically, pass a `children` render prop instead of the default `<ConnectButton />`:

```tsx title="src/CustomConnectButton.tsx"
import { ConnectButton } from "@moonproof/react";

export function CustomConnectButton() {
  return (
    <ConnectButton>
      {({ isConnected, isConnecting, formattedNight, openConnectModal }) => (
        <button type="button" onClick={openConnectModal}>
          {isConnected ? formattedNight : isConnecting ? "Connecting..." : "Custom Connect"}
        </button>
      )}
    </ConnectButton>
  );
}
```

## Connecting a Wallet to `@moonproof/wasm` Contracts

Once connected, pass `useWallet().transport` directly to `connect()` from `@moonproof/wasm` to deploy or interact with Midnight contracts from the browser:

```tsx title="src/CounterAction.tsx"
import { useWallet } from "@moonproof/react";
import { connect, load, ready } from "@moonproof/wasm";

export function CounterAction({ contractAddress }: { contractAddress: string }) {
  const { transport, isConnected } = useWallet();

  async function handleIncrement() {
    if (!transport) return;
    await ready;
    const chain = await connect(transport, {
      proofServerUrl: "http://127.0.0.1:6300",
      privateState: "localStorage",
    });
    const counter = await chain.join(await load("/contracts/counter"), contractAddress);
    await counter.tx.increment();
  }

  return (
    <button type="button" disabled={!isConnected} onClick={() => void handleIncrement()}>
      Increment Counter
    </button>
  );
}
```

Because `@moonproof/wasm` uses top-level `await` for WebAssembly instantiation, Vite 6+ projects need ESNext output and dependency pre-bundling exclusion in `vite.config.ts`:

```ts title="vite.config.ts"
import { defineConfig } from "vite";

export default defineConfig({
  build: { target: "esnext" },
  optimizeDeps: { exclude: ["@moonproof/wasm"] },
});
```

## Related guides

- [Wallets, Faucet & Networks](/guides/wallets-and-networks) for CLI keystores, network presets, and Blockfrost credentials.
- [Desktop/Mobile App & Chrome Extension](/wallet/desktop-mobile-and-extension) for the native Flutter vault and zero-key MV3 bridge.
- [HTTP Wallet Server](/wallet/wallet-server) for backend services that need a headless signing host.
