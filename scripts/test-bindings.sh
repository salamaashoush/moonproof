#!/usr/bin/env bash
# Run every host-language binding's test suite end-to-end.
#
# Order: smoke tests, contract scenarios, the nonce-reuse
# regression. Each language reports its own pass/fail; the script
# returns a non-zero exit code if any language fails.
#
# Languages: Python, Kotlin (also covers Java consumers), Swift, Go,
# C# and Ruby. Ruby reports the foreign callback-trait cases as skips
# while uniffi-rs#3010 blocks them upstream.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PYTHONPATH_ROOT="$REPO_ROOT"
FAILURES=()

run_step() {
  local name="$1"
  shift
  echo
  echo "================================================================"
  echo "  $name"
  echo "================================================================"
  if "$@"; then
    echo "[PASS] $name"
  else
    echo "[FAIL] $name"
    FAILURES+=("$name")
  fi
}

# Make sure bindings are fresh — cheap if nothing changed.
"$REPO_ROOT/scripts/generate-ffi-packages.sh"

# The two FFI stacks (napi packages/runtime, uniffi crates/ffi)
# hand-maintain the same runtime surface; drift fails here.
run_step "surface parity: napi <-> uniffi runtime types" \
  python3 "$REPO_ROOT/scripts/check-surface-parity.py"

# -----------------------------------------------------------------------------
# Python
# -----------------------------------------------------------------------------
run_step "python: smoke" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.bindings.python.test_smoke"
run_step "python: concurrent signing (nonce-reuse defense)" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.bindings.python.test_concurrent_signing"
run_step "python: cross-binding contract" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.contract.python.contract_test"

# -----------------------------------------------------------------------------
# Kotlin
# -----------------------------------------------------------------------------
run_step "kotlin: smoke" \
  "$REPO_ROOT/tests/bindings/kotlin/run.sh"
run_step "kotlin: concurrent signing (nonce-reuse defense)" \
  "$REPO_ROOT/tests/bindings/kotlin/run-concurrent-signing.sh"
run_step "kotlin: cross-binding contract" \
  "$REPO_ROOT/tests/contract/kotlin/run.sh"

# -----------------------------------------------------------------------------
# Swift
# -----------------------------------------------------------------------------
run_step "swift: smoke" \
  "$REPO_ROOT/tests/bindings/swift/run.sh"
run_step "swift: concurrent signing (nonce-reuse defense)" \
  "$REPO_ROOT/tests/bindings/swift/run-concurrent-signing.sh"
run_step "swift: cross-binding contract" \
  "$REPO_ROOT/tests/contract/swift/run.sh"

# -----------------------------------------------------------------------------
# Go (smoke + nonce-reuse run from one `go test ./...`)
# -----------------------------------------------------------------------------
run_step "go: smoke + concurrent signing (nonce-reuse defense)" \
  "$REPO_ROOT/tests/bindings/go/run.sh"
run_step "go: cross-binding contract" \
  "$REPO_ROOT/tests/contract/go/run.sh"

# -----------------------------------------------------------------------------
# Ruby — contract scenarios via the with_foreign surface. Foreign
# callback traits (SigningProvider) skip until uniffi-rs#3010 lands.
# -----------------------------------------------------------------------------
run_step "ruby: testkit simulator" \
  bash -c "BUNDLE_GEMFILE='$REPO_ROOT/tests/contract/ruby/Gemfile' mise -C '$REPO_ROOT' exec -- bash -c 'bundle check >/dev/null 2>&1 || bundle install --quiet; bundle exec ruby \"$REPO_ROOT/tests/bindings/ruby/test_testkit.rb\"'"
run_step "ruby: cross-binding contract" \
  "$REPO_ROOT/tests/contract/ruby/run.sh"

# -----------------------------------------------------------------------------
# .NET — smoke test, compiled into one assembly with the generated
# binding. A UniFFI contract-version mismatch fails the step.
# -----------------------------------------------------------------------------
run_step "dotnet: smoke" \
  "$REPO_ROOT/tests/bindings/dotnet/run.sh"

# -----------------------------------------------------------------------------
# Summary
# -----------------------------------------------------------------------------
echo
echo "================================================================"
echo "  Summary"
echo "================================================================"
if [[ ${#FAILURES[@]} -eq 0 ]]; then
  echo "All binding tests passed."
  exit 0
else
  echo "Failures (${#FAILURES[@]}):"
  for f in "${FAILURES[@]}"; do
    echo "  - $f"
  done
  exit 1
fi
