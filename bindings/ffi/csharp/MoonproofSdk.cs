// Idiomatic C# / .NET facade (`namespace Moonproof`) layered on top of the
// generated UniFFI bindings (`uniffi.moonproof`).
//
// Gives .NET developers clean static entry points (`MoonproofSdk.Simulator()`,
// `MoonproofSdk.ConnectAsync()`, `MoonproofSdk.ChainFromEnvAsync()`, `MoonproofSdk.Load()`),
// `RuntimeValues` builders/extractors, scoped `BatchAsync` / `WithSnapshotAsync`,
// and `IAsyncEnumerable<T>` stream adapters without ever typing `MoonproofMethods`.

using System;
using System.Collections;
using System.Collections.Concurrent;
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
        ReadOnlyMemory<byte> mem => Bytes(mem.ToArray()),
        string s => Str(s),
        IDictionary<string, RuntimeValue> rvDict => Object(BuildRuntimeEntries(rvDict)),
        IReadOnlyDictionary<string, RuntimeValue> roRvDict => Object(BuildRuntimeEntries(roRvDict)),
        IDictionary<string, object?> dict => Object(BuildEntries(dict)),
        IReadOnlyDictionary<string, object?> roDict => Object(BuildEntries(roDict)),
        IEnumerable<RuntimeValue> rvSeq => BuildRuntimeArray(rvSeq),
        IEnumerable<object?> seq => BuildArray(seq),
        IEnumerable nonGenericSeq => BuildNonGenericArray(nonGenericSeq),
        _ => throw new ArgumentException($"Cannot convert {value.GetType().FullName} to RuntimeValue", nameof(value)),
    };

    private static (string Key, RuntimeValue Value)[] BuildRuntimeEntries(IEnumerable<KeyValuePair<string, RuntimeValue>> dict) {
        var list = new List<(string, RuntimeValue)>();
        foreach (var kv in dict) {
            list.Add((kv.Key, kv.Value));
        }
        return list.ToArray();
    }

    private static (string Key, RuntimeValue Value)[] BuildEntries(IEnumerable<KeyValuePair<string, object?>> dict) {
        var list = new List<(string, RuntimeValue)>();
        foreach (var kv in dict) {
            list.Add((kv.Key, From(kv.Value)));
        }
        return list.ToArray();
    }

    private static RuntimeValue BuildRuntimeArray(IEnumerable<RuntimeValue> seq) {
        var list = new List<RuntimeValue>();
        foreach (var item in seq) {
            list.Add(item);
        }
        return new RuntimeValue.Array(list.ToArray());
    }

    private static RuntimeValue BuildArray(IEnumerable<object?> seq) {
        var list = new List<RuntimeValue>();
        foreach (var item in seq) {
            list.Add(From(item));
        }
        return new RuntimeValue.Array(list.ToArray());
    }

    private static RuntimeValue BuildNonGenericArray(IEnumerable seq) {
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

/// <summary>
/// Dispatches heavy Rust FFI circuit calls (such as live ZKIR v3.2 verification and
/// proof generation) onto an 8 MB stack thread on macOS, where .NET ThreadPool worker
/// threads default to a 512 KB pthread stack.
/// </summary>
internal static class NativeStackGuard {
    private sealed class WorkerSyncContext : SynchronizationContext {
        private readonly BlockingCollection<Action> _queue;
        public WorkerSyncContext(BlockingCollection<Action> queue) => _queue = queue;
        public override void Post(SendOrPostCallback d, object? state) => _queue.Add(() => d(state));
        public override SynchronizationContext CreateCopy() => this;
    }

    private static readonly Lazy<BlockingCollection<Action>> s_queue =
        new(StartWorker, LazyThreadSafetyMode.ExecutionAndPublication);

    private static BlockingCollection<Action> StartWorker() {
        var queue = new BlockingCollection<Action>();
        var thread = new Thread(() => {
            SynchronizationContext.SetSynchronizationContext(new WorkerSyncContext(queue));
            foreach (var work in queue.GetConsumingEnumerable()) {
                work();
            }
        }, maxStackSize: 8 * 1024 * 1024) {
            IsBackground = true,
            Name = "Moonproof.NativeStackWorker",
        };
        thread.Start();
        return queue;
    }

    internal static Task<T> RunAsync<T>(Func<Task<T>> operation) {
        if (!OperatingSystem.IsMacOS()) {
            return operation();
        }
        var tcs = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        s_queue.Value.Add(() => {
            try {
                var task = operation();
                if (task.IsCompleted) {
                    Complete(tcs, task);
                } else {
                    task.ContinueWith(
                        static (t, state) => Complete((TaskCompletionSource<T>)state!, t),
                        tcs,
                        CancellationToken.None,
                        TaskContinuationOptions.ExecuteSynchronously,
                        TaskScheduler.Default
                    );
                }
            } catch (Exception ex) {
                tcs.TrySetException(ex);
            }
        });
        return tcs.Task;
    }

    private static void Complete<T>(TaskCompletionSource<T> tcs, Task<T> completed) {
        if (completed.IsFaulted) {
            tcs.TrySetException(completed.Exception!.InnerExceptions);
        } else if (completed.IsCanceled) {
            tcs.TrySetCanceled();
        } else {
            tcs.TrySetResult(completed.Result);
        }
    }
}

/// <summary>
/// <see cref="IAsyncDisposable"/> scope that saves a chain snapshot on entry and
/// automatically reverts to it when disposed (<c>await using (await chain.BeginSnapshotAsync())</c>).
/// </summary>
public sealed class SnapshotScope : IAsyncDisposable {
    private readonly Chain _chain;
    private int _disposed;

    /// <summary>Opaque snapshot identifier captured when the scope began.</summary>
    public ulong SnapshotId { get; }

    internal SnapshotScope(Chain chain, ulong snapshotId) {
        _chain = chain;
        SnapshotId = snapshotId;
    }

    /// <summary>Revert the chain back to <see cref="SnapshotId"/>.</summary>
    public async ValueTask DisposeAsync() {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        await _chain.Revert(SnapshotId);
    }
}

/// <summary>
/// <see cref="IAsyncDisposable"/> scope that activates a persistent caller prank on entry and
/// clears it via <c>StopPrank</c> when disposed (<c>await using (await chain.ScopedPrankAsync(account))</c>).
/// </summary>
public sealed class PrankScope : IAsyncDisposable {
    private readonly Chain _chain;
    private int _disposed;

    internal PrankScope(Chain chain) {
        _chain = chain;
    }

    /// <summary>Stop the active caller prank.</summary>
    public async ValueTask DisposeAsync() {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        await _chain.StopPrank();
    }
}

/// <summary>
/// <see cref="IAsyncDisposable"/> scope that snapshots dynamic witness state on entry,
/// applies temporary witness overrides, and restores the witness snapshot when disposed
/// (<c>await using (await contract.ScopedWitnessAsync(...))</c>).
/// </summary>
public sealed class WitnessScope : IAsyncDisposable {
    private readonly Contract _contract;
    private int _disposed;

    /// <summary>Opaque witness snapshot identifier captured when the scope began.</summary>
    public ulong SnapshotId { get; }

    internal WitnessScope(Contract contract, ulong snapshotId) {
        _contract = contract;
        SnapshotId = snapshotId;
    }

    /// <summary>Restore dynamic witness overrides, sequence cursors, and call log.</summary>
    public async ValueTask DisposeAsync() {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        await _contract.RevertWitnesses(SnapshotId);
    }
}

/// <summary>
/// Fluent builder for stateful invariant fuzzing campaigns with delta-debugging shrinking,
/// driven by <see cref="InvariantSession"/>.
/// </summary>
public sealed class InvariantSuite {
    private sealed record ActionEntry(string Name, uint Weight, Func<ulong, Task<string>> Handler);
    private sealed record InvariantEntry(string Name, Func<Task<string?>> Check);

    private readonly Chain _chain;
    private readonly List<ActionEntry> _actions = new();
    private readonly List<InvariantEntry> _invariants = new();

    internal InvariantSuite(Chain chain) {
        _chain = chain ?? throw new ArgumentNullException(nameof(chain));
    }

    /// <summary>Register a weighted async action; throwing an exception is treated as an expected revert.</summary>
    public InvariantSuite Action(string name, uint weight, Func<ulong, Task> action) {
        ArgumentNullException.ThrowIfNull(action);
        return Action(name, weight, async seed => {
            await action(seed);
            return string.Empty;
        });
    }

    /// <summary>Register a weighted async action returning a human-readable detail string for counterexample reports.</summary>
    public InvariantSuite Action(string name, uint weight, Func<ulong, Task<string>> action) {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (weight == 0) {
            throw new ArgumentOutOfRangeException(nameof(weight), "Action weight must be greater than zero.");
        }
        ArgumentNullException.ThrowIfNull(action);
        _actions.Add(new ActionEntry(name, weight, action));
        return this;
    }

    /// <summary>Register an async action with default weight <c>1</c>.</summary>
    public InvariantSuite Action(string name, Func<ulong, Task> action) =>
        Action(name, 1, action);

    /// <summary>Register an async action returning detail text with default weight <c>1</c>.</summary>
    public InvariantSuite Action(string name, Func<ulong, Task<string>> action) =>
        Action(name, 1, action);

    /// <summary>Register a seedless weighted async action.</summary>
    public InvariantSuite Action(string name, uint weight, Func<Task> action) {
        ArgumentNullException.ThrowIfNull(action);
        return Action(name, weight, async _ => {
            await action();
            return string.Empty;
        });
    }

    /// <summary>Register a seedless async action with default weight <c>1</c>.</summary>
    public InvariantSuite Action(string name, Func<Task> action) =>
        Action(name, 1, action);

    /// <summary>Register an async invariant assertion; throwing an exception records a violation.</summary>
    public InvariantSuite Invariant(string name, Func<Task> check) {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(check);
        _invariants.Add(new InvariantEntry(name, async () => {
            await check();
            return null;
        }));
        return this;
    }

    /// <summary>Register an async boolean invariant predicate; returning <c>false</c> records a violation.</summary>
    public InvariantSuite Invariant(string name, Func<Task<bool>> predicate) {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(predicate);
        _invariants.Add(new InvariantEntry(name, async () => {
            var ok = await predicate();
            return ok ? null : $"invariant `{name}` returned false";
        }));
        return this;
    }

    /// <summary>Register an async invariant returning <c>null</c> on pass or a violation detail string on failure.</summary>
    public InvariantSuite Invariant(string name, Func<Task<string?>> check) {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(check);
        _invariants.Add(new InvariantEntry(name, check));
        return this;
    }

    /// <summary>Execute the stateful invariant fuzzing campaign and return the final report.</summary>
    public Task<InvariantReportDto> RunAsync(
        uint runs = 64,
        uint depth = 16,
        ulong seed = 0x5EED_C0DE,
        uint maxShrinkSteps = 128,
        CancellationToken cancellationToken = default
    ) => RunAsync(new InvariantConfigRecord(runs, depth, seed, maxShrinkSteps), cancellationToken);

    /// <summary>Execute the stateful invariant fuzzing campaign with an explicit <see cref="InvariantConfigRecord"/>.</summary>
    public async Task<InvariantReportDto> RunAsync(
        InvariantConfigRecord config,
        CancellationToken cancellationToken = default
    ) {
        ArgumentNullException.ThrowIfNull(config);
        if (_actions.Count == 0) {
            throw new InvalidOperationException("At least one action must be registered before running an invariant suite.");
        }
        if (_invariants.Count == 0) {
            throw new InvalidOperationException("At least one invariant must be registered before running an invariant suite.");
        }

        var specs = new InvariantActionSpec[_actions.Count];
        for (int i = 0; i < _actions.Count; i++) {
            specs[i] = new InvariantActionSpec(_actions[i].Name, _actions[i].Weight);
        }

        var invariantNames = new string[_invariants.Count];
        for (int i = 0; i < _invariants.Count; i++) {
            invariantNames[i] = _invariants[i].Name;
        }

        using var session = _chain.BeginInvariants(specs, invariantNames, config);
        while (true) {
            cancellationToken.ThrowIfCancellationRequested();
            var step = await session.NextStep();
            switch (step) {
                case InvariantStep.RunAction run: {
                    var action = _actions[(int)run.ActionIndex];
                    try {
                        var detail = await action.Handler(run.StepSeed);
                        await session.SubmitAction(true, detail ?? string.Empty);
                    } catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested) {
                        throw;
                    } catch (Exception ex) {
                        await session.SubmitAction(false, ex.Message);
                    }
                    break;
                }
                case InvariantStep.CheckInvariant check: {
                    var inv = _invariants[(int)check.InvariantIndex];
                    try {
                        var violation = await inv.Check();
                        await session.SubmitInvariant(violation);
                    } catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested) {
                        throw;
                    } catch (Exception ex) {
                        await session.SubmitInvariant(ex.Message);
                    }
                    break;
                }
                case InvariantStep.Finished finished:
                    return finished.Report;
                default:
                    throw new InvalidOperationException($"Unexpected InvariantStep variant: {step.GetType().Name}");
            }
        }
    }
}

