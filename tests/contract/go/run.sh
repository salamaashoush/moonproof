#!/usr/bin/env bash
# Run the Go contract test harness.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS_GO="$REPO_ROOT/bindings/ffi/go"
TEST_DIR="$REPO_ROOT/tests/contract/go"
WORK_DIR="$REPO_ROOT/target/go-contract"
mkdir -p "$WORK_DIR"

# Stage a Go module that pulls the bindings via `replace` (same shape
# as tests/bindings/go/run.sh).
cat > "$WORK_DIR/go.mod" <<EOF
module moonproof-contract

go 1.23

require github.com/salamaashoush/moonproof-go v0.0.0

replace github.com/salamaashoush/moonproof-go => $BINDINGS_GO
EOF

cp "$TEST_DIR/contract_test.go" "$WORK_DIR/"

# Codegen-emitted counter facade — exercised by the generated_counter_*
# scenarios. Its bindings import resolves through the `replace` above.
FACADES="$WORK_DIR/counter"
echo "==> Emitting counter facade"
(cd "$REPO_ROOT" && cargo run -q -p moonproof-codegen --example emit -- counter go "$FACADES" >/dev/null)

echo "==> Running Go contract harness"
cd "$WORK_DIR"
MOONPROOF_CONTRACT_SCENARIOS="$REPO_ROOT/tests/contract/scenarios.json" \
mise exec -- go test -v ./...
