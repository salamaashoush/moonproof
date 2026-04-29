#!/usr/bin/env bash
# Sign one entry in tools/upstream-pins.toml with the maintainer
# minisign key. Wraps `minisign -S`; the secret key is held offline
# and never committed.
#
# Usage:
#   tools/sign-pin.sh <artefact-path>
# Produces a `<artefact-path>.minisig` file the maintainer copies
# into the `minisign` field of the matching pin entry as a base64
# blob (everything after the `signature: ` line).

set -euo pipefail

if [ "$#" -ne 1 ]; then
    echo "usage: $0 <artefact-path>" >&2
    exit 2
fi

ARTEFACT="$1"
SECRET_KEY="${MOONPROOF_MINISIGN_SECRET_KEY:-$HOME/.moonproof/minisign-secret.key}"

if [ ! -f "$SECRET_KEY" ]; then
    echo "error: secret key not found at $SECRET_KEY" >&2
    echo "       set MOONPROOF_MINISIGN_SECRET_KEY or generate one with" >&2
    echo "       'minisign -G -p tools/moonproof-pubkey.pub -s ~/.moonproof/minisign-secret.key'" >&2
    exit 3
fi

if ! command -v minisign >/dev/null 2>&1; then
    echo "error: minisign binary not on PATH" >&2
    echo "       install via your package manager (apt/brew/pacman)" >&2
    exit 4
fi

minisign -S -s "$SECRET_KEY" -m "$ARTEFACT"
echo "signature written to ${ARTEFACT}.minisig"
echo "copy the base64 payload (everything after 'signature: ' on line 2)"
echo "into the matching 'minisign' field of tools/upstream-pins.toml"
