#!/usr/bin/env bash
# Compile + run the Go smoke test against the generated binding.
#
# uniffi-bindgen-go emits a flat package layout under
# bindings/go/moonproof/. The generated `.go` file imports
# `<moonproof.h>` via cgo, so we point the test's go.mod at the
# package directory and pass CGO_C/LDFLAGS so the C side resolves.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS_GO="$REPO_ROOT/bindings/go"
TEST_DIR="$REPO_ROOT/tests/bindings/go"
WORK_DIR="$REPO_ROOT/target/go-smoke"
mkdir -p "$WORK_DIR"

# Stage a Go module that pulls in the generated `bindings/go/moonproof`
# package as a relative import (`replace` directive). Keeps both source
# trees clean of the other.
cat > "$WORK_DIR/go.mod" <<EOF
module moonproof-smoke

go 1.23

require moonproof v0.0.0

replace moonproof => $BINDINGS_GO
EOF

# go.sum is only needed if external deps are pulled — we have none.
cp "$TEST_DIR"/*_test.go "$WORK_DIR/"

# Build a stand-in go.mod inside the bindings dir too, since `replace`
# needs the target to be a Go module. Idempotent — re-write each run
# with the same content so it stays in sync if the package layout
# moves.
cat > "$BINDINGS_GO/go.mod" <<EOF
module moonproof

go 1.23
EOF

echo "==> Running Go smoke tests"
cd "$WORK_DIR"
CGO_CFLAGS="-I$BINDINGS_GO/moonproof" \
CGO_LDFLAGS="-L$BINDINGS_GO -lmoonproof_sdk_ffi -Wl,-rpath,$BINDINGS_GO" \
mise exec -- go test -v ./...
