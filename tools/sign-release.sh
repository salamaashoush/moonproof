#!/usr/bin/env bash
# Sign a release artefact (.tar.xz / .zip) with the maintainer
# minisign key. Run by the maintainer offline after `cargo dist build`
# has produced the release archives. The resulting `<archive>.minisig`
# files get attached to the GitHub Release alongside the archives so
# `tools/install.sh` can verify them at install time.
#
# Usage:
#   tools/sign-release.sh <archive>...
#
# Example:
#   tools/sign-release.sh \
#     target/distrib/moonproof-cli-x86_64-unknown-linux-gnu.tar.xz \
#     target/distrib/moonproof-cli-aarch64-apple-darwin.tar.xz

set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "usage: $0 <archive>..." >&2
    exit 2
fi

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

for archive in "$@"; do
    if [ ! -f "$archive" ]; then
        echo "error: archive not found: $archive" >&2
        exit 5
    fi
    minisign -S -s "$SECRET_KEY" -m "$archive"
    echo "signed: $archive -> ${archive}.minisig"
done

echo
echo "Upload each <archive> AND its <archive>.minisig as a release asset."