/// <summary>Idiomatic async and Foundry helpers for <see cref="Artifact"/>, <see cref="Chain"/>, <see cref="Contract"/>, and streams.</summary>
public static class MoonproofExtensions {
    // ---------------------------------------------------------------------
    // Artifact Foundry helpers
    // ---------------------------------------------------------------------

    /// <summary>Alias for <see cref="Artifact.StaticAudit"/> running the static <c>MP001</c>–<c>MP005</c> privacy auditor.</summary>
    public static StaticAuditReportRecord Audit(this Artifact artifact) => artifact.StaticAudit();

    // ---------------------------------------------------------------------
    // Chain batching, snapshot scopes, cheatcodes, diffs, profiler & fuzzing
    // ---------------------------------------------------------------------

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

    /// <summary>
    /// Capture a chain snapshot and return an <see cref="IAsyncDisposable"/> scope that
    /// automatically reverts on disposal (<c>await using (await chain.BeginSnapshotAsync())</c>).
    /// </summary>
    public static async Task<SnapshotScope> BeginSnapshotAsync(this Chain chain) {
        var snap = await chain.Snapshot();
        return new SnapshotScope(chain, snap);
    }

    /// <summary>Save a snapshot before <paramref name="body"/> and always revert afterwards.</summary>
    public static async Task WithSnapshotAsync(this Chain chain, Func<Task> body) {
        await using (await chain.BeginSnapshotAsync()) {
            await body();
        }
    }

