#!/usr/bin/env bash
# Download the platform-matching `moonproof_sdk_ffi` cdylib + header for
# the current Go module's tagged version and stage them inside this
# directory so cgo's CGO_LDFLAGS can find them.
#
# Standard usage:
#
#   git clone github.com/salamaashoush/moonproof
#   cd moonproof/bindings/go
#   ./install.sh                          # auto-detects host platform
#   export CGO_CFLAGS="-I$(pwd)/moonproof"
#   export CGO_LDFLAGS="-L$(pwd) -lmoonproof_sdk_ffi -Wl,-rpath,$(pwd)"
#   go build ./...
#
# Or via go-get-and-go:
#
#   go get github.com/salamaashoush/moonproof/bindings/go@vX.Y.Z
#   curl -sSL https://raw.githubusercontent.com/salamaashoush/moonproof/vX.Y.Z/bindings/go/install.sh | bash
#
# The tag the script downloads from is determined by:
#   1. $MOONPROOF_VERSION env var (explicit override)
#   2. The `latest` GitHub Release as a fallback.
#
# Override host detection:
#   MOONPROOF_PLATFORM=linux-aarch64 ./install.sh

set -euo pipefail

BINDINGS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$BINDINGS_DIR"

# ---------------------------------------------------------------------------
# Resolve target version.
# ---------------------------------------------------------------------------
TAG="${MOONPROOF_VERSION:-}"
if [[ -z "$TAG" ]]; then
  TAG=$(curl -fsSL https://api.github.com/repos/salamaashoush/moonproof/releases/latest \
    | grep -oE '"tag_name":\s*"[^"]+"' | head -1 | cut -d'"' -f4)
fi

if [[ -z "$TAG" ]]; then
  echo "install.sh: could not resolve a release tag — set MOONPROOF_VERSION explicitly" >&2
  exit 1
fi

# ---------------------------------------------------------------------------
# Detect platform.
# ---------------------------------------------------------------------------
PLATFORM="${MOONPROOF_PLATFORM:-}"
if [[ -z "$PLATFORM" ]]; then
  os=$(uname -s | tr '[:upper:]' '[:lower:]')
  arch=$(uname -m)
  case "$os/$arch" in
    linux/x86_64)   PLATFORM="linux-x64" ;;
    linux/aarch64)  PLATFORM="linux-aarch64" ;;
    linux/arm64)    PLATFORM="linux-aarch64" ;;
    darwin/x86_64)  PLATFORM="darwin-x64" ;;
    darwin/arm64)   PLATFORM="darwin-aarch64" ;;
    *) echo "install.sh: unsupported host $os/$arch" >&2; exit 1 ;;
  esac
fi

case "$PLATFORM" in
  linux-x64|linux-aarch64) CDYLIB="libmoonproof_sdk_ffi.so" ;;
  darwin-x64|darwin-aarch64) CDYLIB="libmoonproof_sdk_ffi.dylib" ;;
  win32-x64|win32-aarch64) CDYLIB="moonproof_sdk_ffi.dll" ;;
  *) echo "install.sh: unrecognized platform: $PLATFORM" >&2; exit 1 ;;
esac

# ---------------------------------------------------------------------------
# Download tarball + extract cdylib + header.
# ---------------------------------------------------------------------------
ASSET="moonproof-go-${TAG}-${PLATFORM}.tar.gz"
URL="https://github.com/salamaashoush/moonproof/releases/download/${TAG}/${ASSET}"

echo "==> Downloading $ASSET from release $TAG"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
curl -fsSL -o "$TMP/$ASSET" "$URL"

mkdir -p "$BINDINGS_DIR/moonproof"
tar -xzf "$TMP/$ASSET" -C "$TMP"
cp "$TMP/$CDYLIB" "$BINDINGS_DIR/$CDYLIB"
cp "$TMP/moonproof.h" "$BINDINGS_DIR/moonproof/moonproof.h"

echo "==> Installed $TAG ($PLATFORM) to $BINDINGS_DIR"
echo "    cdylib: $BINDINGS_DIR/$CDYLIB"
echo "    header: $BINDINGS_DIR/moonproof/moonproof.h"
echo
echo "Set the following before \`go build\`:"
echo "  export CGO_CFLAGS=\"-I$BINDINGS_DIR/moonproof\""
echo "  export CGO_LDFLAGS=\"-L$BINDINGS_DIR -lmoonproof_sdk_ffi -Wl,-rpath,$BINDINGS_DIR\""
