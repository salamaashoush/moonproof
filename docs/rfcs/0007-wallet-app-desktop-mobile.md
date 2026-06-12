# RFC 0007 — Moonproof Flutter SDK + reference wallet app for Midnight

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-05-01 |
| Phase | Two new surfaces: (1) `crates/flutter-sdk/` — generic Flutter SDK exposing `moonproof-runtime` / `moonproof-wallet` / `moonproof-prover` to ANY Flutter dApp, (2) `apps/moonproof_wallet/` — reference desktop+mobile wallet built on top of the SDK |
| Supersedes | The existing proof-server-only Dioxus shell in `crates/app/` |
| Builds on | the multi-language FFI work (multi-language FFI bridges — Flutter joins as a first-class supported host alongside Swift/Kotlin/Python/TS), the CLI/env RFC (implemented, removed) (CLI keystores), the providers-ergonomics refactor (typed providers), the cross-ecosystem FFI work (FFI seam — UniFFI consumer audience; Flutter takes a parallel `flutter_rust_bridge` channel) |

## Summary

Two deliverables, one stack:

1. **`crates/flutter-sdk/` — Moonproof Flutter SDK**. Generic Dart package that exposes `moonproof-wallet`, `moonproof-runtime`, `moonproof-prover`, `moonproof-keystore`, and `moonproof-indexer-client` to **any** Flutter dApp via [`flutter_rust_bridge`](https://github.com/fzyzcjy/flutter_rust_bridge). Cargo crate (workspace member) and Flutter package (publishable as `moonproof_sdk` on pub.dev) colocated in one directory — same structure `flutter_rust_bridge_codegen create` scaffolds. Joins Swift/Kotlin/Python/Ruby/C#/Go (UniFFI-driven, the cross-ecosystem FFI work) and TypeScript (napi-rs in `packages/native-*`) as a first-class supported host language under the multi-language FFI work's multi-language binding charter.
2. **`apps/moonproof_wallet/` — Reference wallet app**. Lace-class production wallet: desktop (macOS / Linux / Windows) + mobile (iOS / Android), Flutter UI, **with built-in proving and reactive indexer-driven sync**. Built on top of the SDK as one consumer among many — every API the wallet uses is part of the public SDK surface, so external dApps can replicate any wallet flow (build a transfer, sign, prove, submit, render history) with zero re-engineering.

Cleanly separating the two surfaces means: Flutter dApp authors get a usable SDK without inheriting wallet-specific UI scaffolding; wallet-specific code (router, theme, onboarding screens, settings) lives in pure Dart inside the wallet app and stays out of the SDK.

The current `crates/app/` ships a proof-server-with-approval-UI shell built on Dioxus. This RFC throws away that scope and rebuilds the app on the new stack. Existing primitives (`moonproof-keystore`, `moonproof-wallet`, `moonproof-runtime` redb stores, `moonproof-prover` ProverEngine) carry over unchanged.

The deliberate sacrifices: (1) two-language stack — Dart for UI, Rust for everything else — accepted in exchange for best-in-class mobile UX (Material/Cupertino native widgets), best-in-industry hot reload, and the most complete platform-plugin ecosystem of any cross-platform UI framework; (2) codegen step in the build (`flutter_rust_bridge_codegen generate`) wired into CI; (3) Flutter Linux desktop is the weakest of Flutter's six platforms — acceptable for our use case.

## Motivation

Midnight needs a wallet. Lace works on Cardano because it ships:

1. **First-run onboarding that doesn't assume CLI**: generate seed → display + verify → set password → log in. Or restore from seed phrase.
2. **Reactive UI**: balance + tx list update as chain produces blocks, no manual refresh.
3. **Built-in proving**: the wallet ships its own prover; users don't run a proof-server alongside.
4. **Cross-platform parity**: same wallet on desktop AND mobile.

What moonproof has today:
- Excellent Rust core (`moonproof-wallet`, `moonproof-runtime`, `moonproof-prover`) with all the cryptographic + indexer plumbing in place.
- A CLI that drives the core for power users.
- A Dioxus shell that exposes the proof server behind an approval UI — useful but **not a wallet**. The app pivot started in earnest sat on top of CLI-managed keystores, polled the indexer every 15s, and offered no onboarding — half-baked.

The gap: a wallet end-users can install and use without ever opening a terminal. This RFC fills that gap.

### Stack-choice rationale

This RFC's stack pick (**Flutter + flutter_rust_bridge + Rust core**) was selected after surveying every credible cross-platform UI option. The full ranking was:

| Stack | Mobile UX | Desktop UX | Rust integration | Stack maturity | Verdict |
|---|---|---|---|---|---|
| **Flutter + flutter_rust_bridge** | ✓ native widgets, best-in-class | ✓ solid (Linux weakest) | ✓ via `flutter_rust_bridge` (production-proven, ~5k★) | very mature | **chosen** |
| RN + Tauri 2 | ✓ native widgets | ✓ Rust-native shell | ✓ UniFFI (mobile) + direct (Tauri) | both mature | strong runner-up; loses on **two UI codebases** |
| Slint + Rust | partial | ✓ Qt-like | ✓ direct Rust | mature embedded; mobile newer | loses on **commercial license cost** + mobile feel |
| Dioxus 0.7 + Rust | webview-based, not native widgets | webview | ✓ direct Rust | active | loses on **mobile feel** + ~3 weeks of platform shims |
| Native (SwiftUI / Compose / Tauri) via Crux | best-in-class | best-in-class | ✓ shared core, native UIs | mature pieces | loses on **3 UI codebases** |
| Qt + cxx-qt | partial QML | ✓ best polish | thin C++ layer | mature | **iOS LGPL collision** disqualifies for app stores |
| Pure Rust UI engines (Iced / Floem / xilem / Makepad / Ply) | mostly desktop-only or too young | desktop OK | direct Rust | varies; mostly pre-1.0 | none cover mobile + missing platform shims (keychain, biometric, deep-link, camera) |

**Why Flutter wins for a wallet specifically**:
- Wallet UX is mobile-first; Flutter's native-widget rendering on iOS + Android beats every webview-based option.
- Flutter Plugin ecosystem covers every platform integration we need (`flutter_secure_storage`, `local_auth`, `app_links`, `mobile_scanner`, `flutter_blue_plus`, etc.) — zero hand-written platform shims for the v1 cut.
- `flutter_rust_bridge` is production-proven across multiple shipping ZK / crypto wallets; not experimental.
- Two-language stack is a real cost but pays off in finished-product polish.

**Why not RN + Tauri**: best mobile but two UI codebases (RN mobile + Tauri desktop, or RN-Web for the latter with rendering quirks). Flutter's single UI codebase covering both wins on engineering velocity.

**Why not all-Rust UI**: no Rust framework matches Flutter's polish + ecosystem in 2026. The closest (Slint) needs a commercial license; the rest force us to write our own keychain/biometric/deep-link/camera shims — months of platform code other stacks give us free.

### What rivals look like

| Wallet | Stack | Mobile | Desktop | Built-in proof-gen |
|---|---|---|---|---|
| Lace (Cardano) | Browser extension (React + WASM) | No | Browser only | No (offloaded) |
| Phantom (Solana) | RN + browser ext | Yes | Browser ext | No |
| MetaMask (EVM) | RN + browser ext | Yes | Browser ext | No |
| Trust Wallet | RN | Yes | No | No |
| Argent (StarkNet) | RN | Yes | No | Partial (account abstraction) |
| Cake Wallet (Monero) | **Flutter** | Yes | Yes | No (uses Monero CLI as subprocess) |
| **Moonproof Wallet (this RFC)** | **Flutter + Rust** | Yes | Yes | **Yes (in-process via Rust ProverEngine)** |

No production ZK-wallet ships in-process proving today. Moonproof has the Rust ProverEngine; this RFC ships it inside the wallet binary so the wallet generates proofs locally for every tx. That is the **product differentiator**: Midnight users don't have to trust (or even configure) an external proof server.

## Goals and non-goals

### Goals

1. **Onboarding without CLI**: first-run flow generates or restores a wallet end-to-end, with zero project-config dependency.
2. **Reactive sync**: balance + history reflect chain state without manual refresh; sync is event-driven via Rust `Stream<SyncEvent>` → Dart `Stream`.
3. **In-process proving**: every tx the wallet submits is proved locally by `moonproof-prover`'s `ProverEngine`. Remote proof-server is optional, picked in Settings.
4. **Cross-platform**: one Flutter UI codebase, ships to macOS / Linux / Windows / iOS / Android. No platform-specific UI branches except where Cupertino vs Material adapts naturally.
5. **Single redb file shared with CLI**: `<data-dir>/moonproof/wallet.redb` carries wallet snapshots, contract private states, signing keys, tx history, pending txs. App + CLI read + write the same file.
6. **Hardware wallet path**: design accommodates Ledger / Keystone integration as a follow-up via the Rust `Signer` trait + Flutter Bluetooth/USB plugins.
7. **dApp connectivity**: app exposes a CIP-30-style or WalletConnect-style API so external dApps can request signatures + proofs through the wallet.

### Non-goals

- **Browser extension build target.** Flutter has no browser-extension renderer. `flutter web` ships PWA-style — possible if pursued, not v1.
- **Multi-chain support.** Midnight wallet, not chain-agnostic. No EVM/Cardano/Solana/Bitcoin.
- **In-app DEX / swap / NFT marketplace.**
- **Full hardware-wallet support in v1**. Architecture accommodates; ship later.
- **Cloud backup / recovery.** Users own seed phrases; we never see them.

## Background research

### Flutter — what's free, what's not

- **Cross-platform**: same Dart codebase ships to iOS / Android / macOS / Linux / Windows / Web. Native rendering on each platform via Skia (Material) or Impeller on iOS (Apple's recommendation).
- **Material 3 + Cupertino widgets**: built-in widget libraries match each platform's design language. `Theme.of(context).platform` switches automatically.
- **Hot reload**: best DX in any UI framework today. Save Dart file → UI updates in <1s, preserves widget state. Mobile + desktop.
- **Async / Streams**: first-class. Dart's async/await + Stream API maps cleanly onto Rust `async fn` + `Stream` via flutter_rust_bridge.
- **State management**: many options (Provider, Riverpod, Bloc). This RFC picks **Riverpod** for its testability + structured async.
- **Plugin ecosystem**: 30k+ plugins on pub.dev. Every wallet platform integration we need has a maintained plugin.
- **Production at scale**: Google Pay, BMW infotainment, Toyota, Alibaba, eBay, Reflectly, Nubank — Flutter ships at every scale.

### `flutter_rust_bridge` — what's free

- **Generates Dart bindings from Rust API**: write `pub fn foo(...) -> Result<...>` in Rust, get `Future<...> foo(...)` in Dart, no hand-written FFI boilerplate.
- **Async + streams**: Rust `async fn` → Dart `Future`; Rust `Stream<T>` → Dart `Stream<T>`. Wallet sync coroutine maps directly.
- **Complex types**: enums, structs, `Result`, `Option`, `Vec`, `HashMap` — codegen produces idiomatic Dart equivalents.
- **Error mapping**: Rust `Result<T, MyError>` → Dart `MyError` exception class (or freezed sealed class).
- **Cross-platform**: handles iOS / Android / macOS / Linux / Windows / Web target codegen automatically.
- **Production proven**: ~5k GitHub stars, multiple shipping crypto / ZK wallets use it.
- **Codegen workflow**: `flutter_rust_bridge_codegen generate` runs on `cargo check` of the bridge crate; CI gating enforces "Dart bindings up-to-date with Rust".

### Lace's lessons

The Cardano wallet has been in production since 2023; their public engineering posts document several pain points that map to Midnight:

1. **Sync UX is the differentiator.** Users perceive wallet quality through "is my balance accurate" — sync robustness > feature surface.
2. **Mnemonic verify after generation.** Users don't write down seeds unless forced. Lace's "type words 3, 7, 14" verification step blocks them from skipping. **We adopt this.**
3. **Background sync runs continuously.** Lace's renderer process keeps a websocket open to chain-follower; balance updates push without user action.
4. **Hardware wallet integration is hard.** Ledger Cardano-app gating + USB transport quirks consumed quarters. We design the secret-key boundary correctly from day 1 so a future Ledger integration doesn't require an architectural redo.

### Built-in proving

`moonproof-prover::ProverEngine` is already process-embeddable — `EngineProvingProvider::new(Arc<ProverEngine>)` and `finalize_recipe` work end-to-end without an external server. Today's CLI path uses this exact wiring. The Flutter app inherits it via the bridge: `proveTx(...)` Rust async fn → Dart `Future<ProvenTx>`.

The catch: `ProverEngine` needs SRS files (~800 MB total). Two options:

- **Ship SRS bundled** — wallet binary balloons to ~800 MB. Hard sell on mobile App Store size limits.
- **Lazy-fetch SRS** — first-time prove pulls SRS files from the Midnight S3 bucket; cached locally. ~30s on Wi-Fi, several minutes on cellular, then free.

We ship lazy-fetch with a clear "downloading proving keys (one-time setup)" UI on first send.

## Design

### Repo layout

Convention: `packages/` is reserved for the **TypeScript / npm workspace** (`packages/native-*` for napi-rs, `packages/sdk` for the TS umbrella). Flutter SDK is **NOT** an npm artefact — it lives under `crates/` alongside other Rust workspace members. Flutter package + Rust binding crate are colocated in one directory (mirrors the `packages/native-*` pattern of co-locating Rust + host-language artefacts in one dir, just under `crates/` since Flutter is unrelated to the JS workspace).

```
moonproof/
├── crates/
│   ├── flutter-sdk/                # NEW — the Flutter SDK (Rust binding + Dart package, colocated)
│   │   ├── Cargo.toml              # Rust crate root — workspace member
│   │   ├── src/                    # Rust side: flutter_rust_bridge facade
│   │   │   ├── lib.rs              # #[frb(...)] re-exports
│   │   │   ├── api/
│   │   │   │   ├── keystore.rs     # exposes moonproof-keystore
│   │   │   │   ├── wallet.rs       # exposes moonproof-wallet
│   │   │   │   ├── send.rs         # exposes moonproof-wallet-session::send
│   │   │   │   ├── sync.rs         # exposes moonproof-wallet-session::sync (Stream)
│   │   │   │   ├── runtime.rs      # exposes moonproof-runtime
│   │   │   │   ├── prover.rs       # exposes moonproof-prover
│   │   │   │   └── indexer.rs      # exposes moonproof-indexer-client
│   │   │   └── errors.rs           # sealed error variants per area
│   │   ├── flutter_rust_bridge.yaml
│   │   ├── pubspec.yaml            # Dart side — published as `moonproof_sdk`
│   │   ├── lib/                    # Dart side
│   │   │   ├── moonproof_sdk.dart  # public re-exports
│   │   │   ├── src/
│   │   │   │   ├── bridge_generated.dart   # auto-generated by frb codegen
│   │   │   │   ├── client.dart              # Moonproof entry point
│   │   │   │   ├── keystore/                # idiomatic Dart wrappers
│   │   │   │   ├── wallet/
│   │   │   │   ├── send/
│   │   │   │   ├── sync/                    # sealed SyncEvent + Stream<SyncEvent>
│   │   │   │   ├── contract/
│   │   │   │   ├── prover/
│   │   │   │   ├── indexer/
│   │   │   │   ├── types/                   # extension types + freezed records
│   │   │   │   └── errors/                  # typed exception hierarchy
│   │   ├── test/                            # Dart unit + integration tests
│   │   ├── ios/, android/, macos/, linux/, windows/  # native build hooks per Flutter platform
│   │   └── README.md
│   ├── wallet-session/             # NEW — extracted shared Rust lib (CLI + Flutter SDK both consume)
│   │   ├── src/lib.rs
│   │   ├── src/chain.rs            # WalletSession, sync_wallet, sync_wallet_persisted
│   │   ├── src/send.rs             # submit_signed_recipe + recording
│   │   └── src/network.rs          # NetworkConfig, URL resolvers
│   ├── app/                        # REMOVED — replaced by apps/moonproof_wallet
│   ├── cli/
│   │   └── src/wallet/chain.rs     # gutted — re-exports wallet-session::chain
│   └── ...
├── apps/
│   └── moonproof_wallet/           # NEW — reference Flutter wallet app
│       ├── lib/                    # Dart UI code (depends on crates/flutter-sdk via path dep)
│       │   ├── main.dart
│       │   ├── app.dart
│       │   ├── router/
│       │   ├── views/
│       │   ├── widgets/
│       │   └── state/              # Riverpod providers
│       ├── ios/
│       ├── android/
│       ├── macos/
│       ├── linux/
│       ├── windows/
│       └── pubspec.yaml
└── packages/                       # UNCHANGED — JS/TS workspace only
    ├── native-runtime/
    ├── native-wallet/
    ├── native-proof/
    ├── native-indexer/
    └── sdk/
```

**`crates/wallet-session/`** — Rust shared lib for session orchestration (open node, sync, submit, record). Both CLI and `crates/flutter-sdk` depend on it. No UI knowledge inside.

**`crates/flutter-sdk/`** — Single directory holding both the Rust binding crate (Cargo.toml + src/) AND the Flutter package (pubspec.yaml + lib/ + per-platform native build hooks). Crate-name `moonproof-flutter-sdk` (Cargo workspace member); Flutter package-name `moonproof_sdk` (publishable to pub.dev). The Rust side imports from `moonproof-wallet`, `moonproof-runtime`, `moonproof-prover`, `moonproof-keystore`, `moonproof-indexer-client`, `moonproof-wallet-session`. `flutter_rust_bridge_codegen generate` writes Dart bindings into `lib/src/bridge_generated.dart`.

Why Cargo.toml + pubspec.yaml in the same directory: this is the documented `flutter_rust_bridge` template layout (see `flutter_rust_bridge_codegen create`). The two manifests don't conflict — Cargo ignores `lib/`, Flutter ignores `src/` and `Cargo.toml`. `cargo build -p moonproof-flutter-sdk` builds the Rust cdylib; `flutter build` from inside `crates/flutter-sdk/` builds the Dart package + links the cdylib.

**`apps/moonproof_wallet/`** — Reference Flutter wallet app. Depends on `crates/flutter-sdk` via `dependencies: { moonproof_sdk: { path: ../../crates/flutter-sdk } }` in `pubspec.yaml`. Wallet-specific UI / router / theme / settings live here, not in the SDK.

**`packages/`** stays untouched — TS/JS workspace only.

### Flutter SDK public surface

The SDK is the supported integration point for any third-party Flutter dApp on Midnight. Joins UniFFI hosts (Swift/Kotlin/Python/Ruby/C#/Go) and TypeScript (`packages/sdk`) as a first-class supported language under the multi-language FFI work's multi-language binding charter — but **the Dart surface is designed to feel like Dart, not transliterated Rust**. We deliberately move past the patterns the early UniFFI + napi bindings settled on (bytes-as-host-strings, manual From/Into shadow types, free functions mirroring Rust modules, stringly-typed errors) and adopt modern Dart 3.x idioms throughout.

#### Anti-patterns we explicitly reject

The existing UniFFI (`crates/ffi/src/`) and napi-rs (`packages/native-*/src/`) bindings — frozen by their generators' constraints — settled on patterns that don't translate to a high-quality Dart developer experience:

- **Bytes-shaped storage-bound types** (`Buffer` in napi, `Vec<u8>` in UniFFI). Hosts call `tagged_serialize` / `tagged_deserialize` themselves on every interaction. Dart users would never accept this.
- **One file per Rust module** (`facade_transfer.rs`, `facade_swap.rs`, `dust_recipes.rs`, ...). Mirrors the Rust crate layout 1:1, hostile to host-language navigation.
- **Free functions instead of cohesive objects**. Hosts call `wallet_create_session(...)`, `wallet_get_balance(session, ...)`, `wallet_subscribe_sync(session, ...)` — no method dispatch, no autocomplete affordances.
- **Stringly-typed errors** (`Error::from_reason(format!(...))`). Hosts pattern-match on string contents.
- **Manual From/Into shadow enums** for every `enum` that crosses the boundary (see `Role` in `packages/node-wallet/src/hd.rs`).

The Flutter SDK rejects every one of these.

#### Dart 3 idioms the SDK uses

1. **`sealed class` + pattern matching** — every event/error/status/result type is a sealed hierarchy with exhaustive `switch` expressions. Replaces enum-with-data + ad-hoc result codes.
2. **`extension type`** — zero-cost wrappers for strong typing of primitives (TxHash, Bech32 address, Mnemonic, AmountU128). Replaces "string is enough".
3. **`freezed`** for every data class — auto `copyWith`, value equality, `hashCode`, JSON. Replaces hand-rolled boilerplate.
4. **Streams as the primary reactive surface** — never poll-then-Future. Replaces "call `getBalance` every 15 seconds".
5. **One cohesive entry-point object** (`Moonproof.init(config)`) — replaces "soup of free functions".
6. **Typed exception hierarchy** for hot-path errors; `sealed class Result<T>` only when the domain genuinely has multiple non-error outcomes.
7. **Cascade-builder syntax** — `..` operator. Replaces the Rust-style `.with_x().with_y().build()` chain.
8. **Resource lifecycle via `AsyncDisposable`** — every native-handle-holding type implements `Future<void> close()`. SDK ships `useScoped` helper for try-with-resources.
9. **Records `(a, b, c)`** for ad-hoc tuples (e.g. block hash + height pair). No more "two-field struct" boilerplate.
10. **Plain `Stream` + `ValueStream`** for reactive surfaces. State management is the consumer's choice — Riverpod, Bloc, vanilla `setState`, ChangeNotifier all consume `Stream` natively.
11. **No bytes in the public surface** — `UnprovenTx`, `ProvenTx`, `FinalizedTx` are opaque Dart types (mirroring the providers-ergonomics refactor typed phases). `toBytes()` / `fromBytes()` only when the user genuinely needs to round-trip through external storage.
12. **Dart-natural module layout** — `lib/src/{keystore,wallet,send,sync,contract,prover,indexer,types,errors}/` grouped by Dart-consumer concept, not by Rust source file.

#### API sketch — idiomatic Dart 3

```dart
// crates/flutter-sdk/lib/moonproof_sdk.dart
import 'package:moonproof_sdk/moonproof_sdk.dart';

// =============================================================
// 1. Cohesive entry-point — no bare free functions
// =============================================================

final moonproof = await Moonproof.init(
  config: const MoonproofConfig.testnet(
    proving: ProvingBackend.local(),  // or .remote(url: ...)
    dataDir: null,                    // null = platform default
  ),
);

// =============================================================
// 2. Keystore CRUD — pure Dart entry, no UI assumptions
// =============================================================

// `Mnemonic` is an extension type — zero runtime cost, type-safe.
final mnemonic = await moonproof.mnemonics.generate(words: 24);
// Throws InvalidMnemonic on bad checksum/word — typed exception, not string.
final restored = Mnemonic.parse('abandon abandon ...');

final keystore = await moonproof.keystores.create(
  name: 'alice',
  password: 'super-secret',
  mnemonic: mnemonic,
  network: NetworkId.testNet,
);

// Session = AsyncDisposable; secret keys live behind this handle only.
final Session session = await keystore.unlock(password: 'super-secret');

// =============================================================
// 3. Strong-typed addresses + balances via extension types
// =============================================================

// All extension types — same memory layout as their primitive,
// type-safe at the API edge.
final Bech32 night = session.addresses.night;
final Bech32 shielded = session.addresses.shielded;

// AmountU128 wraps BigInt with display helpers. Never bare ints
// for token values.
final WalletBalances balances = session.balances.value; // last-known
print(balances.nightAvailable.displayNight); // "12.345 NIGHT"

// =============================================================
// 4. Reactive sync via sealed SyncEvent + pattern matching
// =============================================================

final StreamSubscription sub = session.events.listen((SyncEvent evt) {
  // Exhaustive switch — Dart 3 enforces every case is handled.
  switch (evt) {
    case BalanceUpdated(:final balances):
      ui.refreshBalances(balances);
    case ProgressUpdated(:final progress):
      ui.refreshProgress(progress);
    case SyncStatusChanged(status: SyncStatus.synced):
      ui.showSyncedBadge();
    case SyncStatusChanged(status: SyncStatus.syncing):
      ui.showSyncingBadge();
    case SyncStatusChanged(status: SyncStatus.reconnecting):
      ui.showReconnectingBadge();
    case SyncFailed(:final cause):
      switch (cause) {
        case NetworkUnavailable():     ui.showOffline();
        case ProtocolMismatch(:final version): ui.promptUpgrade(version);
        case IndexerRejected(:final message): ui.showError(message);
      }
  }
});

// Streams are also exposed as last-value-cached observables for
// straight UI binding:
final ValueStream<WalletBalances> balanceStream = session.balances;
// `ValueStream` carries the current value synchronously for first
// paint — Riverpod / Bloc / vanilla setState all consume it cleanly.

// =============================================================
// 5. Send — typed exceptions, never error codes
// =============================================================

try {
  final FinalizedTx tx = await session.send.transfer(
    to: Bech32('addr_test1qz...'),
    amount: AmountU128.night('1.5'),    // parses + scales to smallest unit
    waitFor: SubmissionStage.inBlock,
  );
  print(tx.hash);                         // TxHash extension type
  print(tx.block?.height);                // (Bech32, int)? record
} on InsufficientFunds catch (e) {
  ui.showError('Need ${e.required.displayNight}, have ${e.available.displayNight}');
} on InvalidAddress catch (e) {
  ui.showError('Address ${e.input} failed: ${e.reason}');
} on ProverFailed catch (e) {
  ui.showError('Proving failed: ${e.detail}');
} on NetworkUnavailable {
  ui.showOffline();
}

// =============================================================
// 6. Contract deploy / call — cascade builders, opaque handles
// =============================================================

final providers = (ContractProvidersBuilder(session)
      ..zkConfig = FileSystemZkConfig.fromPath('./zk/')
      ..proofBackend = ProofBackend.local())
    .build();

// `DeployedContract` is an opaque handle. No bytes in user-facing API.
final DeployedContract counter = await moonproof.contracts.deploy(
  providers: providers,
  ir: RuntimeIr.fromCborFile('./counter/runtime-ir.cbor'),
  constructorArgs: const {},
);

// Streams of state changes — reactive contract data.
final Stream<ContractState> stateChanges = counter.observeState();

final CallResult result = await counter.call(
  circuit: CircuitId('increment'),
  args: const [],
);

// =============================================================
// 7. Standalone proving (no wallet, no chain) — for proof-server-style dApps
// =============================================================

final ProverEngine prover = await ProverEngine.local();
final ProvedPreimage proof = await prover.prove(preimage);

// =============================================================
// 8. Direct indexer access — for read-only block explorers / dashboards
// =============================================================

final IndexerClient indexer = await IndexerClient.connect(
  uri: Uri.parse('https://indexer.testnet.midnight.network/api/v4/graphql'),
);
final Stream<UnshieldedTx> txs = indexer.unshieldedTransactions(
  address: Bech32('addr_test1qz...'),
  fromIndex: 0,
);

// =============================================================
// 9. Tx history + pending — last-value-cached streams
// =============================================================

final ValueStream<List<TxHistoryEntry>> history = session.history.entries;
final ValueStream<List<PendingTx>> pending = session.pending.entries;

// =============================================================
// 10. Lifecycle — explicit close, no GC for native handles
// =============================================================

await sub.cancel();
await session.close();    // drops the unlocked wallet from the registry
await counter.close();
await indexer.close();
await moonproof.close();
```

Trace of the deliberate Dart-3-isms used above:
- **`sealed`** — `SyncEvent`, `SyncFailure`, exception hierarchies under `MoonproofError`.
- **`extension type`** — `Bech32`, `TxHash`, `Mnemonic`, `AmountU128`, `CircuitId`, `PrivateStateId`.
- **Pattern matching** in `switch` — every event/error consumer.
- **Records** — `tx.block` returns `(Bech32, int)?` not a named class.
- **freezed** — `WalletBalances`, `WalletProgress`, `WalletAddresses`, `SubmissionResult`, `FinalizedTxData`.
- **Cascade builders** — `ContractProvidersBuilder`.
- **`AsyncDisposable`** — `Session`, `DeployedContract`, `IndexerClient`, `Moonproof`.
- **Stream-first** — `session.events`, `session.balances`, `counter.observeState()`.
- **Typed exceptions** — `InsufficientFunds`, `InvalidAddress`, `ProverFailed`, `NetworkUnavailable`.

#### What's NOT in the SDK

The SDK is a **library**, not a kit-of-screens. The wallet app (`apps/moonproof_wallet/`) keeps:

- Mnemonic display + verify UI flow.
- Onboarding screens (Welcome / Create / Restore / Import).
- Settings UI.
- Theme / router / Riverpod providers.
- Address book CRUD UI.
- dApp approval modal UI.

The SDK provides the primitives (`Mnemonic.generate`, `Mnemonic.parse`, `Keystore.create`, ...); UI flow is the consumer's job. Other Flutter dApps build their own UI on top.

#### What an external dApp can build with this SDK

- **Read-only block-explorer** — `IndexerClient` only.
- **Faucet UI** — `Keystore.unlock` + `session.send.transfer`.
- **Contract-specific dApp** (NFT minter, DEX, ...) — `ContractProvidersBuilder` + `moonproof.contracts.deploy/call`. Bring-your-own-wallet via the dApp-connector approval flow.
- **Standalone proof-generator** — `ProverEngine` only.
- **Custom wallet** — re-uses every wallet primitive, ships its own UI.


### Onboarding flow

#### First-run detection

On app launch, the bridge calls `moonproof.keystores.list() -> Vec<WalletListing>`. UI route:

- No keystores **and** no wallet snapshot → **Welcome** screen.
- One or more keystores → **Wallets** screen (pick + unlock).
- Single keystore + cached unlock in OS keychain (via `flutter_secure_storage` reading a wallet-derived key) → auto-unlock + jump to **Home**.

#### Welcome screen

Three primary actions, no other chrome:

- **Create new wallet** → `CreateWalletFlow`
- **Restore from seed phrase** → `RestoreWalletFlow`
- **Import keystore file** → `ImportKeystoreFlow` (advanced — `file_picker` + password)

Footer: "Have a CLI keystore? It'll show up in the Wallets tab automatically — both share the same data directory."

#### CreateWalletFlow (5 steps)

1. **Set wallet name + password** — name is local-only; password protects the on-disk keystore (Argon2id+AES via `moonproof-keystore`).
2. **Display seed phrase** — 24-word BIP39 mnemonic shown on a single screen. "I've written it down" checkbox required to advance. Screen-recording detection blocks the screen on iOS via `flutter_screen_protector`.
3. **Verify seed phrase** — show 4 random word positions out of 24; user types each correctly. Wrong → re-show seed. Type-ahead from BIP39 wordlist via `mnemonic_phrase` package or local list.
4. **Choose network** — dropdown (Mainnet / Testnet / Local-dev). Defaults to Testnet to prevent fund loss; mainnet requires acknowledging "I understand this is real funds".
5. **Save + log in** — bridge call `moonproof.keystores.create(name, password, mnemonic, network) -> ActiveSession`. Inside Rust: derive seed → derive addresses → seal keystore (`build_encrypted_seed`) → write to `~/.moonproof/keystores/<name>.json` → return session summary. Dart updates `WalletState` provider → router pushes `Home`.

Mnemonic is **never persisted** — only the derived 64-byte seed (under Argon2id+AES). Mnemonic stays in Dart memory only between display and verify; explicitly cleared after Save.

#### RestoreWalletFlow (3 steps)

1. **Set wallet name + password**.
2. **Enter seed phrase** — 24 input cells with autocomplete from BIP39 wordlist; paste-from-clipboard accepts space-separated phrases. Validation: BIP39 checksum check on submit (via Rust `Mnemonic.parse`).
3. **Choose network + save** → bridge call `moonproof.keystores.restore(name, password, mnemonic, network) -> ActiveSession` → log in.

#### ImportKeystoreFlow (advanced)

1. `file_picker` → select `*.json` keystore.
2. Password prompt → bridge `moonproof.keystores.importFile(path, password) -> ActiveSession` → log in.

### Reactive sync

Replace polling with a **long-lived Rust background task** exposing a `Stream<SyncEvent>` to Dart:

```rust
// crates/flutter-sdk/src/api/sync.rs
#[frb(stream)]
pub fn subscribe_sync_events(session: ActiveSessionHandle) -> Stream<SyncEvent> {
    // Implementation in crates/wallet-session/src/chain.rs
    // Three independent indexer subscriptions (unshielded / shielded / dust)
    // multiplexed into one event stream.
    moonproof_wallet_session::subscribe_sync_events(session)
}

#[frb]
pub enum SyncEvent {
    BalanceUpdated(WalletBalances),
    ProgressUpdated(WalletProgress),
    SyncStatus(WalletSyncStatus),
    Error(String),
}
```

In Dart:

```dart
// lib/state/sync_provider.dart
final syncEventsProvider = StreamProvider.autoDispose((ref) {
  final session = ref.watch(activeSessionProvider);
  return session != null
    ? bridge.subscribeSyncEvents(session: session)
    : const Stream.empty();
});
```

The Rust side holds three independent indexer subscriptions for the active wallet:

1. `unshieldedTransactions(address)` — push-driven balance updates.
2. `shieldedTransactions(viewingKey)` — push-driven shielded balance.
3. `dustLedgerEvents(account)` — push-driven dust accrual.

Each subscription:
- Resumes from `applied_index + 1` on reconnect (using the existing snapshot infrastructure).
- Folds incoming ticks into a running `FacadeState` mirror.
- Emits `SyncEvent::BalanceUpdated` / `ProgressUpdated` / `SyncStatus` only when state changes.
- Reconnects on websocket drop with exponential backoff (1s → 2s → 4s → ... → 60s cap).

This is genuinely event-driven: the UI shows a balance update within a block-time of a NIGHT receive.

#### Sync indicator UI

Header bar shows three states with a colored dot:
- 🟢 **Synced** — caught up, websocket healthy.
- 🟡 **Syncing** — drain in progress; show `applied / highest`.
- 🔴 **Reconnecting** — websocket dropped; backoff timer visible.

### Built-in proving

#### Proving backend selection

Three modes, picked in **Settings → Proving**:

- **Local (default)** — in-process `ProverEngine`. SRS lazy-fetched on first prove + cached at `<data-dir>/moonproof/srs/`.
- **Remote** — HTTPS proof-server URL. User-configurable. Useful for low-end mobile devices that can't run the prover locally.
- **Local + serve** — in-process prover **plus** an embedded HTTP proof-server bound to `127.0.0.1:6300`. Lets other dApps on the same machine use this wallet as their prover.

The wallet always tries Local first when configured Local; falls back to Remote with a clear error banner if Local proving fails (SRS download failed, OOM, etc.).

#### SRS lazy-fetch on first send

User flow on mobile:

1. User taps **Send**.
2. Bridge `prepare_proving() -> Stream<ProvingPrepEvent>` reports current SRS state.
3. Modal: "First-time setup — downloading 800 MB proving keys. ~5 minutes on cellular, ~30 seconds on Wi-Fi. Continue?"
4. Rust progress events stream into a Dart `LinearProgressIndicator`.
5. Cached forever; subsequent sends are instant.

Desktop: same flow, less drama.

### Reactive UI primitives

#### State store (Riverpod)

```dart
// lib/state/wallet_state.dart
class WalletState {
  final ActiveKeystore? active;
  final NetworkConfig network;
  final WalletAddresses addresses;
  final WalletBalances balances;
  final WalletProgress progress;
  final WalletSyncStatus syncStatus;
  final List<TransactionHistoryEntry> txHistory;
  final List<PendingTransactionEntry> pendingTxs;
  final ProvingBackend provingBackend;
  final List<DappRequest> dappRequests;
  final String? lastError;
}

final walletStateProvider = StateNotifierProvider<WalletStateNotifier, WalletState>(
  (ref) => WalletStateNotifier(ref),
);
```

The `WalletStateNotifier` listens to:
- `subscribe_sync_events` stream → updates balances / progress / syncStatus.
- `subscribe_tx_history` stream → updates txHistory list.
- `subscribe_pending_txs` stream → updates pendingTxs list.
- `subscribe_dapp_requests` stream → updates dappRequests list.

Every signal is updated only by the corresponding stream; views read.

#### Component library (Dart widgets)

Built on Material 3 + Cupertino adaptive widgets where appropriate:

- `MoonproofButton { variant, loading, onPressed }`
- `MoonproofModal { open, onClose, child }`
- `MoonproofField { label, validator, controller }`
- `CopyButton { value, label }` — uses `Clipboard.setData` + auto-clear via `Timer`
- `ConfirmationSheet { title, body, onConfirm, onCancel }` — `showModalBottomSheet`
- `AmountInput { token, onChange }` — `intl` formatting + i128-safe parsing
- `AddressInput { onChange, addressBook }` — bech32 parse on input
- `QrDisplay { value }` — `qr_flutter`
- `QrScanner { onScan }` — `mobile_scanner` (mobile-only widget)
- `TxRow { entry, onTap }`
- `SyncIndicator { status }`
- `MnemonicWordCell { word, index, editable }`

Theming via Material 3 `ThemeData.dark()` / `ThemeData.light()` + system theme follow.

### Screens

```
Welcome
  → Create flow (5 steps)
  → Restore flow (3 steps)
  → Import flow

Home (post-login)
  - Header: wallet name + network badge + sync indicator
  - Balance cards (NIGHT, DUST, Shielded NIGHT, custom tokens)
  - Recent activity preview (last 5 entries)
  - Quick actions (Send / Receive / Sync now)

Wallets
  - List of installed wallets
  - "Switch to <name>" / "Lock" / "Forget"
  - "+ Create" / "↺ Restore" / "📁 Import" buttons

Send
  - Amount + token + recipient (with QR scan on mobile via mobile_scanner)
  - Address-book picker
  - Memo (when supported by protocol)
  - Confirmation sheet shows: amount + recipient + estimated DUST fee + final NIGHT balance after
  - Built-in-proving banner: "Proving locally — first run downloads keys"

Receive
  - QR code of unshielded address (qr_flutter)
  - Tabs: Unshielded / Shielded / Coin pubkey / Encryption pubkey
  - "Copy" button per row
  - "Share" button (mobile, via share_plus)

Activity
  - Unified list of tx_history + pending_txs, newest first
  - Filter chips: All / Pending / Sent / Received
  - Tap → detail screen with tx hash, block, fees, raw bytes

Address Book
  - Save bech32 addresses with names
  - Edit / delete
  - Pickable from Send

Settings
  - Network: Mainnet / Testnet / Local-dev / Custom
  - Proving backend: Local / Remote / Local+serve
  - Theme: Auto / Light / Dark
  - Auto-lock timeout: 1m / 5m / 15m / Never
  - Biometric unlock toggle (mobile via local_auth)
  - "Show seed phrase" (re-prompts password)
  - "Change password"
  - "Forget this wallet"
  - Diagnostics: SRS path, db size, network endpoints, version + commit
  - Footer: link to GitHub + license

Approval (modal, dApp-connector flow)
  - Triggered by external dApp request
  - Shows requesting origin + asked-for action
  - Decoded tx: recipient, amount, fees
  - "Approve" / "Reject" buttons
```

### Hardware-wallet path (architecture only — implementation deferred)

Today the unlocked `FundedTestWallet` lives in a Rust `SessionRegistry`. Hardware-backed wallets never expose the seed; every signing operation must round-trip through the device.

Compatible architecture: `Signer` trait the send-flow takes instead of `FundedTestWallet` directly:

```rust
#[async_trait]
pub trait Signer: Send + Sync {
    async fn sign_recipe(&self, recipe: UnprovenTransactionRecipe) -> Result<SignedRecipe>;
    fn night_address(&self) -> &str;
    fn shielded_address(&self) -> &str;
}

pub struct LocalSigner { wallet: FundedTestWallet }     // current path
pub struct LedgerSigner { transport: LedgerTransport }  // future path
```

For the future `LedgerSigner`, Flutter side uses `flutter_blue_plus` (BLE) or `usb_serial` (USB) to talk to a Ledger; bridge call `prepare_signer_from_ledger(...)` instantiates the Rust transport. v1 ships only `LocalSigner`.

### dApp connectivity (CIP-30-equivalent)

Two channels, both routed to the same approval flow:

1. **Loopback HTTP** (always-on, scoped to localhost): a Rust server bound to `127.0.0.1:6301` exposes `POST /sign-tx` + `POST /prove`. dApps running on the same machine connect via `fetch`. CSP-friendly, no extension required.
2. **Deep-link / custom URL scheme** (`moonproof://`): dApps trigger `moonproof://sign-tx?payload=<base64>&callback=<url>`. The OS routes to the wallet (registered via `app_links` plugin); user approves; wallet POSTs result back to `callback`.

Both channels write to a Rust `SubscriptionRef<DappRequest>`; the Flutter side observes via `subscribe_dapp_requests` stream and renders the approval modal.

### Persistence

Single redb file at `<dirs::data_dir>/moonproof/wallet.redb`. Tables (already implemented):

- `meta` — encryption salt per account.
- `private_states` — per-contract private state.
- `signing_keys` — per-contract signing keys.
- `wallet_snapshots` — `WalletSnapshot` per account.
- `tx_history` — `TransactionHistoryEntry` per (account, tx-hash).
- `pending_tx` — `PendingTransactionEntry` per (account, tx-hash).
- `address_book` — NEW: per-account named contacts.
- `app_settings` — NEW: per-app-install settings (theme, auto-lock timeout, RPC overrides).

CLI shares the same file; both clients see the same wallet snapshots, tx history, pending txs.

### Security model

- **Seed material**: never written to disk in plaintext. BIP39 mnemonic shown once, zeroized after verify (Rust + Dart sides). Derived 64-byte seed sealed under Argon2id+AES into the keystore file.
- **Keystore at rest**: AES-256-GCM with Argon2id-derived key (`moonproof-keystore` already implements). Per-keystore random salt. AAD bound to file metadata.
- **redb at rest**: per-account AES-256-GCM (`moonproof-runtime` disk stores). PBKDF2 of wallet-derived material.
- **OS keychain**: `flutter_secure_storage` writes a wallet-derived key to Keychain (iOS/macOS), Keystore + EncryptedSharedPreferences (Android), Credential Manager (Windows), Secret Service (Linux). Same value Rust derives from the unlocked signing key — so opening the keychain on next launch yields the disk-store password without re-prompting.
- **Biometric unlock**: `local_auth` gates retrieval of the keychain value. Disabled by default; opt-in during onboarding.
- **Auto-lock**: `WalletStateNotifier` tracks last-interaction time; on timeout it calls bridge `lock_session()` which clears the Rust `SessionRegistry`. Re-unlock requires keychain or password.
- **No telemetry**: zero outbound network calls except indexer / node / SRS-fetch / proof-server (when configured Remote). No analytics, no crash reporting, no auto-update phone-home.
- **Mainnet refusal toggle**: settings checkbox "I want to use mainnet (real funds)" — defaults off. Without it, mainnet network is disabled in the dropdown.

## Implementation plan

### Phase 1 — Crate restructure (1-2 days)

1. Create `crates/wallet-session/` crate with `WalletSession`, `sync_wallet`, `sync_wallet_persisted`, `submit_signed_recipe`, `record_submission`, network resolver.
2. Move the contents of `crates/cli/src/wallet/chain.rs` + `crates/cli/src/wallet/private_state.rs` into the new crate.
3. CLI becomes a consumer; `crates/cli/src/wallet/chain.rs` re-exports the moved symbols for back-compat.
4. **Remove `crates/app/`** (the existing Dioxus shell). The proof-server binary lives in `crates/proof-server/` already and stays untouched.

**Exit**: `cargo build -p moonproof-cli -p moonproof-wallet-session` clean. CLI tests pass unchanged.

### Phase 2 — Flutter SDK scaffold (`crates/flutter-sdk/`) (4-6 days)

1. `cargo install flutter_rust_bridge_codegen`.
2. `flutter_rust_bridge_codegen create crates/flutter-sdk` — produces the colocated Cargo + Flutter project skeleton with both manifests at root.
3. Add `crates/flutter-sdk` to `[workspace] members` in the root `Cargo.toml`.
4. Wire codegen: `flutter_rust_bridge_codegen generate` reads `crates/flutter-sdk/src/api/*.rs` and writes `crates/flutter-sdk/lib/src/bridge_generated.dart`. Add `Justfile` target `just gen-flutter`.
5. Per-platform native lib build hooks land in `crates/flutter-sdk/{ios,android,macos,linux,windows}/` (auto-scaffolded by `flutter_rust_bridge_codegen create`).
6. Smoke test: `Mnemonic.generate(words: 24)` callable from a Dart unit test.
7. CI: `flutter analyze crates/flutter-sdk`, `flutter test crates/flutter-sdk`, `cargo test -p moonproof-flutter-sdk`.
8. README + per-API-area dartdoc.

**Exit**: `flutter test crates/flutter-sdk` passes against unit tests that exercise keystore + wallet + prover paths.

### Phase 2b — SDK API areas + idiomatic Dart wrappers (3-4 days)

Per-area facade work (each ~half a day):

1. `keystore.dart` — `Keystore.create`, `Keystore.list`, `Keystore.read`, `unlock`, `lock`, `changePassword`.
2. `mnemonic.dart` — `Mnemonic.generate`, `Mnemonic.validate`, `Mnemonic.fromPhrase`.
3. `wallet.dart` — `Session`, `session.balance`, `session.addresses`, `session.subscribeSyncEvents`, `session.submitTransfer`, `session.subscribeTxHistory`, `session.subscribePendingTxs`.
4. `runtime.dart` — `ContractProviders.builder`, `runtime.deployContract`, `runtime.callContract`, `runtime.findContract`.
5. `prover.dart` — `ProverEngine.fromEnv`, `prover.prove`, `prover.check`.
6. `indexer.dart` — `IndexerClient.connect`, `subscribeUnshieldedTransactions`, `subscribeShieldedTransactions`, `subscribeDustLedgerEvents`, `fetchChainParameters`.

Each area: bridge fn → idiomatic Dart wrapper that handles error mapping, defaults, and turns `Stream` into ergonomic Dart streams.

**Exit**: every public Rust capability documented above is callable + tested from Dart.

### Phase 2c — Reference wallet app scaffold (1-2 days)

1. `flutter create apps/moonproof_wallet --platforms=ios,android,macos,linux,windows`.
2. `pubspec.yaml`: `dependencies: { moonproof_sdk: { path: ../../crates/flutter-sdk } }`.
3. Smoke test: a "Hello Moonproof" home screen that calls `Mnemonic.generate(words: 24)` from the SDK and renders the phrase.
4. CI: `flutter analyze apps/moonproof_wallet`, `flutter test apps/moonproof_wallet`.

**Exit**: `flutter run -d macos` opens the wallet shell + invokes the SDK successfully.

### Phase 3 — Onboarding (4-5 days)

1. Bridge API: `list_wallets`, `create_wallet`, `restore_wallet`, `import_keystore`, `validate_mnemonic`, `unlock_wallet`, `lock_wallet`.
2. Riverpod providers: `walletListProvider`, `activeSessionProvider`, `walletStateProvider`.
3. Dart screens: `WelcomeView`, `CreateWalletView` (5 steps in a `PageView`), `RestoreWalletView` (3 steps), `ImportKeystoreView`.
4. Router (`go_router`): first-run detection drives `Welcome` vs `Wallets` vs auto-unlock.
5. Mnemonic display screen integrates `flutter_screen_protector`.

**Exit**: end user installs the app on a fresh machine, hits Welcome, walks through Create flow, lands on Home with a real address. Same for Restore from a known seed.

### Phase 4 — Reactive sync (4-5 days)

1. Bridge API: `subscribe_sync_events(session) -> Stream<SyncEvent>`, `manual_sync_now(session) -> Future<()>`.
2. Rust: long-lived `WalletSyncService` with three indexer subscriptions, reconnect-with-backoff, channel-bridged to flutter_rust_bridge stream.
3. Dart: `syncEventsProvider` listens to the stream; `WalletStateNotifier` updates state on each event.
4. Sync indicator widget pinned to header.
5. After-send hook: `submit_transfer` returns; `walletStateProvider` triggers a sync refresh.

**Exit**: receive NIGHT to the wallet from a separate machine; UI updates within block-time without manual interaction.

### Phase 5 — Send flow (3-4 days)

1. Bridge API: `submit_transfer(...) -> Future<SendOutcome>`, `prepare_proving() -> Stream<ProvingPrepEvent>`.
2. Dart: `SendView` form, validation, confirmation sheet (`showModalBottomSheet`).
3. SRS lazy-fetch progress modal.
4. Address book wiring (save inline; pick from book).
5. QR scanner widget (`mobile_scanner`) on Send mobile.

**Exit**: user sends NIGHT to a bech32 address with confirmation; address book persists; mobile camera scans QR codes.

### Phase 6 — Activity + Receive (2-3 days)

1. Bridge API: `subscribe_tx_history(session)`, `subscribe_pending_txs(session)`.
2. Dart: `ActivityView` with filter chips, `TxDetailView`.
3. `ReceiveView` with `qr_flutter` + `share_plus`.

**Exit**: every send + receive shows in Activity within seconds; QR display works on Receive.

### Phase 7 — Settings + diagnostics (2 days)

1. Bridge API: `get_settings`, `set_settings`, `change_password`, `export_mnemonic` (gated by re-prompt), `forget_wallet`.
2. Dart: `SettingsView` with all controls.
3. Biometric unlock wiring (`local_auth`).

**Exit**: every setting persists; "Show seed phrase" re-prompts password and shows mnemonic; "Change password" re-encrypts.

### Phase 8 — dApp connectivity (3-5 days)

1. Rust loopback HTTP server on `127.0.0.1:6301` with `/sign-tx` + `/prove`.
2. `app_links` deep-link wiring (`moonproof://`) on each platform.
3. Bridge API: `subscribe_dapp_requests(session) -> Stream<DappRequest>`, `approve_request`, `reject_request`.
4. Dart: `ApprovalView` modal.

**Exit**: an example dApp on the same machine requests a signature via fetch; user approves; signed bytes return.

### Phase 9 — Mobile platform polish (4-6 days)

1. iOS — code-signing + Info.plist URL scheme + screen-protector + biometric.
2. Android — code-signing + AndroidManifest deep-link intent filter + biometric prompt theming.
3. App-store metadata + screenshots.
4. TestFlight + Play internal-track builds.

**Exit**: TestFlight build for iOS; Play internal-track APK for Android. Wallet runs end-to-end on both.

### Phase 10 — Hardware wallet (post-v1)

Out of scope for v1 ship; design accommodates.

### Total v1 estimate: 4-6 weeks of focused work for a single dev

(longer than the previous Dioxus-stack estimate by ~1-2 weeks — accounted for by the Flutter build setup + bridge codegen workflow + native platform configuration. Velocity recovers in Phases 4-9 because Flutter plugins replace per-platform shim code.)

## Risks + open questions

1. **Build-system complexity**: Flutter + Rust + flutter_rust_bridge codegen + per-platform builds is more moving parts than pure-Rust.
   - **Mitigation**: a `Justfile` (or Taskfile) wraps every common operation. CI gates: `flutter analyze`, `flutter test`, `cargo test`, `flutter_rust_bridge_codegen verify` (bindings up-to-date).

2. **SRS distribution + size**: ~800 MB lazy-fetch is real friction. Mobile users on cellular get a bad first-time experience.
   - **Mitigation**: surface a clear "use Remote prover" alternative; preload SRS over Wi-Fi when possible; partial-fetch only the keys actually needed.

3. **In-process proving on low-end mobile**: `ProverEngine` needs gigabytes of RAM + CPU. iPhone 12+ probably OK; older Android devices may OOM.
   - **Mitigation**: detect device capability at startup (RAM check); default Remote on devices below a threshold; document min-spec.

4. **Network resilience**: a wallet that breaks under flaky cellular networks is unusable.
   - **Mitigation**: retry-with-backoff on every network call; cache balance + history aggressively; render stale-but-readable UI when offline.

5. **Mnemonic-on-screen during creation is a real attack surface**: shoulder-surfing, screen recordings.
   - **Mitigation**: `flutter_screen_protector` blocks screen recording on iOS; warn "anyone who sees these words owns this wallet"; require password before re-display via Settings.

6. **Auto-lock timeout balance**: too aggressive → users hate it; too loose → laptop-left-open scenario.
   - **Mitigation**: default 5 minutes; user-configurable.

7. **Update channel**: no browser-extension store, no unified desktop installer. Distribution = direct downloads from a release page + mobile app stores.
   - **Mitigation**: GitHub Releases + signed binaries (codesign on macOS, signtool on Windows, gpg-signed AppImage on Linux). App-store builds for mobile.

8. **Custom-network UX**: users want to point at a private testnet without a hellscape.
   - **Mitigation**: "Custom network" in Settings takes a single GraphQL URL; we infer node WS from the same hostname unless overridden.

9. **CLI ↔ app sync conflicts**: both write to the same redb file; redb tolerates one writer at a time but lock contention at startup is possible.
   - **Mitigation**: redb's flock-based serializer queues writers — slow but correct. The Flutter app delays opening the redb until first wallet activity, so a CLI-only flow doesn't contend.

10. **Dart language adoption**: the team takes on Dart in addition to Rust.
    - **Mitigation**: Dart is very approachable for anyone with TypeScript / Java / C# / Swift / Kotlin background. Estimate one week for ramp-up. Long-term win: Flutter ecosystem maturity outweighs the language tax.

11. **flutter_rust_bridge codegen drift**: Rust API changes without regenerating Dart bindings → silent build failures or runtime mismatches.
    - **Mitigation**: CI step `flutter_rust_bridge_codegen verify` errors if bindings are out-of-date. Pre-commit hook.

12. **Linux desktop**: weakest of the six Flutter targets.
    - **Mitigation**: ship a working Linux build; document min-version Ubuntu / Fedora; community contributions welcome for desktop polish.

## Open design choices (decide before Phase 3)

- **Account model**: single-account-per-keystore (Lace) vs multi-account-per-keystore (HD wallets). HD is the right long-term answer.
  - **Recommendation**: single-account v1, HD v2 with a migration path.
- **Default network**: Testnet (safe) vs Mainnet (real users).
  - **Recommendation**: Testnet default, with a clear "switch to mainnet" path that requires explicit acknowledgement.
- **First-run network**: ask during Create flow vs default + change later.
  - **Recommendation**: ask during Create — users are already in setup mode.
- **OS-keychain auto-unlock default**: on (convenience) vs off (security).
  - **Recommendation**: off default, prompt user during onboarding "skip password each launch?".
- **Biometric unlock**: wire it up (mobile) or punt to v2.
  - **Recommendation**: mobile v1 yes; desktop v2.
- **State management**: Riverpod vs Bloc vs Provider.
  - **Recommendation**: Riverpod — best testability + structured async.
- **Routing**: `go_router` vs `auto_route` vs Navigator 1.0.
  - **Recommendation**: `go_router` — official, declarative, deep-link friendly.
- **Theme**: Material 3 only vs Material+Cupertino adaptive vs Cupertino-everywhere.
  - **Recommendation**: Material 3 with `CupertinoPageTransitionsBuilder` on iOS — looks native enough on iOS without maintaining two widget trees.

## Appendix: file-by-file scope

```
crates/wallet-session/src/             ~1100 LOC Rust
  lib.rs              ~30
  chain.rs            ~700  (extracted from cli/src/wallet/chain.rs)
  send.rs             ~250  (extracted submission helper + record_submission)
  network.rs          ~150  (NetworkConfig + URL resolvers)

crates/flutter-sdk/src/                ~700 LOC Rust
  lib.rs              ~600  (#[frb(...)] facade — 30-40 functions/streams)

apps/moonproof_wallet/lib/             ~5000 LOC Dart
  main.dart                  ~50
  app.dart                   ~150
  router/router.dart         ~200
  state/wallet_state.dart    ~250
  state/sync_provider.dart   ~150
  state/onboarding.dart      ~150
  views/welcome.dart         ~100
  views/create_wallet.dart   ~500   (5 steps in PageView)
  views/restore_wallet.dart  ~300
  views/import_keystore.dart ~150
  views/home.dart            ~300
  views/wallets.dart         ~250
  views/send.dart            ~400
  views/receive.dart         ~200
  views/activity.dart        ~250
  views/tx_detail.dart       ~200
  views/address_book.dart    ~250
  views/settings.dart        ~500
  views/approval.dart        ~250
  widgets/                   ~800   (button, modal, field, copy, sheets, scanner, qr, sync indicator)

apps/moonproof_wallet/<platform>/      ~minimal — generated by `flutter create`, edited for app icons + Info.plist URL scheme + AndroidManifest + macOS Info.plist + Windows/Linux desktop config.

Total: ~6700 lines across Rust + Dart + ~minimal native config.
```

## Decision request

This RFC is a complete rebuild of the desktop / mobile wallet on a new stack:

1. **Approve scope**: wallet-first, Flutter UI, Rust core via flutter_rust_bridge.
2. **Approve removing `crates/app/`**: the existing Dioxus shell goes away; users wanting the proof-server-with-approval-UI surface keep using `crates/proof-server/` directly.
3. **Approve `crates/wallet-session/` extraction** as Phase 1.
4. **Approve `crates/flutter-sdk/` + `apps/moonproof_wallet/` introduction** as Phase 2.

Approval lands the existing `crates/app/` removal plus the new Flutter project + bridge crate, and Phase 3 onboarding follows.