    /// <summary>Save a snapshot before <paramref name="body"/>, always revert afterwards, and return its result.</summary>
    public static async Task<T> WithSnapshotAsync<T>(this Chain chain, Func<Task<T>> body) {
        await using (await chain.BeginSnapshotAsync()) {
            return await body();
        }
    }

    /// <summary>Set the chain's block timestamp to <paramref name="timestampSecs"/> seconds since the Unix epoch.</summary>
    public static Task WarpAsync(this Chain chain, ulong timestampSecs) => chain.Warp(timestampSecs);

    /// <summary>Set <paramref name="holder"/>'s exact balance of <paramref name="token"/> (NIGHT when null) to <paramref name="amount"/>.</summary>
    public static Task DealAsync(this Chain chain, HolderRef holder, string amount, string? token = null) =>
        chain.Deal(holder, amount, token);

    /// <summary>Set <paramref name="holder"/>'s exact balance of <paramref name="token"/> (NIGHT when null) to <paramref name="amount"/>.</summary>
    public static Task DealAsync(this Chain chain, HolderRef holder, ulong amount, string? token = null) =>
        chain.Deal(holder, amount.ToString(), token);

    /// <summary>Set <paramref name="holder"/>'s exact balance of <paramref name="token"/> (NIGHT when null) to <paramref name="amount"/>.</summary>
    public static Task DealAsync(this Chain chain, HolderRef holder, BigInteger amount, string? token = null) =>
        chain.Deal(holder, amount.ToString(), token);

