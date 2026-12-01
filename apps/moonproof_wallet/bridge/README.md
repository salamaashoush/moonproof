# moonproof_wallet_bridge

Flutter FFI bridge plugin connecting [`apps/moonproof_wallet`](../README.md) to [`crates/flutter-sdk`](../../../crates/flutter-sdk/README.md) via `flutter_rust_bridge` and Cargokit.

- Native Rust entrypoints live in `crates/flutter-sdk/`.
- Generated Dart bindings live under `lib/`.
- Native compilation is invoked automatically by Cargokit during `flutter build` / `flutter run`.
