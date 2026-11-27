#!/usr/bin/env bash
# Run the Kotlin contract test harness — loads
# tests/contract/scenarios.json and asserts every scenario behaves
# identically across bindings.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/kotlin/src/main"
TEST_DIR="$REPO_ROOT/tests/contract/kotlin"
WORK_DIR="$REPO_ROOT/target/kotlin-contract"
SHARED_WORK="$REPO_ROOT/target/kotlin-smoke"  # JNA + coroutines from smoke run

mkdir -p "$WORK_DIR"

# Reuse the JNA + kotlinx-coroutines jars the smoke runner downloaded.
JNA_JAR="$SHARED_WORK/jna-5.14.0.jar"
COROUTINES_JAR="$SHARED_WORK/kotlinx-coroutines-core-jvm-1.9.0.jar"

# Bootstrap JNA / coroutines if the smoke runner hasn't run yet.
if [[ ! -f "$JNA_JAR" || ! -f "$COROUTINES_JAR" ]]; then
  "$REPO_ROOT/tests/bindings/kotlin/run.sh" >/dev/null || true
fi

JSON_VERSION="20240303"
JSON_JAR="$WORK_DIR/json-${JSON_VERSION}.jar"
JSON_URL="https://repo1.maven.org/maven2/org/json/json/${JSON_VERSION}/json-${JSON_VERSION}.jar"
if [[ ! -f "$JSON_JAR" ]]; then
  echo "==> Downloading org.json $JSON_VERSION"
  curl -fsSL -o "$JSON_JAR" "$JSON_URL"
fi

JAR="$WORK_DIR/contract.jar"

# Codegen-emitted counter facade — exercised by the generated_counter_*
# scenarios so the emitter output itself is part of the contract suite.
FACADES="$REPO_ROOT/target/generated-facades/kotlin"
echo "==> Emitting counter facade"
(cd "$REPO_ROOT" && cargo run -q -p moonproof-codegen --example emit -- counter kotlin "$FACADES" >/dev/null)

echo "==> Compiling Kotlin contract harness"
mise -C "$REPO_ROOT" exec -- kotlinc \
  -classpath "$JNA_JAR:$COROUTINES_JAR:$JSON_JAR" \
  -include-runtime \
  -d "$JAR" \
  "$BINDINGS/kotlin/uniffi/moonproof/moonproof.kt" \
  "$BINDINGS/kotlin/io/moonproof/Moonproof.kt" \
  "$BINDINGS/kotlin/com/moonproof/runtimeffi/NativeLibraryLoader.kt" \
  "$FACADES/counter.kt" \
  "$TEST_DIR/ContractTest.kt"

echo "==> Running Kotlin contract harness"
mise -C "$REPO_ROOT" exec -- java \
  -classpath "$JAR:$JNA_JAR:$COROUTINES_JAR:$JSON_JAR:$BINDINGS/resources" \
  moonproof.contract.ContractTestKt \
  "$REPO_ROOT/tests/contract/scenarios.json"
