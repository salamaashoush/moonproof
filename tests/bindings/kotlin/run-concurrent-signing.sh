#!/usr/bin/env bash
# Run the Kotlin concurrent_signing_does_not_reuse_nonces regression.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/kotlin/src/main"
TEST_DIR="$REPO_ROOT/tests/bindings/kotlin"
WORK_DIR="$REPO_ROOT/target/kotlin-smoke"

# Bootstrap JNA / coroutines from the smoke runner if not already present.
JNA_JAR="$WORK_DIR/jna-5.14.0.jar"
COROUTINES_JAR="$WORK_DIR/kotlinx-coroutines-core-jvm-1.9.0.jar"
if [[ ! -f "$JNA_JAR" || ! -f "$COROUTINES_JAR" ]]; then
  "$REPO_ROOT/tests/bindings/kotlin/run.sh" >/dev/null
fi

JAR="$WORK_DIR/concurrent-signing.jar"

echo "==> Compiling Kotlin nonce-reuse regression"
mise -C "$REPO_ROOT" exec -- kotlinc \
  -classpath "$JNA_JAR:$COROUTINES_JAR" \
  -include-runtime \
  -d "$JAR" \
  "$BINDINGS/kotlin/uniffi/moonproof/moonproof.kt" \
  "$BINDINGS/kotlin/com/moonproof/runtimeffi/NativeLibraryLoader.kt" \
  "$TEST_DIR/ConcurrentSigningTest.kt"

echo "==> Running Kotlin nonce-reuse regression"
mise -C "$REPO_ROOT" exec -- java \
  -classpath "$JAR:$JNA_JAR:$COROUTINES_JAR:$BINDINGS/resources" \
  moonproof.tests.ConcurrentSigningTestKt
