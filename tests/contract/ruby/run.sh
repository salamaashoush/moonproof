#!/usr/bin/env bash
# Run the Ruby contract test harness — loads
# tests/contract/scenarios.json and asserts every scenario behaves
# identically across bindings.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ruby"
TEST_DIR="$REPO_ROOT/tests/contract/ruby"

# Codegen-emitted counter facade — exercised by the generated_counter_*
# scenarios so the emitter output itself is part of the contract suite.
FACADES="$REPO_ROOT/target/generated-facades/ruby"
echo "==> Emitting counter facade"
(cd "$REPO_ROOT" && cargo run -q -p moonproof-codegen --example emit -- counter ruby "$FACADES" >/dev/null)

echo "==> Running Ruby contract harness"
LD_LIBRARY_PATH="$BINDINGS:${LD_LIBRARY_PATH:-}" \
mise exec -- ruby "$TEST_DIR/contract_test.rb" "$REPO_ROOT/tests/contract/scenarios.json"
