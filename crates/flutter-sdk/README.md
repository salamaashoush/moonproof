# moonproof_sdk (Flutter / Dart)

Reusable Flutter and Dart SDK exposing the unified Moonproof API surface:

- **`Chain` / `Contract` / `Artifact` / `Receipt` / `Account`** — in-process simulator and live Midnight network execution with identical semantics to `@moonproof/node`, Python, Go, Kotlin, Swift, C#, and Ruby.
- **`Prover`** — in-process Halo2/PLONK proving engine (`proveTxBytes`, `fetchSrs`, `zkirCircuitK`, `prepareNativeSendProving`).
- **`IndexerClient`** — typed GraphQL queries and strongly-typed Dart `Stream<T>` WebSocket subscriptions (zero JSON string roundtrips).
- **`Keystore` & `Wallet`** — Argon2id + AES-256-GCM encrypted keystore CRUD, BIP39 mnemonic helpers, and Midnight address derivation.

## Generating Dart bindings

Run `flutter_rust_bridge_codegen generate` in this directory (requires `flutter_rust_bridge_codegen` v2.12.0 and Dart/Flutter SDK):

```sh
flutter_rust_bridge_codegen generate
```

Then import `package:moonproof_sdk/moonproof_sdk.dart` from any Flutter or Dart app, alongside generated contract clients from `moonproof codegen --lang dart`.
