// Idiomatic C# / .NET facade (`namespace Moonproof`) layered on top of the
// generated UniFFI bindings (`uniffi.moonproof`).
//
// Gives .NET developers clean static entry points (`MoonproofSdk.Simulator()`,
// `MoonproofSdk.ConnectAsync()`, `MoonproofSdk.ChainFromEnvAsync()`, `MoonproofSdk.Load()`),
// `RuntimeValues` builders/extractors, scoped `BatchAsync` / `WithSnapshotAsync`,
// and `IAsyncEnumerable<T>` stream adapters without ever typing `MoonproofMethods`.

using System;
using System.Collections.Generic;
using System.Numerics;
using System.Runtime.CompilerServices;
using System.Threading;
using System.Threading.Tasks;
using uniffi.moonproof;

namespace Moonproof;

/// <summary>Primary entry points for the Moonproof .NET SDK.</summary>
public static class MoonproofSdk {
    /// <summary>NIGHT, the native unshielded token string (64 zero hex digits).</summary>
    public static string NightToken => MoonproofMethods.NightToken();

    /// <summary>Open a fresh in-process simulator resolved from the working directory or MOONPROOF_PROJECT_ROOT.</summary>
    public static Chain Simulator(string? projectRoot = null) =>
        projectRoot is null
            ? MoonproofMethods.Simulator()
            : MoonproofMethods.SimulatorAt(projectRoot);

    /// <summary>Connect asynchronously to a configured Midnight network.</summary>
    public static Task<Chain> ConnectAsync(
        string? network = null,
        string? wallet = null,
        string? projectRoot = null
    ) =>
        projectRoot is null
            ? MoonproofMethods.Connect(network, wallet)
            : MoonproofMethods.ConnectAt(projectRoot, network, wallet);

    /// <summary>Open the chain selected by MOONPROOF_CHAIN (simulator by default).</summary>
    public static Task<Chain> ChainFromEnvAsync() => MoonproofMethods.ChainFromEnv();

    /// <summary>Connect directly to a live Midnight network without requiring moonproof.toml.</summary>
    public static Task<Chain> ConnectEndpointAsync(
        string indexerUri,
        string nodeWsUrl,
        string networkId = "undeployed",
        string? proofServerUrl = null,
        string? walletMnemonic = null,
        string? walletSeedHex = null
    ) => MoonproofMethods.ConnectEndpoint(new NetworkEndpointConfig(
        indexerUri,
        nodeWsUrl,
        networkId,
        proofServerUrl,
        walletMnemonic,
        walletSeedHex
    ));

    /// <summary>Load a compiled contract artifact from `.compact`, `managed/&lt;name&gt;/`, or `runtime-ir.cbor`.</summary>
    public static Artifact Load(string path) => MoonproofMethods.LoadArtifact(path);

    /// <summary>Construct an Artifact directly from raw `runtime-ir.cbor` bytes and verifier keys.</summary>
    public static Artifact ArtifactFromBytes(
        string name,
        byte[] runtimeIr,
        Dictionary<string, byte[]>? verifierKeys = null
    ) => MoonproofMethods.ArtifactFromBytes(name, runtimeIr, verifierKeys ?? new Dictionary<string, byte[]>());

    /// <summary>Build an off-chain Compact `MerkleTreePath&lt;depth, Bytes&lt;32&gt;&gt;` proof.</summary>
    public static CompactMerklePathProof CompactMerklePath(
        byte depth,
        byte[][] leaves,
        uint leafIndex
    ) => MoonproofMethods.CompactMerkleTreePathBytes32(depth, leaves, leafIndex);

    /// <summary>Decode and structurally inspect a hex-encoded `ProvenTx`.</summary>
    public static TxInspection InspectProvenTx(string hex) => MoonproofMethods.InspectProvenTxHex(hex);

    /// <summary>Decode and structurally inspect a byte-encoded `ProvenTx`.</summary>
    public static TxInspection InspectProvenTx(byte[] bytes) => MoonproofMethods.InspectProvenTxBytes(bytes);
}

