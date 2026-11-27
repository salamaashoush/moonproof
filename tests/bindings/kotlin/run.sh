#!/usr/bin/env bash
# Compile + run the Kotlin smoke test against the generated binding.
#
# Pulls JNA (the only runtime dep the generated Kotlin module needs)
# from Maven Central if it isn't already cached locally, then compiles
# the generated `moonproof.kt` together with our `SmokeTest.kt` and
# runs the entry point with `java`.
#
# Idempotent — JNA is downloaded once and reused.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/kotlin/src/main"
TEST_DIR="$REPO_ROOT/tests/bindings/kotlin"
WORK_DIR="$REPO_ROOT/target/kotlin-smoke"
mkdir -p "$WORK_DIR"

# JNA is the only runtime dependency the UniFFI Kotlin module uses. The
# cdylib is found the way the published JAR finds it: NativeLibraryLoader
# extracts it from the resources directory on the classpath.
JNA_VERSION="5.14.0"
JNA_JAR="$WORK_DIR/jna-${JNA_VERSION}.jar"
JNA_URL="https://repo1.maven.org/maven2/net/java/dev/jna/jna/${JNA_VERSION}/jna-${JNA_VERSION}.jar"

# Coroutines runtime so we can `runBlocking { ... }` around the async
# `signPayloads` call. Pulled from Maven Central, same caching pattern.
COROUTINES_VERSION="1.9.0"
COROUTINES_JAR="$WORK_DIR/kotlinx-coroutines-core-jvm-${COROUTINES_VERSION}.jar"
COROUTINES_URL="https://repo1.maven.org/maven2/org/jetbrains/kotlinx/kotlinx-coroutines-core-jvm/${COROUTINES_VERSION}/kotlinx-coroutines-core-jvm-${COROUTINES_VERSION}.jar"

if [[ ! -f "$JNA_JAR" ]]; then
  echo "==> Downloading JNA $JNA_VERSION"
  curl -fsSL -o "$JNA_JAR" "$JNA_URL"
fi
if [[ ! -f "$COROUTINES_JAR" ]]; then
  echo "==> Downloading kotlinx-coroutines $COROUTINES_VERSION"
  curl -fsSL -o "$COROUTINES_JAR" "$COROUTINES_URL"
fi

JAR="$WORK_DIR/smoke.jar"

echo "==> Compiling Kotlin smoke test"
mise -C "$REPO_ROOT" exec -- kotlinc \
  -classpath "$JNA_JAR:$COROUTINES_JAR" \
  -include-runtime \
  -d "$JAR" \
  "$BINDINGS/kotlin/uniffi/moonproof/moonproof.kt" \
  "$BINDINGS/kotlin/com/moonproof/runtimeffi/NativeLibraryLoader.kt" \
  "$BINDINGS/kotlin/io/moonproof/Moonproof.kt" \
  "$TEST_DIR/SmokeTest.kt"

echo "==> Running smoke test"
MOONPROOF_COUNTER_IR_FIXTURE="$REPO_ROOT/crates/runtime-ir/tests/fixtures/counter.cbor" \
  mise -C "$REPO_ROOT" exec -- java \
  -classpath "$JAR:$JNA_JAR:$COROUTINES_JAR:$BINDINGS/resources" \
  moonproof.tests.SmokeTestKt
