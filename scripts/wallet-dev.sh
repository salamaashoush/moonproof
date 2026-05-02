#!/usr/bin/env bash
# Wallet dev loop: regen flutter_rust_bridge bindings, kill any
# stale `flutter_tester` processes, then run the wallet app.
#
# Hot reload alone DOES NOT rebuild the native .so — touching any
# Rust file under apps/moonproof_wallet/bridge/rust/ requires a
# fresh `flutter run`. This script bundles the regen + clean + run
# so the ABI never drifts between Dart bindings and the loaded
# native lib.

set -euo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
APP="$REPO/apps/moonproof_wallet"
BRIDGE="$APP/bridge"

echo "==> regenerating flutter_rust_bridge bindings"
cd "$BRIDGE"
flutter_rust_bridge_codegen generate

echo "==> flutter clean (forces cargokit to rebuild native lib)"
cd "$APP"
flutter clean >/dev/null

echo "==> flutter run -d linux"
exec flutter run -d linux "$@"
