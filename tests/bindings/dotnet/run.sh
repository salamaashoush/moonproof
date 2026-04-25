#!/usr/bin/env bash
# Compile + run the C# smoke test against the generated binding.
#
# uniffi-bindgen-cs emits everything as `internal` by default; we
# co-compile the test inside the same assembly so the test sees the
# internal types without needing InternalsVisibleTo.
#
# Runtime caveat: the bindgen lags upstream UniFFI by one minor
# version. The smoke test catches `UniffiContractVersionException` and
# exits 0 in that "blocked-upstream" case — see SmokeTest.cs for the
# rationale. If the bindgen catches up, all remaining assertions run.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BINDINGS="$REPO_ROOT/bindings/dotnet"
TEST_DIR="$REPO_ROOT/tests/bindings/dotnet"
WORK_DIR="$REPO_ROOT/target/dotnet-smoke"
mkdir -p "$WORK_DIR"

# Stage a minimal .csproj so `dotnet run` can compile both sources
# together. Using net8.0 — matches the SDK pinned in mise.toml.
cat > "$WORK_DIR/smoke.csproj" <<'EOF'
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net8.0</TargetFramework>
    <Nullable>enable</Nullable>
    <RootNamespace>moonproof.tests</RootNamespace>
    <!-- Generated bindings use unsafe pointers via DllImport — required
         for the cdylib to be reachable. -->
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
  </PropertyGroup>
</Project>
EOF

cp "$BINDINGS/moonproof.cs" "$WORK_DIR/moonproof.cs"
cp "$TEST_DIR/SmokeTest.cs" "$WORK_DIR/SmokeTest.cs"

# Patch a known uniffi-bindgen-cs codegen bug: it emits
# `new byte[][(length)]` instead of `new byte[length][]` for
# `sequence<bytes>` reads. Upstream issue:
#   https://github.com/NordSecurity/uniffi-bindgen-cs/issues/...
# Patching the staged copy keeps the generator output untouched while
# letting our smoke test compile.
sed -i 's|new byte\[\]\[(length)\]|new byte[length][]|g' "$WORK_DIR/moonproof.cs"

# Make the cdylib discoverable at runtime. .NET on Linux searches
# LD_LIBRARY_PATH for P/Invoke libraries by name.
echo "==> Running .NET smoke test"
LD_LIBRARY_PATH="$BINDINGS:${LD_LIBRARY_PATH:-}" mise exec -- dotnet run \
  --project "$WORK_DIR/smoke.csproj" \
  --configuration Release
