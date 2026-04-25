#!/usr/bin/env bash
# Register the moonproof:// URL scheme on Linux.
# Run after installing the binary.

set -euo pipefail

DESKTOP_FILE="$(dirname "$0")/moonproof.desktop"
DEST="$HOME/.local/share/applications/moonproof.desktop"

# Copy .desktop file
cp "$DESKTOP_FILE" "$DEST"

# Register as handler for moonproof:// URLs
xdg-mime default moonproof.desktop x-scheme-handler/moonproof

echo "Registered moonproof:// URL scheme handler."
echo "Desktop file installed to: $DEST"