    /// <summary>Set named account <paramref name="accountName"/>'s exact balance of <paramref name="token"/> (NIGHT when null).</summary>
    public static Task DealAsync(this Chain chain, string accountName, string amount, string? token = null) =>
        chain.Deal(chain.HolderForAccount(accountName), amount, token);

    /// <summary>Set named account <paramref name="accountName"/>'s exact balance of <paramref name="token"/> (NIGHT when null).</summary>
    public static Task DealAsync(this Chain chain, string accountName, ulong amount, string? token = null) =>
        chain.Deal(chain.HolderForAccount(accountName), amount.ToString(), token);

    /// <summary>Set named account <paramref name="accountName"/>'s exact balance of <paramref name="token"/> (NIGHT when null).</summary>
    public static Task DealAsync(this Chain chain, string accountName, BigInteger amount, string? token = null) =>
        chain.Deal(chain.HolderForAccount(accountName), amount.ToString(), token);

    /// <summary>Override the caller account for the next call only.</summary>
    public static Task PrankAsync(this Chain chain, Account account) => chain.Prank(account);

    /// <summary>Override the caller account for the next call only by account name.</summary>
    public static Task PrankAsync(this Chain chain, string accountName) => chain.Prank(chain.Account(accountName));

    /// <summary>Override the caller account for all subsequent calls until <see cref="StopPrankAsync"/>.</summary>
    public static Task StartPrankAsync(this Chain chain, Account account) => chain.StartPrank(account);

