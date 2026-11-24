#!/usr/bin/env bash
# Run the Ruby contract test harness — loads
# tests/contract/scenarios.json and asserts every scenario behaves
# identically across bindings.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TEST_DIR="$REPO_ROOT/tests/contract/ruby"

# Codegen-emitted counter facade — exercised by the generated_counter_*
# scenarios so the emitter output itself is part of the contract suite.
FACADES="$REPO_ROOT/target/generated-facades/ruby"
echo "==> Emitting counter facade"
(cd "$REPO_ROOT" && cargo run -q -p moonproof-codegen --example emit -- counter ruby "$FACADES" >/dev/null)

# The binding needs the `ffi` gem its gemspec declares; Bundler installs
# it against the locked version and puts it on the load path.
export BUNDLE_GEMFILE="$TEST_DIR/Gemfile"
echo "==> Installing Ruby gem dependencies"
mise -C "$REPO_ROOT" exec -- bundle install --quiet

echo "==> Running Ruby contract harness"
mise -C "$REPO_ROOT" exec -- bundle exec ruby "$TEST_DIR/contract_test.rb" "$REPO_ROOT/tests/contract/scenarios.json"
