# moonproof_wallet

Moonproof reference Midnight wallet — Flutter UI backed by the native Rust `moonproof-flutter-sdk` crate via `flutter_rust_bridge` and `bridge/`.

## Running Locally

```bash
# Launch with the workspace helper script (sets up bridge & local devnet env)
./scripts/wallet-dev.sh

# Or run directly with Flutter
cd apps/moonproof_wallet
flutter pub get
flutter run
```

## Regenerating Rust ↔ Dart Bindings

When modifying the Rust API in [`crates/flutter-sdk`](../../crates/flutter-sdk/README.md), regenerate the `flutter_rust_bridge` bindings inside `bridge/` using `flutter_rust_bridge_codegen`.
