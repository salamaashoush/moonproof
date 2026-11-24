#!/usr/bin/env bash
# Run the Swift contract test harness.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/swift/Sources"
LIB_DIR="$BINDINGS/moonproofFFI/lib"
TEST_DIR="$REPO_ROOT/tests/contract/swift"
WORK_DIR="$REPO_ROOT/target/swift-contract"
SMOKE_WORK="$REPO_ROOT/target/swift-smoke"  # reuse moonproof.swiftmodule + libmoonproof.so

# ncurses shim (see tests/bindings/swift/run.sh for context).
SWIFT_SHIMS="$HOME/.local/lib/swift-shims"
if [[ ! -e "$SWIFT_SHIMS/libncurses.so.6" ]]; then
  mkdir -p "$SWIFT_SHIMS"
  ln -sf /usr/lib/libncursesw.so.6 "$SWIFT_SHIMS/libncurses.so.6"
fi

mkdir -p "$WORK_DIR"

# Bootstrap the smoke build so `moonproof.swiftmodule` + `libmoonproof.so`
# exist for us to link against.
if [[ ! -f "$SMOKE_WORK/moonproof.swiftmodule" || ! -f "$SMOKE_WORK/libmoonproof.so" ]]; then
  "$REPO_ROOT/tests/bindings/swift/run.sh" >/dev/null
fi

# Reuse the modulemap layout the smoke runner staged.
MODULES_DIR="$SMOKE_WORK/Modules"

# Codegen-emitted counter facade — exercised by the generated_counter_*
# scenarios. The emit imports the SwiftPM product name `Moonproof`;
# point it at the locally built `moonproof` module instead.
FACADES="$REPO_ROOT/target/generated-facades/swift"
echo "==> Emitting counter facade"
(cd "$REPO_ROOT" && cargo run -q -p moonproof-codegen --example emit -- counter swift "$FACADES" >/dev/null)
sed -i.orig 's/^import Moonproof$/import moonproof/' "$FACADES/counter.swift" && rm -f "$FACADES/counter.swift.orig"

echo "==> Compiling Swift contract harness"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
mise exec -- swiftc \
  -o "$WORK_DIR/contract" \
  -I "$SMOKE_WORK" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$SMOKE_WORK" \
  -L "$LIB_DIR" \
  -lmoonproof \
  -lmoonproof_ffi \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  -parse-as-library \
  "$FACADES/counter.swift" \
  "$TEST_DIR/ContractTest.swift"

echo "==> Running Swift contract harness"
LD_LIBRARY_PATH="$SMOKE_WORK:$LIB_DIR:$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"$WORK_DIR/contract" "$REPO_ROOT/tests/contract/scenarios.json"
