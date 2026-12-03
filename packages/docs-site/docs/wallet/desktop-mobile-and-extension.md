---
title: Desktop/Mobile App & Chrome Extension
description: Native 5-platform Flutter wallet powered by the Rust Moonproof core and the zero-key Chrome MV3 companion extension bridging browser dApps to Moonproof Desktop.
---

# Desktop/Mobile App & Chrome Extension

Moonproof pairs a native cross-platform wallet (`apps/moonproof_wallet`) with a zero-key browser companion extension (`@moonproof/extension`). Private keys never enter browser storage. Browser dApps speak standard CAIP-372 `window.midnight` while signing, encryption, and Halo2 proving stay inside native Rust code on the user's device.

## Moonproof Desktop & Mobile Wallet (`apps/moonproof_wallet`)

The reference wallet ships for five native targets from one codebase: **iOS, Android, macOS, Linux, and Windows**.

### Native architecture

The Flutter UI uses **Riverpod** for reactive state, **GoRouter** for declarative navigation, and a **Material 3** adaptive shell (bottom navigation bar on phones, navigation rail and two-column layout on tablets and desktops). All cryptography, networking, and proving cross into Rust via `flutter_rust_bridge` (`moonproof_wallet_bridge`), linking:

- `moonproof-wallet`: HD derivation, UTXO/coin balancing, and indexer sync streams.
- `moonproof-keystore`: Argon2id + AES-256-GCM encrypted vault files.
- `moonproof-dapp-bridge`: Local `127.0.0.1:6301` JSON-RPC server, permission store, and `moonproof://` deep-link handler.
- `moonproof-prover`: Native Halo2 proving engine and SRS/proving-key cache.

### Vault security & storage

Vaults use the exact Argon2id + AES-256-GCM JSON keystore format documented in [Wallets, Faucet & Networks](/guides/wallets-and-networks). On macOS, Linux, and Windows, the app reads and writes `~/.config/moonproof/keystores`, sharing wallets directly with the `moonproof` CLI. On iOS and Android, vaults live inside the OS app-private support directory resolved via `path_provider`.

Opt-in biometric unlock (Face ID, Touch ID, or fingerprint) pairs `local_auth` with `flutter_secure_storage` (Apple Keychain, Android Keystore, Linux `libsecret`, Windows DPAPI). Disabling biometrics clears all stored unlock secrets.

During onboarding and mnemonic display on mobile devices, the app activates `screen_protector` (Android `FLAG_SECURE` and iOS capture overlay) to block screenshots and screen recordings of the 24-word recovery phrase.

An idle auto-lock timer (`1`, `5`, or `15` minutes, or `Never`) wipes the active session and derived signing keys from memory on timeout, routing the app onto `/lock` until re-authenticated.

### Assets, transfers & proving backends

The home dashboard manages unshielded NIGHT, shielded ZSwap assets, and DUST fee balances side by side. Users can designate or undesignate NIGHT UTXOs for DUST generation directly from the balance card, track live transaction activity streamed from Rust, save frequent Bech32m contacts in a per-network address book, scan recipient QR codes with the mobile camera (`mobile_scanner`), and export receive QR codes (`qr_flutter`) through the OS share sheet (`share_plus`).

Settings lets you switch between four proving backends per network:

