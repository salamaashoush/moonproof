#!/usr/bin/env bash
# Runs once per cibuildwheel wheel build (per Python version, per
# platform). Cross-builds the cdylib for $CARGO_TARGET, generates
# the UniFFI Python module + package, and stages the cdylib inside
# `bindings/python/moonproof/` so setuptools' `package-data` picks
# it up.

set -euo pipefail

# shellcheck disable=SC1091
source "$HOME/.cargo/env" 2>/dev/null || true

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

CARGO_TARGET="${CARGO_TARGET:-$(rustc -vV | grep '^host:' | cut -d' ' -f2)}"
echo "==> [cibuildwheel/before-build] target = $CARGO_TARGET"

# 1. Build cdylib for the matrix target.
cargo build -p moonproof-sdk-ffi --release --target "$CARGO_TARGET"
cargo build -p moonproof-sdk-ffi --release --bin uniffi-bindgen --target "$CARGO_TARGET"

# 2. Resolve the cdylib path + filename per host OS convention.
case "$CARGO_TARGET" in
  *linux*)   CDYLIB="libmoonproof_sdk_ffi.so" ;;
  *darwin*)  CDYLIB="libmoonproof_sdk_ffi.dylib" ;;
  *windows*) CDYLIB="moonproof_sdk_ffi.dll" ;;
  *) echo "unsupported target: $CARGO_TARGET" >&2; exit 1 ;;
esac

CDYLIB_PATH="$REPO_ROOT/target/$CARGO_TARGET/release/$CDYLIB"

# 3. Generate the UniFFI Python module against the freshly-built cdylib.
#    `--library` mode reads the metadata embedded in the cdylib.
PY_OUT="$REPO_ROOT/bindings/python"
PKG="$PY_OUT/moonproof"
mkdir -p "$PKG"

# When cross-compiling, the bindgen binary itself must be host-native.
# Build a host-native bindgen separately when target ≠ host.
HOST_TRIPLE="$(rustc -vV | grep '^host:' | cut -d' ' -f2)"
if [[ "$CARGO_TARGET" != "$HOST_TRIPLE" ]]; then
  cargo build -p moonproof-sdk-ffi --release --bin uniffi-bindgen
  BINDGEN_BIN="$REPO_ROOT/target/release/uniffi-bindgen"
else
  BINDGEN_BIN="$REPO_ROOT/target/$CARGO_TARGET/release/uniffi-bindgen"
fi

"$BINDGEN_BIN" generate --library "$CDYLIB_PATH" --language python --out-dir "$PY_OUT"

# uniffi-bindgen names the module after the Rust crate's lib name
# (`moonproof_sdk_ffi.py`). Rename to `moonproof.py` for the host-side
# surface — same convention as scripts/generate-bindings.sh.
[[ -f "$PY_OUT/moonproof_sdk_ffi.py" ]] && mv -f "$PY_OUT/moonproof_sdk_ffi.py" "$PY_OUT/moonproof.py"

# 4. Stage the package layout setuptools expects.
cp "$PY_OUT/moonproof.py" "$PKG/_native.py"
cp "$CDYLIB_PATH" "$PKG/$CDYLIB"
cat > "$PKG/__init__.py" <<'EOF'
"""Moonproof Python bindings — proxy module that re-exports every public
symbol from the UniFFI-generated `_native` submodule. The submodule is
built per-platform; do not hand-edit.
"""
from ._native import *  # noqa: F401,F403
EOF

echo "==> [cibuildwheel/before-build] staged $CDYLIB ($(du -h "$PKG/$CDYLIB" | cut -f1)) + moonproof/_native.py"
