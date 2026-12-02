# ADR-0003: Moonproof Universal Wallet — One Vault, Works Everywhere

- **Status**: Accepted (extends ADR-0002)
- **Date**: 2026-12-02
- **Context**: Making Moonproof Wallet work seamlessly across Desktop (macOS/Windows/Linux), Mobile (iOS/Android), Browser Extensions (Chrome/Brave/Arc/Edge/Firefox/Safari), and extensionless browsers without fragmenting keys, UX, or ZK proving performance.

## Core Design Principle: One Sovereign Vault Core

Instead of maintaining separate incompatible wallets per platform, Moonproof uses the **one-vault, multi-surface** architecture:

```
                   ┌──────────────────────────────────────────┐
                   │   Any Midnight dApp (Web / Mobile / CLI) │
                   │   @moonproof/react · @moonproof/wallet-ui│
                   │   window.midnight (CAIP-372 v4.1)        │
                   └────┬──────────┬──────────┬──────────┬────┘
                        │          │          │          │
              ┌─────────▼───┐ ┌────▼─────┐ ┌──▼──────┐ ┌─▼────────────┐
              │ Browser Ext │ │ Desktop  │ │ Mobile  │ │ Extensionless│
              │ MV3 (Chrome │ │ Loopback │ │ DeepLink│ │ QR / E2EE    │
              │ FF / Safari)│ │ :6301 /  │ │ moon-   │ │ Relay        │
              │ Zero-Key    │ │ NativeMsg│ │ proof://│ │ (X25519+GCM) │
              └──────┬──────┘ └────┬─────┘ └────┬────┘ └──────┬───────┘
                     └─────────────┴────────────┴─────────────┘
                                        │
                                        ▼
                ┌───────────────────────────────────────────────┐
                │    Moonproof Core (Rust: crates/wallet +      │
                │    crates/dapp-bridge + crates/prover)        │
                │  • Single encrypted keystore / OS biometrics  │
                │  • Single ApprovalQueue + PermissionStore     │
                │  • Native Halo2 ZK prover (10x faster than JS)│
                └───────────────────────────────────────────────┘
```

## Surface Matrix

| Surface | Transport | Keys Location | ZK Proving | Status |
|---|---|---|---|---|
| **Desktop App** (`apps/moonproof_wallet`) | Loopback `127.0.0.1:6301` (PNA + CORS) → Native Messaging v2 | OS Keychain + encrypted vault | Native Rust Halo2 (`crates/prover`) | Shipped & tested |
| **Browser Extension** (`packages/extension`, MV3) | Companion mode (`inpage.js` CAIP-372 → `content.js` → `background.js` → Desktop) | **Zero keys in browser** (Companion) or encrypted `chrome.storage.local` (Standalone fallback) | Delegates to Desktop native Rust prover (or HTTP Proof Server in Standalone) | Companion MV3 shipped & tested |
| **Mobile App** (`apps/moonproof_wallet` iOS/Android) | `moonproof://rpc` + Universal Links + QR Scanner | iOS Secure Enclave / Android Keystore | Remote HTTP Proof Server (or on-device native prover) | Deep-link handler shipped; QR relay client planned |
| **Any Browser (No Extension)** | `moonproof://pair` QR code + E2EE Relay (`X25519` + `AES-256-GCM`) | User's Mobile or Desktop app | User's paired device | Pairing URI & QR UI shipped in `@moonproof/sdk` & `@moonproof/wallet-ui`; stateless relay server next |
| **In-Browser / Dev / Playground** | `@moonproof/node/browser` WASM Web Worker | Local vault / ephemeral test seeds | Local Simulator (in-process) or HTTP Proof Server (live networks) | Shipped & verified |

## Security Boundaries

1. **Zero-Key Companion Extension**: When Moonproof Desktop is installed, `packages/extension` never holds mnemonics or seeds. It injects `window.midnight.moonproof` (CAIP-372) and stamps every RPC call with browser-verified `sender.origin` (`X-Moonproof-Origin`) in the MV3 service worker so pages cannot spoof another dApp's origin.
2. **Single Approval Gate**: Every privileged method (`makeTransfer`, `makeIntent`, `balanceUnsealedTransaction`, `balanceSealedTransaction`, `signData`, `submitTransaction`) always routes through `crates/dapp-bridge`'s `ApprovalQueue`, regardless of whether it arrived via extension, direct loopback, deep-link, or QR relay.
3. **Batched Read Consent**: `@moonproof/sdk` calls `hintUsage(DEFAULT_READ_HINTS)` once on connect so users see one clean read-permission approval instead of six sequential popups.
4. **End-to-End Encrypted Relay (Cross-Device QR)**: Pairing URIs (`moonproof://pair?v=1&session=<id>&pk=<hex>&relay=<wss>&network=<id>&origin=<origin>`) establish an ephemeral X25519 + AES-256-GCM channel. The relay server only forwards opaque ciphertext frames and never sees addresses, balances, or transaction payloads.

## Next Milestones for Store Distribution

1. **Native Messaging Host (Desktop ↔ Extension)**: Add a tiny `--native-messaging` mode to `moonproof` CLI + install OS native messaging manifests (`com.moonproof.wallet.json`) from `apps/moonproof_wallet` so the extension can wake Moonproof Desktop even when closed and authenticate without relying on TCP port 6301.
2. **Standalone Extension Fallback**: Bundle `@moonproof/node/browser` WASM worker inside an MV3 Offscreen Document so Chrome users *without* Moonproof Desktop installed can still create/import a Midnight wallet directly in Chrome and later upgrade to Desktop sync.
3. **Stateless E2EE Relay Service (`crates/relay`)**: Small WebSocket pub-sub room keyed by `sessionId` (TTL 5m, zero persistence) + scanner hook in `apps/moonproof_wallet`'s existing `qr_scan_view.dart` to complete Desktop-browser ↔ Mobile live pairing.
4. **Store Packaging**: Chrome Web Store (zip `packages/extension`), Firefox AMO (add `browser_specific_settings.gecko`), Safari (`xcrun safari-web-extension-converter packages/extension` embedded in the macOS/iOS app bundle).