| Proving Backend | Behavior |
| --- | --- |
| In-process | Runs Moonproof's native Rust Halo2 prover directly in the app. On a cold cache, the first send opens a non-dismissable preparation checklist (`prepareNativeSendProving`) showing per-key SRS and proving-key download progress. |
| Local proof server | Routes proofs to `http://127.0.0.1:6300` (or the active network preset's local proof-server URL). |
| Remote (official) | Routes proofs to the network's published proof server when available (`preview` and `preprod`; hidden on `localdev` and `mainnet`). |
| Custom URL | Routes proofs to any user-supplied HTTP proof server URL. |

### dApp connectivity & diagnostics

On desktop launch, `moonproof-dapp-bridge` starts the loopback JSON-RPC server on `127.0.0.1:6301`, exposing `GET /healthz` (running state, lock status, active `networkId`) and `POST /rpc` for CAIP-372 calls. Mobile and desktop builds also wire `moonproof://` deep links via `app_links` and `url_launcher`, queuing incoming `moonproof://rpc?...` requests onto the same approval pipeline and redirecting back to the dApp's callback URL after resolution.

Every privileged dApp call opens a non-dismissable `ApprovalSheet` (`isDismissible: false`, `enableDrag: false`) displaying the verified origin, active network, and decoded request parameters. The user must press Approve or Reject so the dApp always receives a structured reply. Connected origins and their allowed read methods appear in Settings with one-tap revocation (`Revoke`).

An app-wide debug overlay streams live Rust `tracing` events into the Dev Console and exposes a read-only System Diagnostics view listing the SDK version, git commit, keystore path, `wallet.redb` size, config file sizes, and Midnight SRS cache size.

## Zero-Key Chrome MV3 Companion Extension (`@moonproof/extension`)

`@moonproof/extension` brings Moonproof Desktop into Chromium-based browsers (Chrome, Brave, Arc, Edge) without putting cryptographic secrets into the browser process.

:::info Scope and security boundary
`@moonproof/extension` stores **zero private keys, zero seeds, and zero mnemonics** in Chrome storage. It acts strictly as an authenticated RPC bridge between browser tabs and Moonproof Desktop on `http://127.0.0.1:6301`. It requires Moonproof Desktop to be running locally to sign or prove requests.
:::

### Three-layer MV3 architecture

The extension separates untrusted page code from privileged messaging across three isolated scripts declared in `manifest.json` (`permissions: ["storage", "activeTab"]`, `host_permissions: ["http://127.0.0.1:6301/*"]`):

| Layer | Script | Execution World | Responsibility |
| --- | --- | --- | --- |
| **1. In-page provider** | `inpage.js` | `MAIN` (`document_start`) | Installs a frozen CAIP-372 v4.1.0 `InitialAPI` on `window.midnight.moonproof`, handles `midnight:requestProvider` / `midnight:announceProvider`, and sends RPC frames over `window.postMessage` (`MOONPROOF_EXT_REQ_V1` / `MOONPROOF_EXT_RES_V1`). |
| **2. Isolated bridge** | `content.js` | `ISOLATED` (`document_start`) | Validates `event.source === window` and forwards `MOONPROOF_RPC` messages to the service worker via `chrome.runtime.sendMessage`. |
| **3. Service worker** | `background.js` | MV3 Service Worker | Verifies browser-trusted `sender.origin` (rejecting `"null"` or untrusted origins), stamps `X-Moonproof-Origin`, and relays JSON-RPC to `http://127.0.0.1:6301/rpc`. |

Because `background.js` reads `sender.origin` directly from Chrome's runtime rather than trusting page JavaScript, a malicious script cannot spoof another dApp's origin when requesting permissions or signatures from Moonproof Desktop.

```mermaid
sequenceDiagram
  autonumber
  participant DAPP as dApp (MAIN world)
  participant INP as inpage.js (window.midnight.moonproof)
  participant CNT as content.js (ISOLATED)
  participant BG as background.js (origin check + X-Moonproof-Origin)
  participant BR as Desktop Bridge (127.0.0.1:6301/rpc)
  participant APP as ApprovalSheet & Rust Wallet Engine

  DAPP->>INP: CAIP-372 call (connect / makeTransfer / signData)
  INP->>CNT: window.postMessage (MOONPROOF_EXT_REQ_V1)
  Note over CNT: Validates event.source === window
  CNT->>BG: chrome.runtime.sendMessage (MOONPROOF_RPC)
  Note over BG: Reads browser-trusted sender.origin<br/>Rejects "null" and stamps X-Moonproof-Origin
  BG->>BR: POST /rpc + X-Moonproof-Origin (JSON-RPC)
  BR->>APP: Route verified origin & decoded request
  Note over APP: Non-dismissable ApprovalSheet<br/>Native Rust signing & Halo2 proving (zero keys in Chrome)
  APP-->>BR: Signed result or structured rejection
  BR-->>BG: JSON-RPC response
  BG-->>CNT: Extension message reply
  CNT-->>INP: window.postMessage (MOONPROOF_EXT_RES_V1)
  INP-->>DAPP: Resolve or reject CAIP-372 Promise
```

### Toolbar badge and popup states

`background.js` polls `http://127.0.0.1:6301/healthz` on startup and every **15 seconds** to update the toolbar badge: green `ON` when Moonproof Desktop is running and unlocked, amber `LOCK` when running and locked, and blank when offline or unreachable.

Clicking the extension icon renders one of four states in `popup.js`:

| Popup State | Trigger | Displayed Controls |
| --- | --- | --- |
| `offline` | `127.0.0.1:6301/healthz` unreachable | Launch button (`moonproof://open`) and Retry Connection button. |
| `locked` | Desktop reports `locked: true` | Unlock in Desktop App button (`moonproof://unlock`). |
| `needs-approval` | Desktop is unlocked, but the popup origin (`moonproof-extension://wallet-popup`) is not yet paired | One-time **Pair Extension Popup** button (`window.midnight.moonproof` is already active on web tabs). |
| `ready` | Popup origin approved | Live NIGHT and DUST balances, copyable NIGHT / Shielded / DUST Bech32m addresses, and an Open Moonproof Desktop shortcut. |

## Related guides

- [Wallet SDK, Shadow DOM UI & React](/wallet/web-and-react) to connect web dApps to the extension, Desktop loopback, or Mobile QR pairing.
- [Dart & Flutter SDK](/sdks/dart-flutter) for embedding Moonproof crates in custom Flutter applications.
- [Wallets, Faucet & Networks](/guides/wallets-and-networks) for CLI keystore security and network presets.
