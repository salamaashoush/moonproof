#!/usr/bin/env bash
# Tear down the local Midnight development network started by
# start-local-dev.sh. Safe to run multiple times.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HARNESS="$ROOT/harness"

if [[ ! -f "$HARNESS/standalone.yml" ]]; then
  echo "warn: $HARNESS/standalone.yml missing; nothing to stop" >&2
  exit 0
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
$DC -f standalone.yml down --remove-orphans
echo "Local Midnight network stopped."
