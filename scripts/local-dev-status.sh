#!/usr/bin/env bash
# Quick reachability check for the local Midnight network.
# Exits 0 if all three services respond, 1 otherwise.

INDEXER_URL="${MOONPROOF_INDEXER_URL:-http://127.0.0.1:8088}"
NODE_URL="${MOONPROOF_NODE_URL:-http://127.0.0.1:9944}"
PROOF_URL="${MOONPROOF_PROOF_SERVER_URL:-http://127.0.0.1:6300}"

ok=0
check_get() {
  local name="$1"
  local url="$2"
  if curl -fsS --max-time 2 "$url" >/dev/null 2>&1; then
    printf "  %-14s ✓ reachable   (%s)\n" "$name" "$url"
  else
    printf "  %-14s ✗ unreachable (%s)\n" "$name" "$url"
    ok=1
  fi
}

# The indexer's /api/v4/graphql only accepts POST — a GET returns 405, which
# curl -fsS treats as failure. Probe with a minimal introspection query so we
# verify the GraphQL server is actually responding, not just that the port is
# bound. Expected response: {"data":{"__typename":"Query"}}.
check_graphql() {
  local name="$1"
  local url="$2"
  if curl -fsS --max-time 2 -X POST \
       -H 'Content-Type: application/json' \
       -d '{"query":"{__typename}"}' \
       "$url" 2>/dev/null | grep -q '"__typename":"Query"'; then
    printf "  %-14s ✓ reachable   (%s)\n" "$name" "$url"
  else
    printf "  %-14s ✗ unreachable (%s)\n" "$name" "$url"
    ok=1
  fi
}

check_get     "node"         "$NODE_URL/health"
check_get     "proof-server" "$PROOF_URL/health"
check_graphql "indexer"      "$INDEXER_URL/api/v4/graphql"

exit $ok