    /// <summary>Override the caller account for all subsequent calls by account name until <see cref="StopPrankAsync"/>.</summary>
    public static Task StartPrankAsync(this Chain chain, string accountName) => chain.StartPrank(chain.Account(accountName));

    /// <summary>Clear any active one-shot or persistent caller prank.</summary>
    public static Task StopPrankAsync(this Chain chain) => chain.StopPrank();

    /// <summary>
    /// Start a persistent caller prank for <paramref name="account"/> and return an
    /// <see cref="IAsyncDisposable"/> scope that calls <c>StopPrank</c> on disposal.
    /// </summary>
    public static async Task<PrankScope> ScopedPrankAsync(this Chain chain, Account account) {
        await chain.StartPrank(account);
        return new PrankScope(chain);
    }

    /// <summary>
    /// Start a persistent caller prank for named account <paramref name="accountName"/> and return an
    /// <see cref="IAsyncDisposable"/> scope that calls <c>StopPrank</c> on disposal.
    /// </summary>
    public static Task<PrankScope> ScopedPrankAsync(this Chain chain, string accountName) =>
        chain.ScopedPrankAsync(chain.Account(accountName));

    /// <summary>Run <paramref name="body"/> under a persistent caller prank for <paramref name="account"/> and always stop afterwards.</summary>
    public static async Task WithPrankAsync(this Chain chain, Account account, Func<Task> body) {
        await using (await chain.ScopedPrankAsync(account)) {
            await body();
        }
    }

    /// <summary>Run <paramref name="body"/> under a persistent caller prank for <paramref name="account"/> and return its result.</summary>
    public static async Task<T> WithPrankAsync<T>(this Chain chain, Account account, Func<Task<T>> body) {
        await using (await chain.ScopedPrankAsync(account)) {
            return await body();
        }
    }

    /// <summary>Run <paramref name="body"/> under a persistent caller prank for named account <paramref name="accountName"/>.</summary>
    public static Task WithPrankAsync(this Chain chain, string accountName, Func<Task> body) =>
        chain.WithPrankAsync(chain.Account(accountName), body);

    /// <summary>Run <paramref name="body"/> under a persistent caller prank for named account <paramref name="accountName"/> and return its result.</summary>
    public static Task<T> WithPrankAsync<T>(this Chain chain, string accountName, Func<Task<T>> body) =>
        chain.WithPrankAsync(chain.Account(accountName), body);

    /// <summary>Compute structured per-contract ledger state diffs since <paramref name="snapshotId"/>.</summary>
    public static Task<ContractStateDiffRecord[]> DiffSinceAsync(this Chain chain, ulong snapshotId) =>
        chain.DiffSince(snapshotId);

    /// <summary>Aggregated 5D circuit execution profile rows across all recorded calls.</summary>
    public static Task<CircuitProfileRecord[]> ProfilerSummaryAsync(this Chain chain) =>
        chain.ProfilerSummary();

