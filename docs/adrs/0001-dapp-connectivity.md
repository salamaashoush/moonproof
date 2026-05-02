# ADR-0001: dApp connectivity

- **Status**: **Superseded by [ADR-0002](./0002-dapp-connectivity.md)** (2026-05-02 same day)
- **Date**: 2026-05-02
- **Deciders**: Salama
- **Context**: Moonproof RFC-0007 Phase 8 (dApp connectivity).

## Problem

Moonproof Wallet is a standalone Flutter app (Linux / macOS / Windows /
iOS / Android). dApps want to call wallet methods — read addresses + balances,
ask the wallet to balance / submit / sign transactions, delegate ZK proving.
Today the only path is "user copy-pastes hex into Send screen", which
doesn't work for any non-trivial contract dApp.

The Midnight ecosystem has a published protocol — `@midnight-ntwrk/dapp-connector-api` v4,
draft CAIP-372 — that the reference wallet (Lace-Midnight browser extension)
implements via `window.midnight[<uuid>] = InitialAPI`. Browser dApps assume
this object exists. A native Flutter app cannot inject `window.midnight`
into 3rd-party browsers, so we need a bridge.

## Goals

1. Browser dApps written for the standard `@midnight-ntwrk/dapp-connector-api`
   work against Moonproof with no dApp-side code changes.
2. Native dApps (CLI tools, Bun / Deno scripts, other desktop apps) can
   call the same methods over a stable JSON-RPC schema.
3. Every privileged call (sign, submit, transfer init, intent init,
   prove) goes through an in-wallet approval modal before any work
   happens.
4. No remote / WAN exposure. IPC is loopback only.
5. Per-origin permissions persist so a connected dApp doesn't re-prompt
   on every read.

## Non-goals (v1)

- Cross-device pairing (WalletConnect / QR relay). Post-v1.
- Custom mobile URL scheme (`moonproof://`) deep-link handoff. Post-v1
  follow-up; mobile dApps in the Midnight ecosystem are still rare.
- `hintUsage` permission preflight. v1 prompts on first use of each
  method per origin instead.

## Decision

Three layers:

### Layer 1 — Loopback JSON-RPC HTTP server (Rust core)

New crate: `crates/dapp-bridge`. Axum server bound to `127.0.0.1:6301`
(IPv6 `[::1]:6301` too). Single endpoint:

```
POST /rpc
Content-Type: application/json
{ "id": <number|string>, "method": <string>, "params": <object>, "origin": <string> }
```

Method names match `WalletConnectedAPI` exactly:

| Method                       | Auth gate                                       | Notes |
|------------------------------|--------------------------------------------------|-------|
| `connect`                    | per-origin allow-list dialog (one-time)         | Returns `apiVersion`, `networkId`. |
| `getConnectionStatus`        | none (open after `connect`)                     | |
| `getConfiguration`           | none                                            | |
| `getShieldedBalances`        | per-origin first-use dialog                     | |
| `getUnshieldedBalances`      | per-origin first-use dialog                     | |
| `getDustBalance`             | per-origin first-use dialog                     | |
| `getShieldedAddresses`       | per-origin first-use dialog                     | |
| `getUnshieldedAddress`       | per-origin first-use dialog                     | |
| `getDustAddress`             | per-origin first-use dialog                     | |
| `getTxHistory`               | per-origin first-use dialog                     | |
| `makeTransfer`               | **per-call** approval (recipient + amount + fees) | |
| `makeIntent`                 | **per-call** approval (inputs + outputs)        | |
| `balanceUnsealedTransaction` | **per-call** approval                           | |
| `balanceSealedTransaction`   | **per-call** approval                           | |
| `signData`                   | **per-call** approval                           | |
| `submitTransaction`          | **per-call** approval                           | |
| `getProvingProvider`         | per-origin first-use dialog                     | Returns capability handle; subsequent `prove` / `check` calls are gated by the same handle without per-call dialogs (mirrors browser-extension UX). |

Errors follow JSON-RPC: `{ "id": ..., "error": { "code": <int>, "message": <string> } }`.
Code `-32001` = user rejected. Code `-32002` = origin not connected.
Code `-32003` = wallet locked (lockedProvider = true).

### Layer 2 — Approval pump (Flutter wallet UI)

Bridge fns added to `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs`:

```rust
#[frb] pub async fn dapp_bridge_start() -> ();
#[frb] pub async fn dapp_bridge_stop() -> ();
#[frb] pub async fn dapp_bridge_subscribe(sink: StreamSink<DappRequest>) -> ();
#[frb] pub async fn dapp_bridge_resolve(id: String, response: DappResponse) -> ();
#[frb] pub async fn dapp_bridge_reject(id: String, error: String) -> ();
```

Server enqueues each privileged request onto a `tokio::sync::broadcast`
channel. The Dart app subscribes via the StreamSink, decodes the
request, shows `ApprovalView` modal. User taps Approve → `dapp_bridge_resolve`;
user taps Reject → `dapp_bridge_reject`. Server holds the HTTP
response open until one or the other lands (configurable timeout,
default 5 min).

Read-only first-use prompts persist their answer at
`<data_dir>/dapp-permissions.json` keyed by origin. Permission record:

