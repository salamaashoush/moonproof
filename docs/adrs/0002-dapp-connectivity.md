# ADR-0002: dApp connectivity — three transports, one SDK surface

- **Status**: Accepted (supersedes ADR-0001)
- **Date**: 2026-05-02
- **Deciders**: Salama
- **Context**: Moonproof RFC-0007 Phase 8 (dApp connectivity).

## Why this supersedes ADR-0001

ADR-0001 picked loopback HTTP + a companion browser extension as the
desktop story and deferred mobile to "later". That left two real
gaps: (a) mobile dApps had no path forward at all, and (b) dApp
authors had to write moonproof-specific code paths even on desktop
because the loopback API was a moonproof-shaped protocol, not the
standard `@midnight-ntwrk/dapp-connector-api`.

This ADR replaces 0001 with a layered design where the **transport**
is one of three (in-process / loopback / deep-link) and the
**SDK** auto-selects. dApp authors write once against
`@moonproof/sdk`'s `WalletProvider`; the SDK picks the transport at
runtime based on environment. A separate `@moonproof/midnight-js-provider`
package adapts the same surface into the standard
`WalletConnectedAPI` shape so existing midnight-js dApps work
without code changes.

ADR-0001's loopback-bridge crate (`crates/dapp-bridge`) and its
ApprovalQueue / PermissionStore stay — they back the loopback
transport. The browser extension stays as a v1.x follow-up. The
deep-link transport is new and is the primary mobile path.

## Goals

1. **Single dApp-author surface**. dApp dev imports
   `@moonproof/sdk` and calls `wallet.makeTransfer(...)`; SDK picks
   the transport. No environment branching in dApp code.
2. **Drop-in midnight-js compat**. dApps using
   `@midnight-ntwrk/dapp-connector-api` work against moonproof via a
   shim package — no dApp-side changes.
3. **Mobile + desktop covered**. Deep links handle both; loopback
   covers browser dApps via companion extension.
4. **Single approval pump in the wallet**. All three transports
   converge on the same Rust-side `ApprovalQueue` +
   `PermissionStore`. The wallet user sees one consistent modal
   regardless of where the request originated.
5. **Security: every privileged call requires explicit user
   approval; transport metadata never bypasses.**

## Non-goals

- **WalletConnect v2 / cross-device pairing**. Tracked separately;
  a future ADR-0003 if demand materialises.
- **Persistent subscriptions** (live balance push from wallet to
  dApp). Pull-based polling at the dApp layer is enough for v1.
- **Rich `hintUsage`-as-batch-preflight**. v1 prompts on first use
  per method per origin; preflight stays informational.

## Architecture

```
                            dApp author code
                                   │
                                   ▼
              ┌──────────────────────────────────────────┐
              │  @moonproof/sdk      WalletProvider      │
              │  (auto-selects transport at runtime)     │
              └─────┬────────────────┬───────────────┬───┘
                    │                │               │
            in-process            loopback         deep-link
            (FFI / SDK            (127.0.0.1       (moonproof://
             embedded)            :6301)           OS handler)
                    │                │               │
                    └────────────────┴───────────────┘
                                   │
                                   ▼
                          Rust ApprovalQueue
                          + PermissionStore
                                   │
                                   ▼
                          Live WalletSession
```

```
            midnight-js dApp                     moonproof dApp
                  │                                     │
                  ▼                                     ▼
   @moonproof/midnight-js-provider          @moonproof/sdk WalletProvider
   (WalletConnectedAPI shape)                          │
                  │                                    │
                  └─────── delegates ──────────────────┘
```

### Transport 1 — in-process (Path A)

For dApps that **embed** the moonproof core directly:

- TS / Bun via `@moonproof/sdk` calling NAPI bindings
  (`packages/node-wallet`).
- Swift / Kotlin / Python / Ruby / C# / Go via UniFFI
  (`crates/ffi`).
- Same-process Rust apps via `moonproof-wallet` crate.

The "wallet" is a library inside the dApp binary; there is no
external standalone wallet UI. Approval is whatever the embedding
app implements (or none, if the embedding app owns the keys
unconditionally — appropriate for backend bots, integration
tests, hosted services).