    /// <summary>Render the 5D circuit execution profile as a Markdown/ASCII table.</summary>
    public static Task<string> ProfilerTableAsync(this Chain chain) =>
        chain.ProfilerTable();

    /// <summary>Render the 5D circuit execution profile as JSON.</summary>
    public static Task<string> ProfilerJsonAsync(this Chain chain) =>
        chain.ProfilerJson();

    /// <summary>Clear all recorded profiler samples.</summary>
    public static Task ResetProfilerAsync(this Chain chain) =>
        chain.ResetProfiler();

    /// <summary>Inspect every declared ledger field across every deployed contract on this chain.</summary>
    public static Task<LedgerContractSnapshotRecord[]> InspectAllLedgersAsync(this Chain chain) =>
        chain.InspectAllLedgers();

    /// <summary>Start building a stateful invariant fuzzing campaign over this chain.</summary>
    public static InvariantSuite Invariants(this Chain chain) => new InvariantSuite(chain);

    /// <summary>Throw <see cref="InvalidOperationException"/> with the formatted counterexample if the report failed.</summary>
    public static InvariantReportDto EnsurePassed(this InvariantReportDto report) {
        if (!report.Passed) {
            throw new InvalidOperationException(report.Pretty);
        }
        return report;
    }

    // ---------------------------------------------------------------------
    // Contract calls, witnesses, state diffs, and static privacy audits
    // ---------------------------------------------------------------------

