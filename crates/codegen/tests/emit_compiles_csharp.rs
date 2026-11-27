//! Per-fixture C# emit gate. Drops the emitted `<Name>.cs` into a
//! scratch project alongside a stub `MoonproofFfi.cs` declaring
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

namespace uniffi.moonproof {

public interface Witnesses {}

// Variant names and field types are copied from the checked-in
// uniffi-bindgen-cs output at `bindings/ffi/csharp/src/moonproof.cs`.
// `Int` and `Object` are nested in the outer record, so they do not
// collide with the framework types of those names.
public record RuntimeValue {
    public record Null : RuntimeValue {}
    public record Bool(bool Value) : RuntimeValue {}
    public record Int(string Value) : RuntimeValue {}
    public record Bytes(byte[] Value) : RuntimeValue {}
    public record Str(string Value) : RuntimeValue {}
    public record Array(RuntimeValue[] Items) : RuntimeValue {}
    public record Object(RuntimeValueEntry[] Entries) : RuntimeValue {}
}

public record RuntimeValueEntry(string Key, RuntimeValue Value);

public record JubjubPoint(byte[] X, byte[] Y);
public record Secp256k1Point(byte[] X, byte[] Y, bool Identity);
public record Secp256r1Point(byte[] X, byte[] Y, bool Identity);
public record Curve25519Point(byte[] X, byte[] Y);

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
    // Decimal string, not a ulong — the ledger counter is u128 and the
    // FFI has no 128-bit type. Matches `read_counter_field` in
    // crates/ffi/src/contract_state.rs.
    public string ReadCounterField(uint index) => "0";
    public RuntimeValue ReadCellField(uint index) => new RuntimeValue.Null();
    public IReadOnlyList<MapEntry> ReadMapField(uint index) => System.Array.Empty<MapEntry>();
    public IReadOnlyList<RuntimeValue> ReadSetField(uint index) => System.Array.Empty<RuntimeValue>();
    public IReadOnlyList<RuntimeValue> ReadListField(uint index) => System.Array.Empty<RuntimeValue>();
    public MerkleTreeSnapshot ReadMerkleTreeField(uint index) => new MerkleTreeSnapshot(System.Array.Empty<byte>(), 0);
    public HistoricMerkleTreeSnapshot ReadHistoricMerkleTreeField(uint index)
        => new HistoricMerkleTreeSnapshot(new MerkleTreeSnapshot(System.Array.Empty<byte>(), 0), System.Array.Empty<MerkleTreeSnapshot>());
}

public sealed record DeployOptions(string Account, RuntimeValue Args, RuntimeValue PrivateState);
public sealed class Receipt {}

public sealed class Contract : IDisposable {
    public string Address() => "";
    public string Name() => "";
    public Contract AsAccount(string name) => this;
    public Task<RuntimeValue> Call(string circuit, RuntimeValue[] args) => Task.FromResult<RuntimeValue>(new RuntimeValue.Null());
    public Task<Receipt> Tx(string circuit, RuntimeValue[] args) => Task.FromResult(new Receipt());
    public Task<byte[]> Prove(string circuit, RuntimeValue[] args) => Task.FromResult(System.Array.Empty<byte>());
    public Task<RuntimeValue> MerklePath(string field, RuntimeValue leaf, ulong? index) => Task.FromResult<RuntimeValue>(new RuntimeValue.Null());
    public Task<RuntimeValue> Read(string field) => Task.FromResult<RuntimeValue>(new RuntimeValue.Null());
    public Task<RuntimeValue> State() => Task.FromResult<RuntimeValue>(new RuntimeValue.Null());
    public Task<RuntimeValue> PrivateState() => Task.FromResult<RuntimeValue>(new RuntimeValue.Null());
    public Task<byte[]> PublicState() => Task.FromResult(System.Array.Empty<byte>());
    public void Dispose() {}
}

public sealed class Chain {
    public Task<Contract> Deploy(string contract) => Task.FromResult(new Contract());
    public Task<Contract> DeployWith(string contract, DeployOptions options, Witnesses witnesses) => Task.FromResult(new Contract());
    public Task<Contract> Join(string contract, string address) => Task.FromResult(new Contract());
    public Task<Contract> JoinWith(string contract, string address, RuntimeValue privateState, Witnesses witnesses) => Task.FromResult(new Contract());
}
}

namespace Moonproof {
using System;
using System.Threading.Tasks;
using uniffi.moonproof;

public sealed record CircuitContext(
    byte[] ContractAddressBytes,
    byte[] ContractStateBytes,
    object PrivateState,
    byte[] CoinPublicKeyBytes,
    long CurrentTimeSecs,
    byte[] LedgerParametersBytes = null);
public sealed record CircuitResults(object Result, CircuitContext Context, byte[] InputBytes, byte[] OutputBytes);
public sealed record ConstructorContext(object InitialPrivateState, byte[] CoinPublicKeyBytes, byte[] SigningKeyBytes = null);
public sealed record ConstructorResult(byte[] InitialContractStateBytes, object InitialPrivateState);

public abstract class ContractHandleBase : IDisposable {
    public Contract Contract { get; }
    protected ContractHandleBase(Contract contract) { Contract = contract; }
    public string Address => Contract.Address();
    public string Name => Contract.Name();
    public Task<RuntimeValue> StateAsync() => Contract.State();
    public Task<RuntimeValue> PrivateStateAsync() => Contract.PrivateState();
    public Task<byte[]> PublicStateAsync() => Contract.PublicState();
    public void Dispose() => Contract.Dispose();
}

public static class MoonproofExtensions {
    public static Task<ConstructorResult> RunInitializeAsync(this IrExecutable exec, ConstructorContext ctx, RuntimeValue args)
        => Task.FromResult(new ConstructorResult(System.Array.Empty<byte>(), new RuntimeValue.Null()));
    public static Task<CircuitResults> RunCircuitAsync(this IrExecutable exec, string circuitName, CircuitContext ctx, RuntimeValue args)
        => Task.FromResult(new CircuitResults(new RuntimeValue.Null(), ctx, System.Array.Empty<byte>(), System.Array.Empty<byte>()));
}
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

#[test]
#[ignore = "shells out to dotnet; opt in with --ignored"]
fn curve_points_csharp_compiles() {
    check_one("curve_points");
}
