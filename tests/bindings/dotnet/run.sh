#!/usr/bin/env bash
# Compile + run the C# smoke test against the generated binding.
#
# uniffi-bindgen-cs emits everything as `internal` by default; we
# co-compile the test inside the same assembly so the test sees the
# internal types without needing InternalsVisibleTo.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/ffi/csharp"
TEST_DIR="$REPO_ROOT/tests/bindings/dotnet"
WORK_DIR="$REPO_ROOT/target/dotnet-smoke"
mkdir -p "$WORK_DIR"

# Stage a minimal .csproj so `dotnet run` can compile both sources
# together. Using net8.0 — matches the SDK pinned in mise.toml.
#
# The host's cdylib is copied next to the built assembly, the first
# place the runtime probes for [LibraryImport("moonproof_ffi")]. A
# loader path variable would not do: macOS strips DYLD_* from processes
# started through protected binaries.
cat > "$WORK_DIR/smoke.csproj" <<EOF
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net8.0</TargetFramework>
    <RollForward>Major</RollForward>
    <Nullable>enable</Nullable>
    <RootNamespace>moonproof.tests</RootNamespace>
    <!-- Generated bindings use unsafe pointers via DllImport — required
         for the cdylib to be reachable. -->
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
  </PropertyGroup>
  <ItemGroup>
    <None Include="$BINDINGS/runtimes/\$(NETCoreSdkRuntimeIdentifier)/native/*" CopyToOutputDirectory="PreserveNewest" Link="%(Filename)%(Extension)" />
  </ItemGroup>
</Project>
EOF

cp "$BINDINGS/src/moonproof.cs" "$WORK_DIR/moonproof.cs"
cp "$BINDINGS/MoonproofSdk.cs" "$WORK_DIR/MoonproofSdk.cs"
cp "$TEST_DIR/SmokeTest.cs" "$WORK_DIR/SmokeTest.cs"

echo "==> Building .NET smoke test"
if ! mise -C "$REPO_ROOT" exec -- dotnet build \
  "$WORK_DIR/smoke.csproj" \
  --configuration Release > "$WORK_DIR/build.log" 2>&1; then
  echo "FAIL: generated moonproof.cs does not compile with uniffi-bindgen-cs $(uniffi-bindgen-cs --version 2>/dev/null | awk '{print $2}')"
  grep -m10 "error CS" "$WORK_DIR/build.log" || true
  exit 1
fi

echo "==> Running .NET smoke test"
MOONPROOF_COUNTER_IR_FIXTURE="$REPO_ROOT/crates/runtime-ir/tests/fixtures/counter.cbor" \
  mise -C "$REPO_ROOT" exec -- dotnet run \
  --project "$WORK_DIR/smoke.csproj" \
  --configuration Release