/// <summary>Compact off-chain cryptography and encoding helpers matching Compact builtins.</summary>
public static class CompactCrypto {
    public static byte[] Pad32(string label) => MoonproofMethods.CompactPad32(label);
    public static byte[] FieldBytes32(ulong value) => MoonproofMethods.CompactFieldBytes32(value);
    public static byte[] PersistentHash(byte[][] chunks) => MoonproofMethods.CompactPersistentHash(chunks);
    public static byte[] DegradeToTransient(byte[] bytes32) => MoonproofMethods.CompactDegradeToTransient(bytes32);
    public static byte[] TransientHash(byte[][] fields) => MoonproofMethods.CompactTransientHash(fields);
    public static byte[] LeafHash(byte[] leaf) => MoonproofMethods.CompactLeafHashBytes32(leaf);
    public static CompactMerklePathProof MerklePath(byte depth, byte[][] leaves, uint leafIndex) =>
        MoonproofMethods.CompactMerkleTreePathBytes32(depth, leaves, leafIndex);
    public static RuntimeValue OwnerEitherCoinPk(byte[] coinPublicKey) =>
        MoonproofMethods.CompactOwnerEitherCoinPk(coinPublicKey);
    public static RuntimeValue OwnerEitherContract(byte[] contractAddress) =>
        MoonproofMethods.CompactOwnerEitherContract(contractAddress);
}

/// <summary>Declarative closure-backed <see cref="Witnesses"/> implementation.</summary>
public sealed class WitnessMap : Witnesses {
    private readonly Dictionary<string, Func<RuntimeValue, RuntimeValue, WitnessInvocation>> _handlers = new();

    public WitnessMap On(string name, Func<RuntimeValue, RuntimeValue> handler) {
        _handlers[name] = (args, ps) => new WitnessInvocation(handler(args), ps);
        return this;
    }

    public WitnessMap WithPrivateState(string name, Func<RuntimeValue, RuntimeValue, WitnessInvocation> handler) {
        _handlers[name] = handler;
        return this;
    }

    public WitnessMap Bool(string name, Func<bool> provider) =>
        On(name, _ => RuntimeValues.Bool(provider()));

    public WitnessMap Bytes(string name, Func<byte[]> provider) =>
        On(name, _ => RuntimeValues.Bytes(provider()));

    public WitnessMap Str(string name, Func<string> provider) =>
        On(name, _ => RuntimeValues.Str(provider()));

    public WitnessMap Uint(string name, Func<ulong> provider) =>
        On(name, _ => RuntimeValues.Int(provider()));

    public WitnessMap BigInt(string name, Func<BigInteger> provider) =>
        On(name, _ => RuntimeValues.Int(provider()));

    public WitnessMap MerklePath(string name, Func<CompactMerklePathProof> provider) =>
        On(name, _ => provider().RuntimeValue);

    public WitnessInvocation Invoke(string witnessName, RuntimeValue args, RuntimeValue privateState) {
        if (!_handlers.TryGetValue(witnessName, out var handler)) {
            throw new ContractRuntimeException.Runtime($"unexpected witness `{witnessName}`");
        }
        return handler(args, privateState);
    }
}

/// <summary>Ergonomic constructors and typed extractors for <see cref="RuntimeValue"/>.</summary>
public static class RuntimeValues {
    public static RuntimeValue Null { get; } = new RuntimeValue.Null();
    public static RuntimeValue Bool(bool value) => new RuntimeValue.Bool(value);
    public static RuntimeValue Int(long value) => new RuntimeValue.Int(value.ToString());
    public static RuntimeValue Int(ulong value) => new RuntimeValue.Int(value.ToString());
    public static RuntimeValue Int(BigInteger value) => new RuntimeValue.Int(value.ToString());
    public static RuntimeValue Str(string value) => new RuntimeValue.Str(value);
    public static RuntimeValue Bytes(byte[] value) => new RuntimeValue.Bytes(value);
    public static RuntimeValue Array(params RuntimeValue[] items) => new RuntimeValue.Array(items);
    public static RuntimeValue Object(params (string Key, RuntimeValue Value)[] fields) {
        var entries = new RuntimeValueEntry[fields.Length];
        for (int i = 0; i < fields.Length; i++) {
            entries[i] = new RuntimeValueEntry(fields[i].Key, fields[i].Value);
        }
        return new RuntimeValue.Object(entries);
    }

