#!/usr/bin/env bash
# Start a local Midnight development network for moonproof integration tests.
#
# Uses the vendored docker-compose definition in `harness/standalone.yml` to
# spin up:
#   - midnight-node         (localhost:9944)
#   - midnight-indexer      (localhost:8088, GraphQL at /api/v4/graphql)
#   - midnight-proof-server (localhost:6300)
#
# The compose file is vendored from midnightntwrk/midnight-local-dev — refresh
# it with scripts/sync-local-dev.sh.
#
# After start, tests can be run with:
#   cargo test --workspace -- --ignored
#
# Integration tests skip gracefully if services are down, so production
# `cargo test` is safe to run without this.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HARNESS="$ROOT/harness"

if [[ ! -f "$HARNESS/standalone.yml" ]]; then
  echo "error: $HARNESS/standalone.yml missing" >&2
  echo "       regenerate via: scripts/sync-local-dev.sh" >&2
  exit 1
fi

# Pick docker compose command — support both plugin syntax and legacy binary.
if docker compose version >/dev/null 2>&1; then
  DC="docker compose"
elif command -v docker-compose >/dev/null 2>&1; then
  DC="docker-compose"
else
  echo "error: docker compose not available" >&2
  exit 1
fi

echo "Starting local Midnight network from $HARNESS/standalone.yml"
cd "$HARNESS"
$DC -f standalone.yml up -d

echo
echo "Waiting for services to become healthy..."

INDEXER_URL="${MOONPROOF_INDEXER_URL:-http://127.0.0.1:8088}"
NODE_URL="${MOONPROOF_NODE_URL:-http://127.0.0.1:9944}"
PROOF_URL="${MOONPROOF_PROOF_SERVER_URL:-http://127.0.0.1:6300}"

poll() {
  local name="$1"
  local url="$2"
  local deadline=$(( $(date +%s) + 180 ))
  while (( $(date +%s) < deadline )); do
    if curl -fsS --max-time 2 "$url" >/dev/null 2>&1; then
      echo "  ✓ $name reachable at $url"
      return 0
    fi
    sleep 2
  done
  echo "  ✗ $name did not become ready within 180s (tried $url)" >&2
  return 1
}

# The indexer's /api/v4/graphql only accepts POST — a GET returns 405, which
# curl -fsS treats as failure. Probe with a minimal introspection query so we
# verify the GraphQL server is actually responding, not just that the port is
# bound. Expected response: {"data":{"__typename":"Query"}}.
poll_graphql() {
  local name="$1"
  local url="$2"
  local deadline=$(( $(date +%s) + 180 ))
  while (( $(date +%s) < deadline )); do
    if curl -fsS --max-time 2 -X POST \
         -H 'Content-Type: application/json' \
         -d '{"query":"{__typename}"}' \
         "$url" 2>/dev/null | grep -q '"__typename":"Query"'; then
      echo "  ✓ $name reachable at $url"
      return 0
    fi
    sleep 2
  done
  echo "  ✗ $name did not become ready within 180s (tried $url)" >&2
  return 1
}

poll         "node"         "$NODE_URL/health" || exit 1
poll         "proof-server" "$PROOF_URL/health" || exit 1
poll_graphql "indexer"      "$INDEXER_URL/api/v4/graphql" || exit 1

echo
echo "Local Midnight network is up."
echo "Run integration tests with:"
echo "  cargo test --workspace -- --ignored"