```json
{
  "https://example.dapp.com": {
    "connectedAt": "2026-05-02T12:34:56Z",
    "networkId": "undeployed",
    "allowed": ["getUnshieldedBalances", "getShieldedAddresses", "getProvingProvider"]
  }
}
```

Privileged methods (transfer / intent / balance / sign / submit) never
auto-resolve — every call always pops the modal.

### Layer 3 — Companion browser extension (out of band, fast follow-up)

A Manifest V3 extension (`packages/moonproof-bridge-extension`,
post-v1) that registers `window.midnight['moonproof'] = InitialAPI` in
every page. Each method forwards to `127.0.0.1:6301/rpc` with `origin`
set to `document.location.origin`. The extension is the only path
that surfaces Moonproof to standard browser dApps; the loopback
server itself is dApp-agnostic (any process can speak to it, native
or extension).

Ship the extension as a fast follow-up; v1 docs explain how to call
the loopback API directly from a Bun/Deno script for testing.

## Security

1. **Loopback bind**. Server binds `127.0.0.1` and `[::1]` only.
   Refuses to bind `0.0.0.0`. Code-level invariant + integration test.
2. **Origin header required** on every request (`X-Moonproof-Origin`).
   Missing / invalid → `403`. Origin determines per-origin permission
   lookup.
3. **CORS**: `Access-Control-Allow-Origin: *` with `Vary: Origin`.
   Loopback-only is the trust boundary; CORS would be a bypass risk
   on a WAN-exposed server but is harmless here. Preflight OK on
   `OPTIONS`.
4. **Approval modal in main isolate** — driven by the Dart app,
   never auto-approved. The user sees recipient / amount / fees /
   contract call decoded before they tap Approve.
5. **Locked wallet**: server returns `-32003` for every privileged
   method while `lockedProvider == true`. dApp waits + retries.
6. **Replay**: `id` field uniqueness checked per origin, last 1024
   ids cached; replays return `-32004`.
7. **Timeout**: default 300 s server-side. The pending request
   auto-rejects with `-32005` if the user doesn't respond.
8. **No CSRF token needed** — loopback + per-call modal is the gate.
   A malicious dApp page making a privileged call still shows the
   modal; the user sees the recipient + amount and rejects.

## Alternatives considered

### A. Custom JSON schema (original handover sketch)

`POST /sign-tx` + `POST /prove` w/ moonproof-specific payloads.
**Rejected**: would orphan us from the standard Midnight dApp
ecosystem. Every dApp would need a moonproof-specific code path.

### B. WalletConnect v2

Standard cross-device pairing protocol. **Deferred**: requires a
relay infra investment that doesn't pay off until mobile dApps are
common in the Midnight ecosystem. Revisit when there's demand.

### C. Native messaging (Chrome / Firefox `nativeMessaging` API)

Browser extension launches the wallet binary as a subprocess and
talks via stdin/stdout. **Rejected**: fights the desktop wallet UX
(wallet must be running already; users want one persistent app, not
one per browser session).

### D. Browser extension as full wallet

Like Lace. **Rejected**: doesn't match RFC-0007's mobile + desktop
goal. Browser extensions can't deliver mobile.

## Consequences

- **Positive**: standard dApp protocol; same backend serves both
  native + browser dApps; user gets a single approval modal in their
  always-running wallet app.
- **Positive**: clean separation — `crates/dapp-bridge` is a
  self-contained axum service that doesn't reach into wallet
  internals; it speaks to the active session via a small handoff
  trait.
- **Negative**: companion browser extension is required for browser
  dApps. v1 ships without it, so initial adopters are native-dApp
  authors only. Track as `#dapp-bridge-ext` follow-up.
- **Negative**: `hintUsage` is partially honored — we surface the
  prompt on first call per method per origin instead of treating
  `hintUsage` as a batch preflight. Compatible with the protocol
  but a worse UX than a single up-front prompt.

## Implementation plan

1. Scaffold `crates/dapp-bridge` (axum + tokio::broadcast + JSON-RPC
   plumbing). Mock all wallet methods returning hardcoded fixtures
   so layer-1 tests run without a session.
2. Wire bridge fns in `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs`
   exposing start/stop/subscribe/resolve.
3. Wire the live wallet session into the bridge — every dApp method
   resolves through the same `WalletSession` the rest of the app
   uses.
4. Build `lib/views/approval_view.dart` modal in the Flutter app.
   Decode each request type into a human-readable summary.
5. Persist `dapp-permissions.json`. Add Settings tile listing
   connected origins with revoke buttons.
6. End-to-end test: example Bun script that calls
   `connect → getUnshieldedAddress → makeTransfer → submitTransaction`
   against the running wallet.
7. Doc page: how to call the loopback API from a dApp (with a
   fetch-based example, mirrors the standard `WalletConnectedAPI`).
8. **Fast follow-up**: companion extension that bridges
   `window.midnight['moonproof']` → loopback. Separate PR.

## References

- `@midnight-ntwrk/dapp-connector-api@4.0.1` — TypeScript types.
- Draft [CAIP-372](https://github.com/ChainAgnostic/CAIPs/pull/372).
- `@midnight-ntwrk/midnight-js-dapp-connector-proof-provider` —
  shows how a dApp consumes `getProvingProvider`.
- RFC-0007 Phase 8 — the higher-level requirements this ADR fills.
