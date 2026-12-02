# Moonproof Wallet — Universal Browser Extension (MV3)

Zero-key browser companion for **Moonproof Wallet** (`apps/moonproof_wallet`), designed around the **One-Vault, Works-Everywhere** architecture:

- **Zero private keys in the browser**: keys, encrypted vault, OS biometrics (Touch ID / Face ID / Windows Hello), approval sheets, and native Rust Halo2 ZK proving live inside the native Moonproof app.
- **Standard CAIP-372 `window.midnight.moonproof`**: injects `@midnight-ntwrk/dapp-connector-api` v4.1 at `document_start` and announces via `midnight:announceProvider` so every Midnight dApp on the web works out of the box.
- **Unspoofable origin & zero PNA friction**: MV3 service worker stamps `X-Moonproof-Origin` from `sender.origin` and bridges cleanly to `127.0.0.1:6301`.
- **Cross-browser ready**: pure ES2022 MV3 — works unpacked on Chrome, Brave, Arc, Edge, Firefox (MV3), and Safari (`xcrun safari-web-extension-converter`).

## Load Unpacked

1. Launch **Moonproof Wallet** desktop app (starts loopback bridge on `127.0.0.1:6301`).
2. Open `chrome://extensions` → enable **Developer mode** → click **Load unpacked** → choose `packages/extension`.
3. Open any Midnight dApp — **Moonproof Wallet** appears automatically in the wallet picker.
