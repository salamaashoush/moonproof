# Moonproof.RuntimeFfi (C# / .NET)

UniFFI bindings of [`moonproof-ffi`](../../../crates/ffi) for .NET.

```csharp
using uniffi.moonproof;
var executable = IrExecutable.FromCborSlice(cbor, witnesses);
```

## Install

```xml
<PackageReference Include="Moonproof.RuntimeFfi" Version="X.Y.Z" />
```

The NuGet package carries each platform's cdylib under
`runtimes/<rid>/native/` (`linux-x64`, `linux-arm64`, `osx-x64`,
`osx-arm64`, `win-x64`), where the runtime resolves
`[LibraryImport("moonproof_ffi")]` for the app's RID.

## Bindgen

Upstream `uniffi-bindgen-cs` stops at UniFFI 0.29.4, too old for the
0.31 cdylib. `scripts/install-bindgens.sh` (run by `mise run
setup-bindgens`) installs a fork that carries the 0.31 update.

## Local package

```sh
scripts/generate-ffi-packages.sh
```

```xml
<ProjectReference Include="/path/to/moonproof/bindings/ffi/csharp/MoonproofFfi.csproj" />
```

A project reference does not get NuGet's RID resolution, so the
project copies the build host's cdylib next to the referencing
assembly. `MoonproofFfi.csproj` is tracked; `src/` and `runtimes/` are
generated.