    public static Task<RuntimeValue> CallAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.Call(circuit, args));

    public static Task<Receipt> TxAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.Tx(circuit, args));

    /// <summary>Call <paramref name="circuit"/> and return both its <see cref="Receipt"/> and structured per-contract state diffs.</summary>
    public static Task<CallWithDiffResult> CallWithDiffAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.CallWithDiff(circuit, args));

    /// <summary>Alias for <see cref="CallWithDiffAsync"/> returning both <see cref="Receipt"/> and structured state diffs.</summary>
    public static Task<CallWithDiffResult> TxWithDiffAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.CallWithDiff(circuit, args));

    public static Task<byte[]> ProveAsync(
        this Contract contract,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.Prove(circuit, args));

    public static Task<Receipt> CallInBatchAsync(
        this Contract contract,
        ulong batchId,
        string circuit,
        params RuntimeValue[] args
    ) => NativeStackGuard.RunAsync(() => contract.CallInBatch(batchId, circuit, args));

    /// <summary>Configure a dynamic constant witness override returning <paramref name="value"/> while preserving private state.</summary>
    public static Task SetWitnessAsync(this Contract contract, string name, object? value) =>
        contract.SetWitness(name, RuntimeValues.From(value));

    /// <summary>Configure a dynamic constant witness override returning <paramref name="value"/> and rotating private state.</summary>
    public static Task SetWitnessWithStateAsync(
        this Contract contract,
        string name,
        object? value,
        object? nextPrivateState
    ) => contract.SetWitnessWithState(name, RuntimeValues.From(value), RuntimeValues.From(nextPrivateState));

    /// <summary>Configure a scripted witness sequence yielding <paramref name="values"/> in order.</summary>
    public static Task SetWitnessSequenceAsync(this Contract contract, string name, RuntimeValue[] values) =>
        contract.SetWitnessSequence(name, values);

    /// <summary>Configure a scripted witness sequence from native .NET values yielding them in order.</summary>
    public static Task SetWitnessSequenceAsync(this Contract contract, string name, params object?[] values) {
        var converted = new RuntimeValue[values.Length];
        for (int i = 0; i < values.Length; i++) {
            converted[i] = RuntimeValues.From(values[i]);
        }
        return contract.SetWitnessSequence(name, converted);
    }

    /// <summary>Remove any dynamic witness override for <paramref name="name"/>.</summary>
    public static Task RemoveWitnessAsync(this Contract contract, string name) =>
        contract.RemoveWitness(name);

    /// <summary>Remove all dynamic witness overrides on this contract handle.</summary>
    public static Task ClearWitnessesAsync(this Contract contract) =>
        contract.ClearWitnesses();

    /// <summary>Return all recorded witness invocations on this contract handle in call order.</summary>
    public static Task<WitnessCallRecord[]> WitnessCallsAsync(this Contract contract) =>
        contract.WitnessCalls();

    /// <summary>Clear the recorded witness invocation log on this contract handle.</summary>
    public static Task ClearWitnessLogAsync(this Contract contract) =>
        contract.ClearWitnessLog();

    /// <summary>Snapshot dynamic witness overrides, sequence cursors, and call log on this contract handle.</summary>
    public static Task<ulong> SnapshotWitnessesAsync(this Contract contract) =>
        contract.SnapshotWitnesses();

    /// <summary>Restore dynamic witness overrides, sequence cursors, and call log from <paramref name="snapshotId"/>.</summary>
    public static Task RevertWitnessesAsync(this Contract contract, ulong snapshotId) =>
        contract.RevertWitnesses(snapshotId);

    /// <summary>
    /// Snapshot witnesses, apply <paramref name="overrides"/>, and return an <see cref="IAsyncDisposable"/>
    /// scope that restores the previous witness state on disposal.
    /// </summary>
    public static async Task<WitnessScope> ScopedWitnessAsync(
        this Contract contract,
        IDictionary<string, object?> overrides
    ) {
        ArgumentNullException.ThrowIfNull(overrides);
        var snap = await contract.SnapshotWitnesses();
        try {
            foreach (var kv in overrides) {
                await contract.SetWitness(kv.Key, RuntimeValues.From(kv.Value));
            }
        } catch {
            await contract.RevertWitnesses(snap);
            throw;
        }
        return new WitnessScope(contract, snap);
    }

    /// <summary>
    /// Snapshot witnesses, apply typed <see cref="RuntimeValue"/> <paramref name="overrides"/>, and return
    /// an <see cref="IAsyncDisposable"/> scope that restores the previous witness state on disposal.
    /// </summary>
    public static async Task<WitnessScope> ScopedWitnessAsync(
        this Contract contract,
        IDictionary<string, RuntimeValue> overrides
    ) {
        ArgumentNullException.ThrowIfNull(overrides);
        var snap = await contract.SnapshotWitnesses();
        try {
            foreach (var kv in overrides) {
                await contract.SetWitness(kv.Key, kv.Value);
            }
        } catch {
            await contract.RevertWitnesses(snap);
            throw;
        }
        return new WitnessScope(contract, snap);
    }

    /// <summary>
    /// Snapshot witnesses, override a single witness <paramref name="name"/> with <paramref name="value"/>,
    /// and return an <see cref="IAsyncDisposable"/> scope that restores the previous witness state on disposal.
    /// </summary>
    public static async Task<WitnessScope> ScopedWitnessAsync(
        this Contract contract,
        string name,
        object? value
    ) {
        var snap = await contract.SnapshotWitnesses();
        try {
            await contract.SetWitness(name, RuntimeValues.From(value));
        } catch {
            await contract.RevertWitnesses(snap);
            throw;
        }
        return new WitnessScope(contract, snap);
    }

    /// <summary>Execute <paramref name="body"/> with temporary witness <paramref name="overrides"/> and restore afterwards.</summary>
    public static async Task WithWitnessAsync(
        this Contract contract,
        IDictionary<string, object?> overrides,
        Func<Task> body
    ) {
        await using (await contract.ScopedWitnessAsync(overrides)) {
            await body();
        }
    }

    /// <summary>Execute <paramref name="body"/> with temporary witness <paramref name="overrides"/>, restore afterwards, and return its result.</summary>
    public static async Task<T> WithWitnessAsync<T>(
        this Contract contract,
        IDictionary<string, object?> overrides,
        Func<Task<T>> body
    ) {
        await using (await contract.ScopedWitnessAsync(overrides)) {
            return await body();
        }
    }

    /// <summary>Execute <paramref name="body"/> with a single temporary witness override and restore afterwards.</summary>
    public static async Task WithWitnessAsync(
        this Contract contract,
        string name,
        object? value,
        Func<Task> body
    ) {
        await using (await contract.ScopedWitnessAsync(name, value)) {
            await body();
        }
    }

    /// <summary>Execute <paramref name="body"/> with a single temporary witness override, restore afterwards, and return its result.</summary>
    public static async Task<T> WithWitnessAsync<T>(
        this Contract contract,
        string name,
        object? value,
        Func<Task<T>> body
    ) {
        await using (await contract.ScopedWitnessAsync(name, value)) {
            return await body();
        }
    }

    /// <summary>Run the static <c>MP001</c>–<c>MP005</c> privacy auditor over this contract's artifact.</summary>
    public static Task<StaticAuditReportRecord> StaticAuditAsync(this Contract contract) =>
        contract.StaticAudit();

    /// <summary>Alias for <see cref="StaticAuditAsync"/> running the static <c>MP001</c>–<c>MP005</c> privacy auditor.</summary>
    public static Task<StaticAuditReportRecord> AuditAsync(this Contract contract) =>
        contract.StaticAudit();

    /// <summary>Run the static <c>MP001</c>–<c>MP005</c> privacy auditor and throw if any medium/high finding is present.</summary>
    public static Task<StaticAuditReportRecord> AssertPrivacyCleanAsync(this Contract contract) =>
        contract.AssertPrivacyClean();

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

    // Foundry witness, diff, and static audit forwarding methods
    public Task SetWitnessAsync(string name, object? value) =>
        Contract.SetWitnessAsync(name, value);

    public Task SetWitnessWithStateAsync(string name, object? value, object? nextPrivateState) =>
        Contract.SetWitnessWithStateAsync(name, value, nextPrivateState);

    public Task SetWitnessSequenceAsync(string name, RuntimeValue[] values) =>
        Contract.SetWitnessSequenceAsync(name, values);

    public Task SetWitnessSequenceAsync(string name, params object?[] values) =>
        Contract.SetWitnessSequenceAsync(name, values);

    public Task RemoveWitnessAsync(string name) =>
        Contract.RemoveWitnessAsync(name);

    public Task ClearWitnessesAsync() =>
        Contract.ClearWitnessesAsync();

    public Task<WitnessCallRecord[]> WitnessCallsAsync() =>
        Contract.WitnessCallsAsync();

    public Task ClearWitnessLogAsync() =>
        Contract.ClearWitnessLogAsync();

    public Task<ulong> SnapshotWitnessesAsync() =>
        Contract.SnapshotWitnessesAsync();

    public Task RevertWitnessesAsync(ulong snapshotId) =>
        Contract.RevertWitnessesAsync(snapshotId);

    public Task<WitnessScope> ScopedWitnessAsync(IDictionary<string, object?> overrides) =>
        Contract.ScopedWitnessAsync(overrides);

    public Task<WitnessScope> ScopedWitnessAsync(IDictionary<string, RuntimeValue> overrides) =>
        Contract.ScopedWitnessAsync(overrides);

    public Task<WitnessScope> ScopedWitnessAsync(string name, object? value) =>
        Contract.ScopedWitnessAsync(name, value);

    public Task WithWitnessAsync(IDictionary<string, object?> overrides, Func<Task> body) =>
        Contract.WithWitnessAsync(overrides, body);

    public Task<T> WithWitnessAsync<T>(IDictionary<string, object?> overrides, Func<Task<T>> body) =>
        Contract.WithWitnessAsync(overrides, body);

    public Task WithWitnessAsync(string name, object? value, Func<Task> body) =>
        Contract.WithWitnessAsync(name, value, body);

    public Task<T> WithWitnessAsync<T>(string name, object? value, Func<Task<T>> body) =>
        Contract.WithWitnessAsync(name, value, body);

    public Task<CallWithDiffResult> CallWithDiffAsync(string circuit, params RuntimeValue[] args) =>
        Contract.CallWithDiffAsync(circuit, args);

    public Task<CallWithDiffResult> TxWithDiffAsync(string circuit, params RuntimeValue[] args) =>
        Contract.TxWithDiffAsync(circuit, args);

    public Task<StaticAuditReportRecord> StaticAuditAsync() =>
        Contract.StaticAuditAsync();

    public Task<StaticAuditReportRecord> AuditAsync() =>
        Contract.AuditAsync();

    public Task<StaticAuditReportRecord> AssertPrivacyCleanAsync() =>
        Contract.AssertPrivacyCleanAsync();

    public void Dispose() => Contract.Dispose();
}
