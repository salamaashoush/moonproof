#!/usr/bin/env bash
#
# Compile a curated subset of `compact/examples/*.compact` (and any
# explicitly-listed external sources) via the patched compactc fork
# and commit the resulting `runtime-ir.json` + source side-by-side
# under `crates/runtime-ir/tests/fixtures/extracted_<name>.{compact,json}`.
#
# Extracts a representative slice of the compactc example corpus to
# surface IR shapes the existing committed fixtures don't reach. Each
# new gap-targeted fixture appends to the FIXTURES array below.
#
# Inputs
# ------
#   - The patched fork checkout at $COMPACTC_REPO (default
#     /home/sashoush/Workspace/compact). Must contain
#     scripts/build-compactc.sh and the Scheme sources.
#   - Upstream zkir + zkir-v3 from $HOME/.compact/versions/*/*/
#     (the official compactc installer drops them there). Required
#     because the patched compactc shells out to zkir for proof-key
#     generation.
#
# Output
# ------
#   - For each entry in the FIXTURES array below: copies the
#     `.compact` source AND the compiler-emitted `runtime-ir.json`
#     into `crates/runtime-ir/tests/fixtures/extracted_<name>.{compact,json}`.
#   - Logs each fixture's status. Compactc rejection is logged + skipped
#     (NOT fatal) so a fixture-list expansion can be developed
#     incrementally.
#
# Idempotent: re-running with the same FIXTURES array produces the
# same outputs (the patched compactc emits deterministic IR JSON).

set -euo pipefail

COMPACTC_REPO="${COMPACTC_REPO:-$HOME/Workspace/compact}"
MOONPROOF_REPO="$(cd "$(dirname "$0")/.." && pwd)"
FIXTURES_DIR="$MOONPROOF_REPO/crates/runtime-ir/tests/fixtures"
STAGING_DIR="${STAGING_DIR:-/tmp/compactc-out}"
WORK_DIR="${WORK_DIR:-/tmp/compactc-fixtures-out}"

# Each entry: `<source>:<fixture-name>`. Two source forms:
#   * upstream: bare path relative to $COMPACTC_REPO
#   * in-tree: `local:<rel>` where <rel> is relative to
#     $FIXTURES_DIR/sources
# Output is written as `extracted_<fixture-name>.{compact,cbor}` for
# the corpus fixtures, and as `<fixture-name>.{compact,cbor}` for the
# OwlID contracts (which have hand-written tests against those exact
# basenames).
FIXTURES=(
  "examples/tiny.compact:tiny"
  "examples/election.compact:election"
  # examples/proposal.compact is exploratory pseudo-code in compactc's
  # tree (uses `type Ledger = { ... }` sugar, snake_case stdlib names,
  # and chained field access not in the current grammar). It does not
  # parse with any released compactc and is excluded.
  "examples/zerocash.compact:zerocash"
  "examples/casts/advanced_casts.compact:advanced_casts"
  "examples/bytes/test_basic_bytes.compact:basic_bytes"
  # Pre-populates a Map<Field, Field> with 100 entries in its
  # constructor — exercises Map.insert at construction time.
  "examples/composable/direct/Calculator.compact:calculator"
  # ADT shape coverage — exercises Map / Set / MerkleTree /
  # HistoricMerkleTree ledger fields with full circuit-call assertion
  # bodies. Map / Set come from upstream; the MerkleTree circuits are
  # in-tree because the upstream examples assert the same
  # `checkRoot(digest)` is both true and false on the same call.
  "examples/adt/tests/map_field_field.compact:map_field_field"
  "examples/adt/tests/set_field.compact:set_field"
  "local:merkletree_field.compact:merkletree_field"
  "local:historicmerkletree_field.compact:historicmerkletree_field"
  # Empty vector literals (`default<[]>`, `slice<0>([], 0)`) emit the
  # `Unknown` type-name for the degenerate element type. Covers the
  # TypeDescriptor::Unknown deserialiser arm.
  "examples/multiconst/multiconst.compact:empty_vector"
)

# OwlID contracts. Sources live under `sources/` so the script is the
# single regenerator for their CBORs.
OWLID_FIXTURES=(
  "local:identity_registry.compact:identity_registry"
  "local:issuer_registry.compact:issuer_registry"
  "local:revocation_registry.compact:revocation_registry"
)

