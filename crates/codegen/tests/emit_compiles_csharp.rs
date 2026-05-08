//! Per-fixture C# emit gate. Drops the emitted `<Name>.cs` into a
//! scratch project alongside a stub `MoonproofRuntimeFfi.cs` declaring
//! the surface, plus a minimal csproj. Runs `dotnet build`.
//!
//! Gated `#[ignore]`. Skips gracefully when `dotnet` is missing.

use std::path::PathBuf;
use std::process::Command;

use moonproof_codegen::{emit, Lang};
use moonproof_codegen_core::load_typed_contract_ir;

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p
}

fn fixture_dir(name: &str) -> PathBuf {
    let mut p = workspace_root();
    p.push("crates/test-fixtures/contracts");
    p.push(name);
    p
}

const CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
    <Nullable>disable</Nullable>
    <LangVersion>latest</LangVersion>
  </PropertyGroup>
</Project>
"#;

const STUBS: &str = r#"using System;
using System.Collections.Generic;
using System.Threading.Tasks;

namespace MoonproofRuntimeFfi;

public interface Witnesses {}

public abstract record RuntimeValue {
    public sealed record Null : RuntimeValue;
    public sealed record Bool(bool Value) : RuntimeValue;
    public sealed record IntValue(string Value) : RuntimeValue;
    public sealed record Bytes(byte[] Value) : RuntimeValue;
    public sealed record Str(string Value) : RuntimeValue;
    public sealed record Array(IReadOnlyList<RuntimeValue> Items) : RuntimeValue;
    public sealed record ObjectValue(IReadOnlyList<(string, RuntimeValue)> Entries) : RuntimeValue;
}

public sealed record MapEntry(RuntimeValue Key, RuntimeValue Value);
public sealed record MerkleTreeSnapshot(byte[] Root, uint Height);
public sealed record HistoricMerkleTreeSnapshot(MerkleTreeSnapshot Live, IReadOnlyList<MerkleTreeSnapshot> History);

public sealed class LedgerSchemasHandle {}

public sealed record ConstructorContextRecord(
    RuntimeValue InitialPrivateState,
    byte[] CoinPublicKeyBytes,
    byte[] SigningKeyBytes
);

public sealed record CircuitCallContextRecord(
    byte[] ContractAddressBytes,
    RuntimeValue PrivateState,
    byte[] CoinPublicKeyBytes,
    long CurrentTimeSecs,
    byte[] LedgerParametersBytes
);

public sealed record InitializeResultRecord(byte[] InitialContractStateBytes, RuntimeValue InitialPrivateState);
public sealed record ExecuteCircuitResultRecord(byte[] NextContractStateBytes, RuntimeValue NextPrivateState, RuntimeValue Result, byte[] InputBytes, byte[] OutputBytes);

public sealed class IrExecutable {
    public static IrExecutable FromCborSlice(byte[] cbor, Witnesses witnesses) => new IrExecutable();
    public LedgerSchemasHandle LedgerSchemas() => new LedgerSchemasHandle();
    public Task<InitializeResultRecord> Initialize(ConstructorContextRecord ctx, RuntimeValue args)
        => Task.FromResult(new InitializeResultRecord(System.Array.Empty<byte>(), new RuntimeValue.Null()));
    public Task<ExecuteCircuitResultRecord> ExecuteCircuit(string name, CircuitCallContextRecord ctx, byte[] state, RuntimeValue args)
        => Task.FromResult(new ExecuteCircuitResultRecord(System.Array.Empty<byte>(), new RuntimeValue.Null(), new RuntimeValue.Null(), System.Array.Empty<byte>(), System.Array.Empty<byte>()));
}

public sealed class ContractStateHandle {
    public static ContractStateHandle FromBytes(byte[] bytes) => new ContractStateHandle();
    public static ContractStateHandle FromBytesWithSchemas(byte[] bytes, LedgerSchemasHandle schemas) => new ContractStateHandle();
    public ulong ReadCounterField(uint index) => 0;
    public RuntimeValue ReadCellField(uint index) => new RuntimeValue.Null();
    public IReadOnlyList<MapEntry> ReadMapField(uint index) => System.Array.Empty<MapEntry>();
    public IReadOnlyList<RuntimeValue> ReadSetField(uint index) => System.Array.Empty<RuntimeValue>();
    public IReadOnlyList<RuntimeValue> ReadListField(uint index) => System.Array.Empty<RuntimeValue>();
    public MerkleTreeSnapshot ReadMerkleTreeField(uint index) => new MerkleTreeSnapshot(System.Array.Empty<byte>(), 0);
    public HistoricMerkleTreeSnapshot ReadHistoricMerkleTreeField(uint index)
        => new HistoricMerkleTreeSnapshot(new MerkleTreeSnapshot(System.Array.Empty<byte>(), 0), System.Array.Empty<MerkleTreeSnapshot>());
}
"#;

fn check_one(name: &str) {
    if Command::new("dotnet").arg("--version").output().is_err() {
        eprintln!("dotnet not on PATH; skipping");
        return;
    }

    let typed = load_typed_contract_ir(name, &fixture_dir(name)).unwrap();
    let out = emit(&typed, Lang::Csharp).unwrap();

    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    std::fs::write(root.join("emit_check.csproj"), CSPROJ).unwrap();
    std::fs::write(root.join("Stubs.cs"), STUBS).unwrap();
    std::fs::write(root.join(out.source_filename), out.source).unwrap();

    let status = Command::new("dotnet")
        .args(["build", "-nologo"])
        .current_dir(root)
        .status()
        .expect("dotnet build");
    assert!(
        status.success(),
        "emitted C# source for `{name}` failed `dotnet build` (scratch dir: {})",
        root.display()
    );
}

#[test]
#[ignore = "shells out to dotnet; opt in with --ignored"]
fn counter_csharp_compiles() {
    check_one("counter");
}

#[test]
#[ignore = "shells out to dotnet; opt in with --ignored"]
fn registry_csharp_compiles() {
    check_one("registry");
}

#[test]
#[ignore = "shells out to dotnet; opt in with --ignored"]
fn mint_csharp_compiles() {
    check_one("mint");
}

#[test]
#[ignore = "shells out to dotnet; opt in with --ignored"]
fn vault_csharp_compiles() {
    check_one("vault");
}
