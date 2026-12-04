#!/usr/bin/env bash
# Compile + run the Go smoke test against the generated binding.
#
# Stages a Go module that pulls in bindings/ffi/go (module
# github.com/salamaashoush/moonproof-go) through a `replace` directive.
# The package's own cgo_<os>_<arch>.go files point cgo at its lib/
# directory, so no CGO_* flags are needed here.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS_GO="$REPO_ROOT/bindings/ffi/go"
TEST_DIR="$REPO_ROOT/tests/bindings/go"
WORK_DIR="$REPO_ROOT/target/go-smoke"
mkdir -p "$WORK_DIR"

cat > "$WORK_DIR/go.mod" <<EOF
module moonproof-smoke

go 1.23

require github.com/salamaashoush/moonproof-go v0.0.0

replace github.com/salamaashoush/moonproof-go => $BINDINGS_GO
EOF

cp "$TEST_DIR"/*_test.go "$WORK_DIR/"

echo "==> Running Go smoke tests"
MOONPROOF_COUNTER_IR_FIXTURE="$REPO_ROOT/crates/runtime-ir/tests/fixtures/counter.mpir" \
  mise -C "$REPO_ROOT" exec -- go -C "$WORK_DIR" test -v ./...
