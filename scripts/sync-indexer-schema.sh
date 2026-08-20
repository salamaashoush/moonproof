#!/usr/bin/env bash
# Sync the Midnight indexer GraphQL schema into crates/indexer-client.
#
# Usage:
#   scripts/sync-indexer-schema.sh              # fetch from pinned default
#   scripts/sync-indexer-schema.sh <ref>        # fetch from branch/tag/sha
#
# The schema is vendored into the crate so builds don't depend on a local
# checkout of midnight-indexer. Re-run this script when bumping to a new
# indexer version; MUST be done in lockstep with updating the
# `midnightntwrk/indexer-standalone:<version>` pin in `harness/standalone.yml`,
# otherwise runtime queries will fail against a server that doesn't expose
# the fields our queries reference.
#
# The DEFAULT_REF below tracks the image version pinned in the harness.
# Keep both in sync (grep 'indexer-standalone:' harness/standalone.yml to
# find the pin).

set -euo pipefail

# Must match the tag pinned in harness/standalone.yml for
# `midnightntwrk/indexer-standalone`. If you bump one, bump the other.
DEFAULT_REF="v4.4.0-rc.2"
REF="${1:-$DEFAULT_REF}"
REPO="midnightntwrk/midnight-indexer"
REMOTE_PATH="indexer-api/graphql/schema-v4.graphql"
LOCAL_PATH="crates/indexer-client/graphql/schema.graphql"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

URL="https://raw.githubusercontent.com/${REPO}/${REF}/${REMOTE_PATH}"
TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT

echo "Fetching ${URL}"
curl -fsSL "$URL" -o "$TMP"

# Sanity check: schema must define the Query root, otherwise we fetched a 404
# page or partial content.
if ! grep -q '^type Query' "$TMP"; then
  echo "error: fetched file does not look like a GraphQL schema (no 'type Query')" >&2
  exit 1
fi

mv "$TMP" "$LOCAL_PATH"
trap - EXIT

LINES=$(wc -l < "$LOCAL_PATH")
echo "Wrote ${LOCAL_PATH} (${LINES} lines, ref=${REF})"

if command -v git >/dev/null 2>&1 && git diff --quiet -- "$LOCAL_PATH"; then
  echo "No changes."
else
  echo "Schema updated. Run 'cargo check -p moonproof-indexer-client' to verify codegen still compiles."
fi
