#!/usr/bin/env bash
# Regenerate the Python bindings for moonproof-sdk-ffi.
#
# Reads:   crates/sdk-ffi/src/*.rs            (proc-macro-declared FFI surface)
# Writes:  bindings/python/moonproof.py          (generated module — gitignored)
#          bindings/python/libmoonproof_sdk_ffi.{so,dylib,dll}  (copied cdylib)
#
# Idempotent — safe to run repeatedly. CI gate equivalent: rerun, confirm
# `python3 -c "import moonproof"` succeeds.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${PROFILE:-debug}"
CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

cd "$REPO_ROOT"

echo "==> Building moonproof-sdk-ffi cdylib (profile: $PROFILE)"
cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}"

echo "==> Building uniffi-bindgen companion binary"
cargo build -p moonproof-sdk-ffi --bin uniffi-bindgen "${CARGO_FLAGS[@]}"

# Pick the cdylib extension for the host platform.
case "$(uname -s)" in
  Linux*)  CDYLIB="libmoonproof_sdk_ffi.so" ;;
  Darwin*) CDYLIB="libmoonproof_sdk_ffi.dylib" ;;
  MINGW*|MSYS*|CYGWIN*) CDYLIB="moonproof_sdk_ffi.dll" ;;
  *) echo "unsupported host: $(uname -s)" >&2; exit 1 ;;
esac

CDYLIB_PATH="$REPO_ROOT/target/$PROFILE/$CDYLIB"
BINDGEN_BIN="$REPO_ROOT/target/$PROFILE/uniffi-bindgen"
OUT_DIR="$REPO_ROOT/bindings/python"

echo "==> Generating Python bindings -> $OUT_DIR/moonproof.py"
"$BINDGEN_BIN" generate --library "$CDYLIB_PATH" --language python --out-dir "$OUT_DIR"

echo "==> Copying cdylib next to generated module"
cp "$CDYLIB_PATH" "$OUT_DIR/$CDYLIB"

echo "==> Done. Smoke-test:"
echo "    (cd $OUT_DIR && python3 -c 'import moonproof; print(moonproof.moonproof_version()); print(moonproof.proof_versions())')"
