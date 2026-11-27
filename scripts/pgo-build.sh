#!/usr/bin/env bash
# Profile-Guided Optimization (PGO) build for `moonproof` and `moonproof-server`.
#
# Usage:
#   scripts/pgo-build.sh            # Full instrumented train -> merge -> PGO build
#   scripts/pgo-build.sh --check    # Verify rustc/llvm-profdata and Cargo profile without building
#
# Outputs:
#   target/pgo/production/moonproof
#   target/pgo/production/moonproof-server
#
# Requires: `rustup component add llvm-tools`
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

HOST="$(rustc -vV | sed -n 's/^host: //p')"
PROFDATA="$(rustc --print sysroot)/lib/rustlib/$HOST/bin/llvm-profdata"

if [[ ! -x "$PROFDATA" ]]; then
    echo "error: llvm-profdata not found at $PROFDATA" >&2
    echo "install with: rustup component add llvm-tools" >&2
    exit 1
fi

if [[ "${1:-}" == "--check" ]]; then
    echo "pgo toolchain ready: host=$HOST profdata=$PROFDATA"
    cargo metadata --format-version 1 --no-deps >/dev/null
    exit 0
fi

PGO_DATA="$ROOT/target/pgo-data"
rm -rf "$PGO_DATA" "$ROOT/target/pgo-gen" "$ROOT/target/pgo"
mkdir -p "$PGO_DATA"

echo "[1/4] Building instrumented binaries (--profile production)..."
RUSTFLAGS="-Cprofile-generate=$PGO_DATA" \
    CARGO_TARGET_DIR="$ROOT/target/pgo-gen" \
    cargo build --profile production -p moonproof-cli -p moonproof-server --bins

echo "[2/4] Training profile on IR execution & CLI codegen workloads..."
RUSTFLAGS="-Cprofile-generate=$PGO_DATA" \
    CARGO_TARGET_DIR="$ROOT/target/pgo-gen" \
    cargo test --profile production -p moonproof-runtime --lib -- --nocapture >/dev/null || true

RUSTFLAGS="-Cprofile-generate=$PGO_DATA" \
    CARGO_TARGET_DIR="$ROOT/target/pgo-gen" \
    cargo test --profile production -p moonproof-codegen --lib >/dev/null || true

"$ROOT/target/pgo-gen/production/moonproof" --version >/dev/null || true
"$ROOT/target/pgo-gen/production/moonproof" completions bash >/dev/null || true

echo "[3/4] Merging LLVM profile data..."
"$PROFDATA" merge -o "$PGO_DATA/merged.profdata" "$PGO_DATA"
# Content-hash the merged profile filename so compiler caches keyed on RUSTFLAGS
# never hand back objects compiled against an older profile.
CKSUM="$(cksum < "$PGO_DATA/merged.profdata" | awk '{print $1}')"
PROFFILE="$PGO_DATA/merged-${CKSUM}.profdata"
cp "$PGO_DATA/merged.profdata" "$PROFFILE"

echo "[4/4] Building PGO-optimized binaries into target/pgo/production..."
RUSTFLAGS="-Cprofile-use=$PROFFILE -Cllvm-args=-pgo-warn-missing-function" \
    CARGO_TARGET_DIR="$ROOT/target/pgo" \
    cargo build --profile production -p moonproof-cli -p moonproof-server --bins

echo "ok: PGO binaries built at:"
ls -lh "$ROOT/target/pgo/production/moonproof" "$ROOT/target/pgo/production/moonproof-server"
