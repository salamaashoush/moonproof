#!/usr/bin/env bash
# Refresh the vendored local-dev harness from upstream midnight-local-dev.
#
# Usage:
#   scripts/sync-local-dev.sh              # from main
#   scripts/sync-local-dev.sh <ref>        # from branch/tag/sha
#
# Pulls the compose file + env file into `harness/`, rewriting the env_file
# reference to match our local rename (standalone.env instead of
# standalone.env.example). Re-run when upstream bumps any of the container
# images — commit the diff alongside any matching schema refresh
# (scripts/sync-indexer-schema.sh).

set -euo pipefail

REF="${1:-main}"
REPO="midnightntwrk/midnight-local-dev"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HARNESS="$ROOT/harness"
mkdir -p "$HARNESS"

YML_REMOTE="https://raw.githubusercontent.com/${REPO}/${REF}/standalone.yml"
ENV_REMOTE="https://raw.githubusercontent.com/${REPO}/${REF}/standalone.env.example"

YML_LOCAL="$HARNESS/standalone.yml"
ENV_LOCAL="$HARNESS/standalone.env"

TMP_YML="$(mktemp)"
TMP_ENV="$(mktemp)"
trap 'rm -f "$TMP_YML" "$TMP_ENV"' EXIT

echo "Fetching $YML_REMOTE"
curl -fsSL "$YML_REMOTE" -o "$TMP_YML"
echo "Fetching $ENV_REMOTE"
curl -fsSL "$ENV_REMOTE" -o "$TMP_ENV"

# Sanity checks: compose file must declare our three services; env file must
# reference APP__INFRA__NODE__URL. Guards against 404 pages or partial fetches.
for svc in proof-server indexer node; do
  if ! grep -q "^  ${svc}:" "$TMP_YML"; then
    echo "error: fetched standalone.yml is missing service '$svc'" >&2
    exit 1
  fi
done
if ! grep -q '^APP__INFRA__NODE__URL=' "$TMP_ENV"; then
  echo "error: fetched standalone.env.example does not look like a Midnight dev env file" >&2
  exit 1
fi

# Local edit: we rename `standalone.env.example` → `standalone.env` so the
# filename matches its actual purpose (it's the env file, not an example).
sed -i 's|env_file: standalone\.env\.example|env_file: standalone.env|g' "$TMP_YML"

HEADER_YML=$'# Vendored from midnightntwrk/midnight-local-dev '"${REF}"$':standalone.yml\n# Keep in sync via: scripts/sync-local-dev.sh [ref]\n# Local modifications: env_file points at the vendored `standalone.env`.\n'
HEADER_ENV=$'# Vendored from midnightntwrk/midnight-local-dev '"${REF}"$':standalone.env.example.\n# Keep in sync via: scripts/sync-local-dev.sh [ref]\n#\n# Environment variables for the standalone indexer container. These are dev\n# defaults for local use only — the secret below is a fixed test value from\n# upstream and is NOT appropriate for any production-like deployment.\n'

printf '%s\n' "$HEADER_YML" "$(cat "$TMP_YML")" > "$YML_LOCAL"
printf '%s\n' "$HEADER_ENV" "$(cat "$TMP_ENV")" > "$ENV_LOCAL"

trap - EXIT

echo "Wrote:"
echo "  $YML_LOCAL"
echo "  $ENV_LOCAL"

if command -v git >/dev/null 2>&1; then
  if git diff --quiet -- "$YML_LOCAL" "$ENV_LOCAL" 2>/dev/null; then
    echo "No changes."
  else
    echo
    echo "Harness updated. Next steps:"
    echo "  1. Check if the GraphQL schema needs refreshing too:"
    echo "       scripts/sync-indexer-schema.sh"
    echo "  2. Run 'cargo test --workspace' to verify schema/codegen compat."
    echo "  3. Commit the diff."
  fi
fi
