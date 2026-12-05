#!/usr/bin/env sh
# Moonproof installer — downloads the release archive for this platform,
# verifies its SHA-256 digest (and optional minisign signature), and installs:
#   <prefix>/bin/moonproof
#   <prefix>/bin/moonproof-server
#   <prefix>/lib/moonproof/node/   (bundled zero-install simulator runtime)
#
# Usage:
#   curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh
#   wget -qO- https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh
#   curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh \
#     | sh -s -- --prefix /usr/local --tag v0.1.0

set -eu

REPO_OWNER="${MOONPROOF_REPO_OWNER:-salamaashoush}"
REPO_NAME="${MOONPROOF_REPO_NAME:-moonproof}"
TAG="${MOONPROOF_TAG:-latest}"
PREFIX="${MOONPROOF_PREFIX:-$HOME/.local}"
INSTALL_DIR="${MOONPROOF_INSTALL_DIR:-}"
REQUIRE_SIG="${MOONPROOF_REQUIRE_SIG:-0}"
RELEASE_BASE="${MOONPROOF_RELEASE_BASE:-}"

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix)            PREFIX="$2"; shift 2 ;;
        --install-dir)       INSTALL_DIR="$2"; shift 2 ;;
        --tag)               TAG="$2"; shift 2 ;;
        --require-signature) REQUIRE_SIG=1; shift 1 ;;
        --help|-h)
            cat <<USAGE
Moonproof CLI installer

Options:
  --prefix <dir>         installation prefix (default: \$HOME/.local -> bin/ & lib/moonproof/node/)
  --install-dir <dir>    override binary directory directly (implies prefix = parent dir)
  --tag <ref>            release tag to install (default: latest)
  --require-signature    fail if minisign is unavailable or .minisig is absent

Environment:
  MOONPROOF_PREFIX       same as --prefix
  MOONPROOF_INSTALL_DIR  same as --install-dir
  MOONPROOF_TAG          same as --tag
  MOONPROOF_REPO_OWNER   GitHub owner (default: salamaashoush)
  MOONPROOF_REPO_NAME    GitHub repository (default: moonproof)
  MOONPROOF_RELEASE_BASE where the release assets are (a URL or a directory),
                         instead of the GitHub release: a mirror or an
                         air-gapped copy
USAGE
            exit 0 ;;
        *) echo "error: unknown flag: $1" >&2; exit 2 ;;
    esac
done

if [ -n "$INSTALL_DIR" ]; then
    BIN_DIR="$INSTALL_DIR"
    PREFIX="$(dirname "$INSTALL_DIR")"
else
    BIN_DIR="$PREFIX/bin"
fi
LIB_NODE_DIR="$PREFIX/lib/moonproof/node"

require() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required tool \`$1\` is not on PATH" >&2
        exit 3
    fi
}

require tar

# curl, else wget (busybox's on a minimal Linux), or a local directory.
fetch() {
    case "$1" in
        http://*|https://*) ;;
        *) cp "$1" "$2"; return ;;
    esac
    if command -v curl >/dev/null 2>&1; then
        curl --fail --show-error --silent --location --output "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        echo "error: neither curl nor wget is on PATH to download $1" >&2
        exit 3
    fi
}
require uname

OS=$(uname -s)
ARCH=$(uname -m)

case "$OS-$ARCH" in
    # Static builds: one archive for every Linux distribution, glibc or musl.
    Linux-x86_64)            TARGET="x86_64-unknown-linux-musl" ;;
    Linux-aarch64|Linux-arm64) TARGET="aarch64-unknown-linux-musl" ;;
    Darwin-x86_64)           TARGET="x86_64-apple-darwin" ;;
    Darwin-arm64)            TARGET="aarch64-apple-darwin" ;;
    *)
        echo "error: unsupported OS/arch \`$OS-$ARCH\`" >&2
        echo "       Windows users: irm https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest/download/install.ps1 | iex" >&2
        exit 4
        ;;
esac

ARCHIVE="moonproof-${TARGET}.tar.xz"
if [ -n "$RELEASE_BASE" ]; then
    :
elif [ "$TAG" = "latest" ]; then
    RELEASE_BASE="https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest/download"
else
    RELEASE_BASE="https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/download/${TAG}"
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT INT TERM

echo "==> fetching ${ARCHIVE}"
fetch "$RELEASE_BASE/$ARCHIVE" "$TMP/$ARCHIVE"

echo "==> fetching SHA256SUMS.txt"
fetch "$RELEASE_BASE/SHA256SUMS.txt" "$TMP/SHA256SUMS.txt"

EXPECTED_SHA=$(grep "  ${ARCHIVE}\$" "$TMP/SHA256SUMS.txt" | awk '{print $1}' | head -n1)
if [ -z "$EXPECTED_SHA" ]; then
    echo "error: ${ARCHIVE} not listed in SHA256SUMS.txt" >&2
    exit 5
fi

if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_SHA=$(sha256sum "$TMP/$ARCHIVE" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    ACTUAL_SHA=$(shasum -a 256 "$TMP/$ARCHIVE" | awk '{print $1}')
else
    echo "error: neither sha256sum nor shasum found to verify archive integrity" >&2
    exit 3
fi

if [ "$EXPECTED_SHA" != "$ACTUAL_SHA" ]; then
    echo "error: SHA-256 mismatch for ${ARCHIVE}" >&2
    echo "       expected: $EXPECTED_SHA" >&2
    echo "       actual:   $ACTUAL_SHA" >&2
    exit 5
fi
echo "==> verified SHA-256 checksum"

# Optional minisign verification when available or explicitly required
if [ "$REQUIRE_SIG" = "1" ] || command -v minisign >/dev/null 2>&1; then
    if (fetch "$RELEASE_BASE/$ARCHIVE.minisig" "$TMP/$ARCHIVE.minisig") 2>/dev/null \
       && (fetch "$RELEASE_BASE/moonproof-pubkey.pub" "$TMP/moonproof-pubkey.pub") 2>/dev/null; then
        if ! command -v minisign >/dev/null 2>&1; then
            echo "error: --require-signature specified but \`minisign\` is not installed" >&2
            exit 3
        fi
        echo "==> verifying minisign signature"
        minisign -V -p "$TMP/moonproof-pubkey.pub" -m "$TMP/$ARCHIVE" -x "$TMP/$ARCHIVE.minisig"
    elif [ "$REQUIRE_SIG" = "1" ]; then
        echo "error: --require-signature specified but ${ARCHIVE}.minisig is not present on this release" >&2
        exit 5
    fi
fi

mkdir -p "$BIN_DIR"
tar -C "$TMP" -xf "$TMP/$ARCHIVE"

STAGE="$TMP/moonproof-${TARGET}"
if [ -x "$STAGE/bin/moonproof" ]; then
    install -m 0755 "$STAGE/bin/moonproof" "$BIN_DIR/moonproof"
    if [ -x "$STAGE/bin/moonproof-server" ]; then
        install -m 0755 "$STAGE/bin/moonproof-server" "$BIN_DIR/moonproof-server"
    fi
    if [ -x "$STAGE/bin/moonproof-wallet-server" ]; then
        install -m 0755 "$STAGE/bin/moonproof-wallet-server" "$BIN_DIR/moonproof-wallet-server"
    fi
    if [ -d "$STAGE/lib/moonproof/node" ]; then
        rm -rf "$LIB_NODE_DIR"
        mkdir -p "$LIB_NODE_DIR"
        cp -R "$STAGE/lib/moonproof/node/." "$LIB_NODE_DIR/"
    fi
elif [ -x "$STAGE/moonproof" ]; then
    install -m 0755 "$STAGE/moonproof" "$BIN_DIR/moonproof"
else
    echo "error: unexpected archive layout — moonproof binary not found in $STAGE" >&2
    exit 6
fi

echo "==> installed $BIN_DIR/moonproof"
if [ -d "$LIB_NODE_DIR" ]; then
    echo "==> installed bundled runtime at $LIB_NODE_DIR"
fi

case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "note: $BIN_DIR is not on \$PATH; add \`export PATH=\"$BIN_DIR:\$PATH\"\` to your shell profile" ;;
esac