log() { printf '==> %s\n' "$*" >&2; }
warn() { printf 'WARN: %s\n' "$*" >&2; }

stage_compactc() {
  if [ ! -x "$STAGING_DIR/compactc.bin" ] \
      || [ "$COMPACTC_REPO/compiler/runtime-ir-passes.ss" -nt "$STAGING_DIR/compactc.bin" ]; then
    log "patched compactc binary missing or stale; rebuilding"
    if [ ! -x "$COMPACTC_REPO/scripts/build-compactc.sh" ]; then
      echo "error: $COMPACTC_REPO/scripts/build-compactc.sh not found" >&2
      exit 1
    fi
    ( cd "$COMPACTC_REPO" && ./scripts/build-compactc.sh )
    mkdir -p "$STAGING_DIR"
    # The toolchain ships zkir / zkir-v3 read-only, so a plain `cp`
    # over a previous staging copy fails with EACCES. Remove first.
    rm -f "$STAGING_DIR/compactc.bin"
    cp "$COMPACTC_REPO/obj/compactc" "$STAGING_DIR/compactc.bin"
  fi
  # zkir + zkir-v3 from upstream installer — pick the latest version.
  local versions_root="$HOME/.compact/versions"
  if [ ! -d "$versions_root" ]; then
    echo "error: $versions_root not found; install upstream compactc to populate zkir/zkir-v3" >&2
    exit 1
  fi
  local latest
  latest="$(ls -1 "$versions_root" | sort -V | tail -n 1)"
  local triple_dir
  triple_dir="$(ls -1d "$versions_root/$latest"/*/ | tail -n 1)"
  for tool in zkir zkir-v3; do
    if [ ! -x "$STAGING_DIR/$tool" ] \
        || [ "${triple_dir%/}/$tool" -nt "$STAGING_DIR/$tool" ]; then
      rm -f "$STAGING_DIR/$tool"
      cp "${triple_dir%/}/$tool" "$STAGING_DIR/$tool"
    fi
  done
  log "staged: $STAGING_DIR/{compactc.bin,zkir,zkir-v3}"
}

compile_one() {
  local rel_source="$1"
  local fixture_name="$2"
  local out_basename="$3"
  local source_path
  if [[ "$rel_source" == local:* ]]; then
    source_path="$FIXTURES_DIR/sources/${rel_source#local:}"
  else
    source_path="$COMPACTC_REPO/$rel_source"
  fi
  local out_dir="$WORK_DIR/$fixture_name"

  if [ ! -f "$source_path" ]; then
    warn "$fixture_name: source not found at $source_path; skipping"
    return 0
  fi

  rm -rf "$out_dir"
  mkdir -p "$out_dir"

  log "compiling $rel_source -> $fixture_name"
  if ! PATH="$STAGING_DIR:$PATH" "$STAGING_DIR/compactc.bin" "$source_path" "$out_dir" 2>&1 \
       | tee "$out_dir/compile.log" | tail -3 > "$out_dir/compile.tail"; then
    warn "$fixture_name: compactc failed; see $out_dir/compile.log"
    sed -e 's/^/    /' "$out_dir/compile.log" >&2 || true
    return 0
  fi

  local ir_cbor="$out_dir/compiler/runtime-ir.cbor"
  if [ ! -f "$ir_cbor" ]; then
    warn "$fixture_name: compactc succeeded but produced no runtime-ir.cbor"
    return 0
  fi

  if [ "$source_path" != "$FIXTURES_DIR/$out_basename.compact" ]; then
    cp "$source_path" "$FIXTURES_DIR/$out_basename.compact"
  fi
  cp "$ir_cbor"     "$FIXTURES_DIR/$out_basename.cbor"
  log "  wrote $FIXTURES_DIR/$out_basename.{compact,cbor}"
}

# ---------------------------------------------------------------------

mkdir -p "$FIXTURES_DIR" "$WORK_DIR"

stage_compactc

for entry in "${FIXTURES[@]}"; do
  rel="${entry%:*}"
  name="${entry##*:}"
  compile_one "$rel" "$name" "extracted_$name"
done

for entry in "${OWLID_FIXTURES[@]}"; do
  rel="${entry%:*}"
  name="${entry##*:}"
  compile_one "$rel" "$name" "$name"
done

total=$((${#FIXTURES[@]} + ${#OWLID_FIXTURES[@]}))
log "done. $total fixtures attempted; check $FIXTURES_DIR for results."
