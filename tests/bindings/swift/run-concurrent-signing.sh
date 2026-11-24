#!/usr/bin/env bash
# Run the Swift concurrent_signing_does_not_reuse_nonces regression.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/swift/Sources"
LIB_DIR="$BINDINGS/moonproofFFI/lib"
TEST_DIR="$REPO_ROOT/tests/bindings/swift"
SMOKE_WORK="$REPO_ROOT/target/swift-smoke"
WORK_DIR="$REPO_ROOT/target/swift-concurrent-signing"

SWIFT_SHIMS="$HOME/.local/lib/swift-shims"
if [[ ! -e "$SWIFT_SHIMS/libncurses.so.6" ]]; then
  mkdir -p "$SWIFT_SHIMS"
  ln -sf /usr/lib/libncursesw.so.6 "$SWIFT_SHIMS/libncurses.so.6"
fi

mkdir -p "$WORK_DIR"

# Bootstrap the smoke build so moonproof.swiftmodule + libmoonproof.so
# exist for us to link against.
if [[ ! -f "$SMOKE_WORK/moonproof.swiftmodule" || ! -f "$SMOKE_WORK/libmoonproof.so" ]]; then
  "$REPO_ROOT/tests/bindings/swift/run.sh" >/dev/null
fi

MODULES_DIR="$SMOKE_WORK/Modules"

echo "==> Compiling Swift nonce-reuse regression"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
mise exec -- swiftc \
  -o "$WORK_DIR/concurrent-signing" \
  -I "$SMOKE_WORK" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$SMOKE_WORK" \
  -L "$LIB_DIR" \
  -lmoonproof \
  -lmoonproof_ffi \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  "$TEST_DIR/ConcurrentSigningTest.swift"

echo "==> Running Swift nonce-reuse regression"
LD_LIBRARY_PATH="$SMOKE_WORK:$LIB_DIR:$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"$WORK_DIR/concurrent-signing"
