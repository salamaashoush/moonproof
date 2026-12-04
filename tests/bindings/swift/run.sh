#!/usr/bin/env bash
# Compile + run the Swift smoke test against the generated binding.
#
# UniFFI's Swift bindgen emits three files per UDL:
#   - moonproof.swift           — public Swift API
#   - moonproofFFI.h            — C header for the cdylib symbols
#   - moonproofFFI.modulemap    — clang module map exposing the header
#
# We build the C-side header into a Clang module the Swift code can
# `import moonproofFFI`, then compile our smoke test as a Swift package
# linking the cdylib.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/swift/Sources"
LIB_DIR="$BINDINGS/moonproofFFI/lib"
TEST_DIR="$REPO_ROOT/tests/bindings/swift"
WORK_DIR="$REPO_ROOT/target/swift-smoke"

source "$REPO_ROOT/tests/bindings/swift/toolchain.sh"

mkdir -p "$WORK_DIR"

# The generated `moonproof.swift` does `import moonproofFFI` — that
# module name has to be discoverable on the compiler's import search
# path. We build a tiny Swift package layout under WORK_DIR pointing at
# the generated headers, then drop everything in.
MODULES_DIR="$WORK_DIR/Modules"
mkdir -p "$MODULES_DIR/moonproofFFI"
cp "$BINDINGS/moonproofFFI/include/moonproofFFI.h" "$MODULES_DIR/moonproofFFI/moonproofFFI.h"

# Write a custom modulemap (the generated one points at a relative
# header path that the compiler doesn't always resolve from -I).
cat > "$MODULES_DIR/moonproofFFI/module.modulemap" <<EOF
module moonproofFFI {
    header "moonproofFFI.h"
    export *
}
EOF

# Compile the binding into a library, then the test against it. Both
# embed rpaths to the libraries they link, so the executable finds them
# at run time on either platform without a loader path variable.
echo "==> Compiling Swift smoke test"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"${SWIFTC[@]}" \
  -module-name moonproof \
  -emit-module-path "$WORK_DIR/moonproof.swiftmodule" \
  -emit-library \
  -o "$WORK_DIR/libmoonproof.$SHLIB_EXT" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$LIB_DIR" \
  -lmoonproof_ffi \
  -Xlinker -rpath -Xlinker "$LIB_DIR" \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  "$BINDINGS/Moonproof/Moonproof.swift" \
  "$BINDINGS/Moonproof/MoonproofSDK.swift" \
  "$BINDINGS/Moonproof/FoundrySDK.swift"

echo "==> Compiling test executable"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"${SWIFTC[@]}" \
  -o "$WORK_DIR/smoke" \
  -I "$WORK_DIR" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$WORK_DIR" \
  -L "$LIB_DIR" \
  -lmoonproof \
  -lmoonproof_ffi \
  -Xlinker -rpath -Xlinker "$WORK_DIR" \
  -Xlinker -rpath -Xlinker "$LIB_DIR" \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  "$TEST_DIR/SmokeTest.swift"

echo "==> Running smoke test"
MOONPROOF_COUNTER_IR_FIXTURE="$REPO_ROOT/crates/runtime-ir/tests/fixtures/counter.cbor" \
LD_LIBRARY_PATH="$WORK_DIR:$LIB_DIR:$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"$WORK_DIR/smoke"
