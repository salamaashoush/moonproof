#!/usr/bin/env bash
# Sync the reference local-network compose file into harness/.
#
# Usage:
#   scripts/sync-local-dev.sh              # fetch from the pinned default
#   scripts/sync-local-dev.sh <ref>        # fetch from a branch/tag/sha
#
# Upstream archived midnight-local-dev on 2026-10-14; the local network
# now ships with every example in midnightntwrk/midnight-examples, and
# all of them carry the same compose.yml. The harness itself is driven
# from crates/harness/src/spec.rs, so this file is the reference its
# image pins and container env are checked against, not something the
# harness reads. Bump both together, along with
# scripts/sync-indexer-schema.sh when the indexer image moves.

set -euo pipefail

DEFAULT_REF="953f8648b20d82bf5ebf486381f62a1aa2d22d3c"
REF="${1:-$DEFAULT_REF}"
REPO="midnightntwrk/midnight-examples"
REMOTE_PATH="examples/calculator/compose.yml"
LOCAL_PATH="harness/standalone.yml"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

URL="https://raw.githubusercontent.com/${REPO}/${REF}/${REMOTE_PATH}"
TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT

echo "Fetching ${URL}"
curl -fsSL "$URL" -o "$TMP"

for svc in proof-server indexer-standalone midnight-node; do
  if ! grep -q "midnightntwrk/${svc}:" "$TMP"; then
    echo "error: fetched file has no midnightntwrk/${svc} image" >&2
    exit 1
  fi
done

{
  echo "# Vendored from ${REPO} ${REF}:${REMOTE_PATH}"
  echo "# Keep in sync via: scripts/sync-local-dev.sh [ref]"
  cat "$TMP"
} > "$LOCAL_PATH"

echo "Wrote ${LOCAL_PATH} (ref=${REF})"
grep -n 'image:' "$LOCAL_PATH"
