#!/usr/bin/env sh
# moonproof-cli installer — download the release archive matching this
# host, verify its minisign signature against the in-tree maintainer
# public key, and extract the binary into ~/.local/bin (or the path
# pointed at by --install-dir / $MOONPROOF_INSTALL_DIR).
#
# Usage:
#   curl -sSfL https://github.com/<org>/moonproof/releases/latest/download/install.sh \
#     | sh
#
#   curl -sSfL https://github.com/<org>/moonproof/releases/latest/download/install.sh \
#     | sh -s -- --install-dir /usr/local/bin --tag v0.1.0
#
# Refuses to install if the minisign signature does not verify against
# the bundled maintainer public key.

set -eu

# --- defaults -------------------------------------------------------

REPO_OWNER="${MOONPROOF_REPO_OWNER:-salamaashoush}"
REPO_NAME="${MOONPROOF_REPO_NAME:-moonproof}"
TAG="${MOONPROOF_TAG:-latest}"
INSTALL_DIR="${MOONPROOF_INSTALL_DIR:-$HOME/.local/bin}"
PUBKEY_URL="${MOONPROOF_PUBKEY_URL:-https://raw.githubusercontent.com/${REPO_OWNER}/${REPO_NAME}/main/tools/moonproof-pubkey.pub}"

while [ $# -gt 0 ]; do
    case "$1" in
        --install-dir) INSTALL_DIR="$2"; shift 2 ;;
        --tag)         TAG="$2"; shift 2 ;;
        --pubkey-url)  PUBKEY_URL="$2"; shift 2 ;;
        --help|-h)
            cat <<USAGE
moonproof-cli installer

Options:
  --install-dir <path>   target directory for the moonproof binary
                         (default: \$HOME/.local/bin or
                         \$MOONPROOF_INSTALL_DIR)
  --tag <ref>            release tag to install (default: latest)
  --pubkey-url <url>     override the maintainer public-key URL

Environment:
  MOONPROOF_INSTALL_DIR  same as --install-dir
  MOONPROOF_TAG          same as --tag
  MOONPROOF_REPO_OWNER   GitHub org that owns the repo
  MOONPROOF_REPO_NAME    GitHub repo name
USAGE
            exit 0 ;;
        *) echo "unknown flag: $1" >&2; exit 2 ;;
    esac
done

# --- preflight ------------------------------------------------------

require() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required tool \`$1\` is not on PATH" >&2
        case "$1" in
            minisign)
                echo "       install via your package manager:" >&2
                echo "         brew install minisign     # macOS" >&2
                echo "         apt-get install minisign  # Debian / Ubuntu" >&2
                echo "         pacman -S minisign        # Arch" >&2
                ;;
        esac
        exit 3
    fi
}

require curl
require tar
require minisign
require uname

# --- target detection ----------------------------------------------

OS=$(uname -s)
ARCH=$(uname -m)

case "$OS-$ARCH" in
    Linux-x86_64)   TARGET="x86_64-unknown-linux-gnu";   ARCHIVE_FMT="tar.xz" ;;
    Linux-aarch64)  TARGET="aarch64-unknown-linux-gnu";  ARCHIVE_FMT="tar.xz" ;;
    Darwin-x86_64)  TARGET="x86_64-apple-darwin";        ARCHIVE_FMT="tar.xz" ;;
    Darwin-arm64)   TARGET="aarch64-apple-darwin";       ARCHIVE_FMT="tar.xz" ;;
    *)
        echo "error: unsupported OS/arch combination \`$OS-$ARCH\`" >&2
        echo "       Windows users: use the .zip release artefact directly + verify with minisign manually." >&2
        exit 4
        ;;
esac

ARCHIVE="moonproof-cli-${TARGET}.${ARCHIVE_FMT}"
RELEASE_BASE="https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/${TAG}/download"
if [ "$TAG" = "latest" ]; then
    RELEASE_BASE="https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest/download"
fi

# --- download into a tempdir ---------------------------------------

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT INT TERM

echo "==> fetching ${ARCHIVE}"
curl --fail --show-error --location --output "$TMP/$ARCHIVE" "$RELEASE_BASE/$ARCHIVE"
echo "==> fetching ${ARCHIVE}.minisig"
curl --fail --show-error --location --output "$TMP/$ARCHIVE.minisig" "$RELEASE_BASE/$ARCHIVE.minisig"
echo "==> fetching maintainer public key from ${PUBKEY_URL}"
curl --fail --show-error --location --output "$TMP/moonproof-pubkey.pub" "$PUBKEY_URL"

# --- minisign-verify before touching disk -------------------------

echo "==> verifying signature"
if ! minisign -V \
        -p "$TMP/moonproof-pubkey.pub" \
        -m "$TMP/$ARCHIVE" \
        -x "$TMP/$ARCHIVE.minisig"
then
    echo "error: minisign signature verification failed for $ARCHIVE" >&2
    echo "       refusing to extract a release artefact that the maintainer key did not sign" >&2
    exit 5
fi

# --- extract + install --------------------------------------------

mkdir -p "$INSTALL_DIR"
tar -C "$TMP" -xf "$TMP/$ARCHIVE"

# cargo-dist's archive layout:
#   moonproof-cli-<target>/moonproof[.exe]
SRC_BIN="$TMP/moonproof-cli-${TARGET}/moonproof"
if [ ! -x "$SRC_BIN" ]; then
    echo "error: archive layout unexpected — \`moonproof\` binary not at $SRC_BIN" >&2
    exit 6
fi

install -m 0755 "$SRC_BIN" "$INSTALL_DIR/moonproof"
echo "==> installed $INSTALL_DIR/moonproof"

case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *) echo "note: $INSTALL_DIR is not on \$PATH; add it to your shell profile" ;;
esac