    /// <summary>Convert a native .NET value into a <see cref="RuntimeValue"/>.</summary>
    public static RuntimeValue From(object? value) => value switch {
        null => Null,
        RuntimeValue rv => rv,
        bool b => Bool(b),
        byte n => Int((ulong)n),
        sbyte n => Int((long)n),
        short n => Int((long)n),
        ushort n => Int((ulong)n),
        int n => Int((long)n),
        uint n => Int((ulong)n),
        long n => Int(n),
        ulong n => Int(n),
        BigInteger n => Int(n),
        byte[] bytes => Bytes(bytes),
        string s => Str(s),
        IDictionary<string, object?> dict => Object(BuildEntries(dict)),
        IEnumerable<object?> seq => BuildArray(seq),
        _ => throw new ArgumentException($"Cannot convert {value.GetType().FullName} to RuntimeValue", nameof(value)),
    };

    private static (string Key, RuntimeValue Value)[] BuildEntries(IDictionary<string, object?> dict) {
        var list = new List<(string, RuntimeValue)>(dict.Count);
        foreach (var kv in dict) {
            list.Add((kv.Key, From(kv.Value)));
        }
        return list.ToArray();
    }

    private static RuntimeValue BuildArray(IEnumerable<object?> seq) {
        var list = new List<RuntimeValue>();
        foreach (var item in seq) {
            list.Add(From(item));
        }
        return new RuntimeValue.Array(list.ToArray());
    }

    public static long AsInt64(this RuntimeValue value) =>
        value is RuntimeValue.Int i
            ? long.Parse(i.Value)
            : throw new InvalidOperationException($"Expected RuntimeValue.Int, got {value.GetType().Name}");

    public static ulong AsUInt64(this RuntimeValue value) =>
        value is RuntimeValue.Int i
            ? ulong.Parse(i.Value)
            : throw new InvalidOperationException($"Expected RuntimeValue.Int, got {value.GetType().Name}");

    public static BigInteger AsBigInteger(this RuntimeValue value) =>
        value is RuntimeValue.Int i
            ? BigInteger.Parse(i.Value)
            : throw new InvalidOperationException($"Expected RuntimeValue.Int, got {value.GetType().Name}");

    public static string AsString(this RuntimeValue value) =>
        value is RuntimeValue.Str s
            ? s.Value
            : throw new InvalidOperationException($"Expected RuntimeValue.Str, got {value.GetType().Name}");

    public static bool AsBool(this RuntimeValue value) =>
        value is RuntimeValue.Bool b
            ? b.Value
            : throw new InvalidOperationException($"Expected RuntimeValue.Bool, got {value.GetType().Name}");

    public static byte[] AsBytes(this RuntimeValue value) =>
        value is RuntimeValue.Bytes b
            ? b.Value
            : throw new InvalidOperationException($"Expected RuntimeValue.Bytes, got {value.GetType().Name}");
}

/// <summary>Idiomatic async helpers for <see cref="Chain"/>, <see cref="Contract"/>, and streams.</summary>
public static class MoonproofExtensions {
    /// <summary>Execute <paramref name="body"/> inside an atomic batch; commits on success, aborts on exception.</summary>
    public static async Task<LandedTx?> BatchAsync(this Chain chain, Func<ulong, Task> body) {
        var batchId = await chain.BeginBatch();
        try {
            await body(batchId);
        } catch {
            await chain.AbortBatch(batchId);
            throw;
        }
        return await chain.CommitBatch(batchId);
    }

    /// <summary>Save a snapshot before <paramref name="body"/> and always revert afterwards.</summary>
    public static async Task WithSnapshotAsync(this Chain chain, Func<Task> body) {
        var snap = await chain.Snapshot();
        try {
            await body();
        } finally {
            await chain.Revert(snap);
        }
    }

    public static Task<RuntimeValue> CallAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => contract.Call(circuit, args);

    public static Task<Receipt> TxAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => contract.Tx(circuit, args);

    public static Task<byte[]> ProveAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => contract.Prove(circuit, args);

    public static Task<Receipt> CallInBatchAsync(
        this Contract contract,
        ulong batchId,
        string circuit,
        params RuntimeValue[] args
    ) => contract.CallInBatch(batchId, circuit, args);

