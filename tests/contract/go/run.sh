#!/usr/bin/env bash
# Run the Go contract test harness.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS_GO="$REPO_ROOT/bindings/go"
TEST_DIR="$REPO_ROOT/tests/contract/go"
WORK_DIR="$REPO_ROOT/target/go-contract"
mkdir -p "$WORK_DIR"

# Stage a Go module that pulls the bindings via `replace` (same shape
# as tests/bindings/go/run.sh).
cat > "$WORK_DIR/go.mod" <<EOF
module moonproof-contract

go 1.23

require moonproof v0.0.0

replace moonproof => $BINDINGS_GO
EOF

cp "$TEST_DIR/contract_test.go" "$WORK_DIR/"

# Make sure the bindings dir has its own go.mod (cgo replace target).
cat > "$BINDINGS_GO/go.mod" <<EOF
module moonproof

go 1.23
EOF

echo "==> Running Go contract harness"
cd "$WORK_DIR"
CGO_CFLAGS="-I$BINDINGS_GO/moonproof" \
CGO_LDFLAGS="-L$BINDINGS_GO -lmoonproof_sdk_ffi -Wl,-rpath,$BINDINGS_GO" \
MOONPROOF_CONTRACT_SCENARIOS="$REPO_ROOT/tests/contract/scenarios.json" \
mise exec -- go test -v ./...