This is the **simplest** transport and **best UX** when the dApp
owns the key material.

### Transport 2 — loopback HTTP (`crates/dapp-bridge`)

Already implemented in this branch. Server bound to `127.0.0.1:6301`
+ `[::1]:6301`, single endpoint `POST /rpc` accepting envelopes
matching `WalletConnectedAPI` method names.

Used by:

- **Browser dApps** via a companion browser extension that injects
  `window.midnight['moonproof'] = InitialAPI`. Each method forwards
  to the loopback. **The extension is a v1.x follow-up** — the
  loopback is dApp-agnostic, so the same backend serves it once
  shipped.
- **Native desktop dApps** (Bun / Deno scripts, other native apps)
  that prefer a long-lived process boundary over deep links.
- **Persistent subscriptions** when those land — long-poll / SSE
  endpoint extensions are easy to add to the same axum server.

### Transport 3 — deep-link (`moonproof://` URL scheme)

Primary mobile path; works on desktop too via OS URL-scheme
registration.

URL form:

```
moonproof://rpc?
  v=1&
  id=<request-id>&
  method=<methodName>&
  params=<base64url(json)>&
  origin=<rdns or url>&
  callback=<base64url(callback-url)>
```

Reply is a redirect the wallet opens after the user resolves:

```
<callback>?
  id=<request-id>&
  result=<base64url(json)>            (on Approve)

<callback>?
  id=<request-id>&
  error=<base64url(json)>             (on Reject / failure)
```

Both directions encode JSON as `base64url` (RFC 4648 §5) for safe
URL embedding.

Registration:

- iOS: `Info.plist` → `CFBundleURLTypes` with scheme `moonproof`.
- Android: `AndroidManifest.xml` `<intent-filter>` with
  `android:scheme="moonproof"`.
- macOS: same `Info.plist` + `LSHandlers`.
- Windows: registry entry under `HKCR\moonproof\shell\open\command`.
- Linux: `.desktop` entry with
  `MimeType=x-scheme-handler/moonproof;` + `xdg-mime default`.

Flutter listens via the `app_links` package; events route to the
same `ApprovalQueue` the loopback transport uses.

#### When deep links work and when they don't

- ✅ Mobile native dApp ↔ mobile wallet.
- ✅ Mobile browser dApp → mobile wallet (one-shot; result via
  callback URL).
- ✅ Desktop native dApp ↔ desktop wallet (OS URL handler).
- ⚠️ Desktop browser dApp → desktop wallet: works, but each call
  yanks the user out of the browser to the wallet and back. Fine
  for occasional sign / submit; painful for heavy multi-step
  flows. **Deep link is not a `window.midnight` replacement** —
  midnight-js's `window.midnight` injection requires the loopback
  + companion-extension path.
- ❌ Cross-device (dApp on laptop, wallet on phone).

### SDK auto-selection logic

`@moonproof/sdk` exports `WalletProvider.detect()` which returns
the active provider:

1. If `process.env.MOONPROOF_EMBEDDED === '1'` or the
   `@moonproof/node-wallet` NAPI module loads in-process →
   **in-process** transport.
2. Else if a loopback ping to `http://127.0.0.1:6301/healthz`
   succeeds within a short timeout → **loopback** transport.
3. Else if `window` is defined (browser) and `navigator.userAgent`
   suggests mobile, OR `process.platform` is desktop and
   `MOONPROOF_DEEPLINK === '1'` → **deep-link** transport.
4. Else `null` (no wallet reachable) — caller decides whether to
   prompt the user to install moonproof or fall back to a different
   wallet.

The order is "best-UX-first": embedded (fastest, no IPC), then
loopback (background-friendly, in-page modal via ext), then deep
link (works everywhere but UX is heaviest).

### midnight-js compatibility shim

`@moonproof/midnight-js-provider` exports a single function:

```ts
export function moonproofMidnightProvider():
  Promise<InitialAPI & ConnectedAPI>
```

The returned object:

- Has `apiVersion`, `name`, `icon`, `rdns`, `connect(networkId)`
  matching `@midnight-ntwrk/dapp-connector-api`'s `InitialAPI`.