    public static async Task<long> ReadInt64Async(this Contract contract, string field) =>
        (await contract.Read(field)).AsInt64();

    public static async Task<ulong> ReadUInt64Async(this Contract contract, string field) =>
        (await contract.Read(field)).AsUInt64();

    public static async Task<BigInteger> ReadBigIntegerAsync(this Contract contract, string field) =>
        (await contract.Read(field)).AsBigInteger();

    public static async Task<bool> ReadBoolAsync(this Contract contract, string field) =>
        (await contract.Read(field)).AsBool();

    public static async Task<string> ReadStringAsync(this Contract contract, string field) =>
        (await contract.Read(field)).AsString();

    public static async Task<byte[]> ReadBytesAsync(this Contract contract, string field) =>
        (await contract.Read(field)).AsBytes();

    public static async IAsyncEnumerable<BlockTickRaw> AsAsyncEnumerable(
        this BlockStream stream,
        [EnumeratorCancellation] CancellationToken ct = default
    ) {
        while (!ct.IsCancellationRequested) {
            var item = await stream.Next();
            if (item is null) yield break;
            yield return item;
        }
    }

    public static async IAsyncEnumerable<ContractActionTickRaw> AsAsyncEnumerable(
        this ContractActionStream stream,
        [EnumeratorCancellation] CancellationToken ct = default
    ) {
        while (!ct.IsCancellationRequested) {
            var item = await stream.Next();
            if (item is null) yield break;
            yield return item;
        }
    }

    public static async IAsyncEnumerable<SubmissionEvent> AsAsyncEnumerable(
        this SubmissionStream stream,
        [EnumeratorCancellation] CancellationToken ct = default
    ) {
        while (!ct.IsCancellationRequested) {
            var item = await stream.Next();
            if (item is null) yield break;
            yield return item;
        }
    }

    public static async Task<ConstructorResult> RunInitializeAsync(
        this IrExecutable executable,
        ConstructorContext ctx,
        RuntimeValue args
    ) {
        var record = new ConstructorContextRecord(
            InitialPrivateState: (RuntimeValue)ctx.InitialPrivateState,
            CoinPublicKeyBytes: ctx.CoinPublicKeyBytes,
            SigningKeyBytes: ctx.SigningKeyBytes
        );
        var res = await executable.Initialize(record, args);
        return new ConstructorResult(res.InitialContractStateBytes, res.InitialPrivateState);
    }

    public static async Task<CircuitResults> RunCircuitAsync(
        this IrExecutable executable,
        string circuitName,
        CircuitContext ctx,
        RuntimeValue args
    ) {
        var record = new CircuitCallContextRecord(
            ContractAddressBytes: ctx.ContractAddressBytes,
            PrivateState: (RuntimeValue)ctx.PrivateState,
            CoinPublicKeyBytes: ctx.CoinPublicKeyBytes,
            CurrentTimeSecs: ctx.CurrentTimeSecs,
            LedgerParametersBytes: ctx.LedgerParametersBytes
        );
        var res = await executable.ExecuteCircuit(circuitName, record, ctx.ContractStateBytes, args);
        var nextCtx = ctx with {
            ContractStateBytes = res.NextContractStateBytes,
            PrivateState = res.NextPrivateState
        };
        return new CircuitResults(res.Result, nextCtx, res.InputBytes, res.OutputBytes);
    }
}

public sealed record CircuitContext(
    byte[] ContractAddressBytes,
    byte[] ContractStateBytes,
    object PrivateState,
    byte[] CoinPublicKeyBytes,
    long CurrentTimeSecs,
    byte[]? LedgerParametersBytes = null);

public sealed record CircuitResults(
    object Result,
    CircuitContext Context,
    byte[] InputBytes,
    byte[] OutputBytes);

public sealed record ConstructorContext(
    object InitialPrivateState,
    byte[] CoinPublicKeyBytes,
    byte[]? SigningKeyBytes = null);

public sealed record ConstructorResult(
    byte[] InitialContractStateBytes,
    object InitialPrivateState);

/// <summary>Shared base class for codegen-emitted typed contract handles.</summary>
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
