#!/usr/bin/env bash
# Run every host-language binding's test suite end-to-end.
#
# Order: smoke tests, contract scenarios, RFC-mandated nonce-reuse
# regression. Each language reports its own pass/fail; the script
# returns a non-zero exit code if any language fails.
#
# Per RFC 0001 §"Phased rollout" the matrix is:
#   Python   ✓ (Phase B)
#   Kotlin   ✓ (Phase C, also covers Java consumers via JVM)
#   Swift    ✓ (Phase C, iOS coverage)
#   Go       ✓ (Phase D, NordSecurity bindgen)
#   C#       ◐ binding generated, runtime BLOCKED on uniffi-bindgen-cs
#               catching up to UniFFI 0.31 — exits 0 with diagnostic
#   Ruby     ◐ contract scenarios run; foreign callback traits still
#               blocked upstream (uniffi-rs#3010), reported as skips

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
"$REPO_ROOT/scripts/generate-bindings.sh"

# The two FFI stacks (napi packages/runtime, uniffi crates/ffi)
# hand-maintain the same runtime surface; drift fails here.
run_step "surface parity: napi <-> uniffi runtime types" \
  python3 "$REPO_ROOT/scripts/check-surface-parity.py"

# -----------------------------------------------------------------------------
# Python
# -----------------------------------------------------------------------------
run_step "python: smoke" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.bindings.python.test_smoke"
run_step "python: concurrent signing (RFC mandate)" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.bindings.python.test_concurrent_signing"
run_step "python: cross-binding contract" \
  bash -c "cd '$REPO_ROOT' && python3 -m unittest tests.contract.python.contract_test"

# -----------------------------------------------------------------------------
# Kotlin
# -----------------------------------------------------------------------------
run_step "kotlin: smoke" \
  "$REPO_ROOT/tests/bindings/kotlin/run.sh"
run_step "kotlin: concurrent signing (RFC mandate)" \
  "$REPO_ROOT/tests/bindings/kotlin/run-concurrent-signing.sh"
run_step "kotlin: cross-binding contract" \
  "$REPO_ROOT/tests/contract/kotlin/run.sh"

# -----------------------------------------------------------------------------
# Swift
# -----------------------------------------------------------------------------
run_step "swift: smoke" \
  "$REPO_ROOT/tests/bindings/swift/run.sh"
run_step "swift: concurrent signing (RFC mandate)" \
  "$REPO_ROOT/tests/bindings/swift/run-concurrent-signing.sh"
run_step "swift: cross-binding contract" \
  "$REPO_ROOT/tests/contract/swift/run.sh"

# -----------------------------------------------------------------------------
# Go (smoke + nonce-reuse run from one `go test ./...`)
# -----------------------------------------------------------------------------
run_step "go: smoke + concurrent signing (RFC mandate)" \
  "$REPO_ROOT/tests/bindings/go/run.sh"
run_step "go: cross-binding contract" \
  "$REPO_ROOT/tests/contract/go/run.sh"

# -----------------------------------------------------------------------------
# Ruby — contract scenarios via the with_foreign surface. Foreign
# callback traits (SigningProvider) skip until uniffi-rs#3010 lands.
# -----------------------------------------------------------------------------
run_step "ruby: cross-binding contract" \
  "$REPO_ROOT/tests/contract/ruby/run.sh"

# -----------------------------------------------------------------------------
# .NET — runtime currently blocked on bindgen catching up to UniFFI 0.31.
# The smoke runner exits 0 with a "BLOCKED" diagnostic; we still run it so
# the diagnostic shows up in the matrix.
# -----------------------------------------------------------------------------
run_step "dotnet: smoke (BLOCKED upstream — exits 0 if check fires correctly)" \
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