- After `connect`, the returned `ConnectedAPI` proxies every method
  through `@moonproof/sdk`'s `WalletProvider`.
- For browser dApps, the **companion browser extension** does the
  `window.midnight['moonproof'] = ...` injection itself —
  end-users don't import the shim. The shim is for **native /
  Node / Bun midnight-js consumers** that don't have a `window`
  object but want to keep using `@midnight-ntwrk/dapp-connector-api`-shaped
  code.

## Security

Identical to ADR-0001 §Security, with these additions:

- **Deep-link param tampering**: `callback` URL is registered + must
  match an origin on the dApp's allow-list (per-origin
  `connect`-time entry). Mismatch → wallet refuses to redirect,
  shows an error screen.
- **Replay across transports**: `(origin, id)` LRU is shared by all
  three transports — a request replayed from deep-link after
  loopback returns gets `DUPLICATE_REQUEST`.
- **Origin spoofing on deep-link**: Android / iOS verify the
  registered scheme but not the calling app's identity by default.
  Mitigation: every privileged method always pops the modal — the
  user sees the `origin` claim and decides. Future: Android Custom
  Tabs / iOS Universal Links bind the origin to a verified domain.
- **Locked wallet**: every transport returns `WALLET_LOCKED` while
  `lockedProvider == true`.
- **Loopback bind**: stays loopback-only by construction. No change.

## Implementation status

| Piece | Status | Crate / package |
|-------|--------|-----------------|
| Loopback HTTP transport | Done | `crates/dapp-bridge` |
| ApprovalQueue + PermissionStore | Done (shared) | `crates/dapp-bridge` |
| frb wiring + read & privileged methods on live session | Done | `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs` |
| Deep-link transport (`moonproof://` + `app_links`) | Done | `apps/moonproof_wallet/bridge/rust/src/api/dapp.rs`, `apps/moonproof_wallet/lib/state/dapp_state.dart`, `apps/moonproof_wallet/lib/main.dart` |
| `@moonproof/sdk` `WalletProvider` + transport auto-selection | Done | `packages/sdk/src/wallet/{provider,transports/*}.ts` |
| `@moonproof/midnight-js-provider` (`InitialAPI` / `ConnectedAPI` shim) | Done | `packages/midnight-js-provider/src/index.ts` |
| ApprovalView Flutter modal | Done | `apps/moonproof_wallet/lib/views/approval_view.dart` |
| Settings → Connected dApps tile | Done | `apps/moonproof_wallet/lib/views/settings_view.dart` |
| URL scheme registration (`moonproof://`) | Done (iOS, macOS, Android); Linux/Windows desktop pending | `apps/moonproof_wallet/{ios,macos,android}/...` |
| Browser network chain (`connect(wallet, options?)`, HTTP proving & ZK key fetch) | Done | `packages/node/browser.js`, `packages/node/src/browser/network.rs`, `crates/contracts/src/providers/http_{proof,zk_config}.rs`, `crates/testkit/src/provider_chain.rs` |
| Companion browser extension | v1.x follow-up | `packages/moonproof-bridge-extension` |

## Implementation plan (this branch)

1. Write deep-link parser + frb fns alongside existing dApp module.
   Reuse `ApprovalQueue` + `PermissionStore`.
2. Add `app_links` to `pubspec.yaml`. Subscribe in `main.dart`.
3. Register URL scheme on each platform manifest.
4. Build `ApprovalView` Flutter modal (transport-agnostic; reads
   `DappRequestEvent` stream regardless of source).
5. Settings → Connected dApps tile (lists `PermissionStore.list()`,
   revoke buttons).
6. `@moonproof/sdk` `WalletProvider` w/ transport detection.
7. `@moonproof/midnight-js-provider` shim.
8. End-to-end: example Bun dApp using the SDK against the live
   wallet over loopback + a small Dart-side test that drives the
   deep-link path with a fake URL.
9. **Fast follow-up**: companion browser extension.

## References

- ADR-0001 (superseded by this).
- `@midnight-ntwrk/dapp-connector-api@4.0.1`.
- Draft [CAIP-372](https://github.com/ChainAgnostic/CAIPs/pull/372).
- Phantom / MetaMask deep-link patterns (referenced for callback
  URL convention).
