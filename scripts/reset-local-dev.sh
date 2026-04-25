#!/usr/bin/env bash
# Hard-reset the local Midnight network: tear down containers AND delete
# their volumes, then start a fresh instance. Use before running
# integration tests that mutate chain state (e.g.
# `funded_transfer_with_dust_fee_reaches_in_block`) when the harness has
# been used in a previous test run.
#
# Why this matters: `midnight-node` persists its chain DB in a Docker
# volume. Between test runs that consume dust or NIGHT UTXOs, the
# persisted state drifts and tests become non-idempotent (they pass on
# first run, fail on subsequent runs with `Proving: Failed direct
# assertion` or `MalformedError::InvalidDustSpendProof` because the
# inputs they expect are no longer available).
#
# Usage:
#   scripts/reset-local-dev.sh           # wipe + start
#   scripts/reset-local-dev.sh --no-start # wipe only

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HARNESS="$ROOT/harness"

if [[ ! -f "$HARNESS/standalone.yml" ]]; then
  echo "error: $HARNESS/standalone.yml missing" >&2
  echo "       regenerate via: scripts/sync-local-dev.sh" >&2
  exit 1
fi

if docker compose version >/dev/null 2>&1; then
  DC="docker compose"
elif command -v docker-compose >/dev/null 2>&1; then
  DC="docker-compose"
else
  echo "error: docker compose not available" >&2
  exit 1
fi

cd "$HARNESS"
echo "Tearing down harness containers AND volumes..."
$DC -f standalone.yml down --volumes --remove-orphans

if [[ "${1:-}" == "--no-start" ]]; then
  echo "Harness wiped. Run scripts/start-local-dev.sh to restart."
  exit 0
fi

echo
exec "$ROOT/scripts/start-local-dev.sh"
