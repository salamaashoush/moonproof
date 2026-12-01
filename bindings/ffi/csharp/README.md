# Moonproof (C# / .NET)

Native Rust Midnight SDK for .NET, bundling the idiomatic `Moonproof` async facade alongside the UniFFI native library for every supported platform.

## Install

```sh
dotnet add package Moonproof
```

Or in your `.csproj`:

```xml
<PackageReference Include="Moonproof" Version="X.Y.Z" />
```

## Quickstart

```csharp
using Moonproof;

using var chain = MoonproofSdk.Simulator();
using var counter = await chain.DeployArtifact(MoonproofSdk.Load("managed/counter"));

using var receipt = await counter.TxAsync("increment");
Console.WriteLine($"round = {await counter.ReadInt64Async("round")}");

// Scoped snapshots & atomic batches
await chain.WithSnapshotAsync(async () => {
    using var bob = counter.AsAccount("bob");
    await bob.CallAsync("increment");
});

// Declarative witnesses
var witnesses = new WitnessMap()
    .Bytes("ownerSecretKey", () => secretKeyBytes)
    .Uint("minAge", () => 21);
```

The NuGet package carries each platform's native cdylib under `runtimes/<rid>/native/` (`linux-x64`, `linux-arm64`, `osx-x64`, `osx-arm64`, `win-x64`), where the .NET runtime resolves `[LibraryImport("moonproof_ffi")]` automatically for the host RID.

## Bindgen

Upstream `uniffi-bindgen-cs` stops at UniFFI 0.29.4, too old for the 0.31 cdylib. `scripts/install-bindgens.sh` (run by `mise run setup-bindgens`) installs a fork carrying the 0.31 update.

## Local development

```sh
scripts/generate-ffi-packages.sh
```

```xml
<ProjectReference Include="/path/to/moonproof/bindings/ffi/csharp/Moonproof.csproj" />
```

A project reference does not get NuGet's RID resolution, so `Moonproof.csproj` copies the build host's cdylib next to the referencing assembly. `Moonproof.csproj` and `MoonproofSdk.cs` are tracked; `src/` and `runtimes/` are generated on build.
