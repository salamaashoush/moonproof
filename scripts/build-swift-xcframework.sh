#!/usr/bin/env bash
# Build a `moonproof.xcframework` from per-target static libraries.
#
# The Swift Package binary distribution is a single `.xcframework`
# bundle that wraps:
#
#   macos-arm64_x86_64/   universal binary (lipo'd from x86_64 + arm64)
#   ios-arm64/            iOS device target (optional — see SKIP_IOS)
#   ios-arm64_x86_64-simulator/ iOS simulator universal (optional)
#
# Each variant is a `.framework` directory containing the static
# moonproof_sdk_ffi library + the C headers UniFFI's Swift bindings
# generate. The Swift sources at `bindings/swift/moonproof.swift`
# `import moonproofFFI`, which Xcode resolves via the framework's
# modulemap.
#
# Usage:
#   ./scripts/build-swift-xcframework.sh [output_dir]
#
# Defaults:
#   output_dir = build/swift-xcframework
#   SKIP_IOS=1 if not set (iOS targets need ios-deploy + iOS SDK)
#   PROFILE=release
#
# Requires: Xcode command-line tools (`xcodebuild`, `lipo`, `install_name_tool`).
# macOS-only — Linux runners can't produce .xcframework bundles.

set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "build-swift-xcframework: must run on macOS (uname=$(uname -s))" >&2
  exit 1
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUTPUT_DIR="${1:-$REPO_ROOT/build/swift-xcframework}"
PROFILE="${PROFILE:-release}"
SKIP_IOS="${SKIP_IOS:-1}"

cd "$REPO_ROOT"

CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

mkdir -p "$OUTPUT_DIR"
STAGING="$OUTPUT_DIR/staging"
rm -rf "$STAGING" "$OUTPUT_DIR/moonproof.xcframework"
mkdir -p "$STAGING"

# ---------------------------------------------------------------------------
# Generate UniFFI Swift bindings (host-native — produces .swift + headers).
# ---------------------------------------------------------------------------
echo "==> Generating UniFFI Swift bindings"
./scripts/generate-bindings.sh

SWIFT_SRC="$REPO_ROOT/bindings/swift/moonproof.swift"
HEADER="$REPO_ROOT/bindings/swift/moonproofFFI.h"
MODULEMAP="$REPO_ROOT/bindings/swift/moonproofFFI.modulemap"

[[ -f "$SWIFT_SRC" ]] || { echo "missing $SWIFT_SRC — generate-bindings.sh failed?" >&2; exit 1; }
[[ -f "$HEADER" ]]    || { echo "missing $HEADER" >&2; exit 1; }
[[ -f "$MODULEMAP" ]] || { echo "missing $MODULEMAP" >&2; exit 1; }

# ---------------------------------------------------------------------------
# Build per-target static libraries.
# ---------------------------------------------------------------------------
build_static() {
  local target="$1"
  echo "==> Building staticlib for $target"
  cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}" --target "$target"
  echo "$REPO_ROOT/target/$target/$PROFILE/libmoonproof_sdk_ffi.a"
}

LIB_X86_64=$(build_static x86_64-apple-darwin)
LIB_ARM64=$(build_static aarch64-apple-darwin)

# ---------------------------------------------------------------------------
# Universal binary for macos via lipo.
# ---------------------------------------------------------------------------
echo "==> lipo -create macos-arm64_x86_64"
mkdir -p "$STAGING/macos-arm64_x86_64"
lipo -create -output "$STAGING/macos-arm64_x86_64/libmoonproof_sdk_ffi.a" "$LIB_X86_64" "$LIB_ARM64"

# ---------------------------------------------------------------------------
# Headers directory — xcodebuild needs the modulemap renamed to
# `module.modulemap` so SPM picks it up automatically.
# ---------------------------------------------------------------------------
HEADERS_DIR="$STAGING/headers"
mkdir -p "$HEADERS_DIR"
cp "$HEADER" "$HEADERS_DIR/"
cp "$MODULEMAP" "$HEADERS_DIR/module.modulemap"

# ---------------------------------------------------------------------------
# Optional iOS variants.
# ---------------------------------------------------------------------------
IOS_ARGS=()
if [[ "$SKIP_IOS" != "1" ]]; then
  echo "==> Building staticlib for aarch64-apple-ios (iOS device)"
  cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}" --target aarch64-apple-ios
  cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}" --target x86_64-apple-ios
  cargo build -p moonproof-sdk-ffi "${CARGO_FLAGS[@]}" --target aarch64-apple-ios-sim

  mkdir -p "$STAGING/ios-arm64" "$STAGING/ios-arm64_x86_64-simulator"
  cp "$REPO_ROOT/target/aarch64-apple-ios/$PROFILE/libmoonproof_sdk_ffi.a" \
     "$STAGING/ios-arm64/libmoonproof_sdk_ffi.a"
  lipo -create -output "$STAGING/ios-arm64_x86_64-simulator/libmoonproof_sdk_ffi.a" \
       "$REPO_ROOT/target/aarch64-apple-ios-sim/$PROFILE/libmoonproof_sdk_ffi.a" \
       "$REPO_ROOT/target/x86_64-apple-ios/$PROFILE/libmoonproof_sdk_ffi.a"

  IOS_ARGS+=(
    -library "$STAGING/ios-arm64/libmoonproof_sdk_ffi.a" -headers "$HEADERS_DIR"
    -library "$STAGING/ios-arm64_x86_64-simulator/libmoonproof_sdk_ffi.a" -headers "$HEADERS_DIR"
  )
fi

# ---------------------------------------------------------------------------
# Assemble the xcframework.
# ---------------------------------------------------------------------------
echo "==> xcodebuild -create-xcframework"
xcodebuild -create-xcframework \
  -library "$STAGING/macos-arm64_x86_64/libmoonproof_sdk_ffi.a" -headers "$HEADERS_DIR" \
  "${IOS_ARGS[@]}" \
  -output "$OUTPUT_DIR/moonproof.xcframework"

# ---------------------------------------------------------------------------
# Zip + checksum for SPM consumption.
# ---------------------------------------------------------------------------
ZIP_PATH="$OUTPUT_DIR/moonproof.xcframework.zip"
rm -f "$ZIP_PATH"
( cd "$OUTPUT_DIR" && zip -ry "$(basename "$ZIP_PATH")" "moonproof.xcframework" )
CHECKSUM=$(swift package compute-checksum "$ZIP_PATH" 2>/dev/null || shasum -a 256 "$ZIP_PATH" | cut -d' ' -f1)

cat > "$OUTPUT_DIR/checksum.txt" <<EOF
xcframework_zip_path=$ZIP_PATH
xcframework_zip_checksum=$CHECKSUM
EOF

echo
echo "==> done"
echo "    xcframework: $OUTPUT_DIR/moonproof.xcframework"
echo "    zip:         $ZIP_PATH"
echo "    checksum:    $CHECKSUM"
