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

# Swift install via mise was forced to use the Ubuntu 24.04 tarball; it
# needs `libncurses.so.6` which CachyOS / Arch ships only as
# `libncursesw.so.6`. Both symlink and `ld.so.cache` lookups are
# user-controllable via LD_LIBRARY_PATH.
SWIFT_SHIMS="$HOME/.local/lib/swift-shims"
if [[ ! -e "$SWIFT_SHIMS/libncurses.so.6" ]]; then
  mkdir -p "$SWIFT_SHIMS"
  ln -sf /usr/lib/libncursesw.so.6 "$SWIFT_SHIMS/libncurses.so.6"
fi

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

# Compile the binding + test together as a single executable. Linking
# the cdylib via -l + -L is enough; the runtime locates it via
# LD_LIBRARY_PATH (we set that on `swift run`).
echo "==> Compiling Swift smoke test"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
mise exec -- swiftc \
  -module-name moonproof \
  -emit-module-path "$WORK_DIR/moonproof.swiftmodule" \
  -emit-library \
  -o "$WORK_DIR/libmoonproof.so" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$LIB_DIR" \
  -lmoonproof_ffi \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  "$BINDINGS/Moonproof/Moonproof.swift"

echo "==> Compiling test executable"
LD_LIBRARY_PATH="$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
mise exec -- swiftc \
  -o "$WORK_DIR/smoke" \
  -I "$WORK_DIR" \
  -I "$MODULES_DIR/moonproofFFI" \
  -L "$WORK_DIR" \
  -L "$LIB_DIR" \
  -lmoonproof \
  -lmoonproof_ffi \
  -Xcc -fmodule-map-file="$MODULES_DIR/moonproofFFI/module.modulemap" \
  "$TEST_DIR/SmokeTest.swift"

echo "==> Running smoke test"
LD_LIBRARY_PATH="$WORK_DIR:$LIB_DIR:$SWIFT_SHIMS:${LD_LIBRARY_PATH:-}" \
"$WORK_DIR/smoke"
