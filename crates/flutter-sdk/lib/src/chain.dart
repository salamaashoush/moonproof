import 'dart:typed_data';

import 'generated/api/chain.dart' as frb;
import 'invariants.dart';
import 'values.dart';

/// Canonical NIGHT token type string (64 zero hex digits).
const String nightToken =
    '0000000000000000000000000000000000000000000000000000000000000000';

/// Convert a Dart [MoonproofValue] into the FRB wire [frb.RuntimeValue].
frb.RuntimeValue toFrbRuntimeValue(MoonproofValue value) {
  return switch (value) {
    MoonproofNull() => const frb.RuntimeValue.null_(),
    MoonproofBool(:final value) => frb.RuntimeValue.bool(value: value),
    MoonproofInt(:final decimal) => frb.RuntimeValue.int(value: decimal),
    MoonproofBytes(:final bytes) => frb.RuntimeValue.bytes(value: bytes),
    MoonproofStr(:final value) => frb.RuntimeValue.str(value: value),
    MoonproofArray(:final items) => frb.RuntimeValue.array(
        items: items.map(toFrbRuntimeValue).toList(growable: false),
      ),
    MoonproofObject(:final entries) => frb.RuntimeValue.object(
        entries: entries.entries
            .map(
              (e) => frb.RuntimeValueEntry(
                key: e.key,
                value: toFrbRuntimeValue(e.value),
              ),
            )
            .toList(growable: false),
      ),
  };
}

/// Convert an FRB wire [frb.RuntimeValue] into an idiomatic Dart [MoonproofValue].
MoonproofValue fromFrbRuntimeValue(frb.RuntimeValue value) {
  return switch (value) {
    frb.RuntimeValue_Null() => const MoonproofNull(),
    frb.RuntimeValue_Bool(:final value) => MoonproofBool(value),
    frb.RuntimeValue_Int(:final value) => MoonproofInt(value),
    frb.RuntimeValue_Bytes(:final value) => MoonproofBytes(value),
    frb.RuntimeValue_Str(:final value) => MoonproofStr(value),
    frb.RuntimeValue_Array(:final items) => MoonproofArray(
        items.map(fromFrbRuntimeValue).toList(growable: false),
      ),
    frb.RuntimeValue_Object(:final entries) => MoonproofObject({
        for (final entry in entries)
          entry.key: fromFrbRuntimeValue(entry.value),
      }),
  };
}

/// Deployment options shared across every generated Dart contract client.
class DeployOptions {
  const DeployOptions({
    this.account,
    this.args,
    this.privateState,
    this.witnesses,
    this.runtimeIrCborBase64,
  });

  final String? account;
  final Object? args;
  final Object? privateState;
  final Object? witnesses;
  final String? runtimeIrCborBase64;
}

/// Idiomatic Dart wrapper around a compiled Compact contract [frb.Artifact].
class MoonproofArtifact {
  const MoonproofArtifact(this._inner);

  /// Load a compiled contract artifact directory or `.mpir` file from [path].
  factory MoonproofArtifact.load(String path) =>
      MoonproofArtifact(frb.loadArtifact(path: path));

  /// Build an artifact directly from serialized runtime IR bytes and optional
  /// per-circuit verifier keys.
  factory MoonproofArtifact.fromBytes(
    String name,
    List<int> runtimeIr, {
    Map<String, Uint8List> verifierKeys = const {},
  }) =>
      MoonproofArtifact(
        frb.artifactFromBytes(
          name: name,
          runtimeIr: runtimeIr,
          verifierKeys: verifierKeys,
        ),
      );

  final frb.Artifact _inner;

  /// Underlying FRB artifact handle.
  frb.Artifact get raw => _inner;

  String get name => _inner.name();
  List<String> get circuits => _inner.circuits();
  List<String> get provableCircuits => _inner.provableCircuits();
  List<String> get ledgerFields => _inner.ledgerFields();
  List<String> get witnesses => _inner.witnesses();

  /// Run static `MP001`–`MP005` privacy & soundness analysis on this artifact.
  frb.StaticAuditReportDto staticAudit() => _inner.staticAudit();

  /// Convenience alias for [staticAudit].
  frb.StaticAuditReportDto audit() => _inner.staticAudit();

  /// Assert that static privacy analysis reports zero medium/high findings.
  frb.StaticAuditReportDto assertPrivacyClean() => _inner.assertPrivacyClean();
}

/// Idiomatic Dart wrapper around a circuit execution [frb.Receipt].
class MoonproofReceipt {
  const MoonproofReceipt(this._inner);

  final frb.Receipt _inner;

  /// Underlying FRB receipt handle.
  frb.Receipt get raw => _inner;

  /// Decoded circuit return value.
  MoonproofValue get result => fromFrbRuntimeValue(_inner.result());

  /// Transcript effects (nullifiers, shielded spends/receives, mints, calls).
  frb.CallEffects get effects => _inner.effects();

  /// Contract events emitted during execution.
  List<frb.ContractEvent> get events => _inner.events();

  /// Net token balance deltas across accounts and contracts.
  List<frb.BalanceChange> get balanceChanges => _inner.balanceChanges();

  /// Raw public transcript bytes produced by this call.
  Uint8List get publicData => _inner.publicData();

  /// Submitted transaction hash (when executed against a live node).
  String? get txHash => _inner.txHash();

  /// Landed block height (when executed against a live node).
  BigInt? get blockHeight => _inner.blockHeight();

  /// Live ZKIR v3.2 verification reports (populated when `setZkirCheck(true)`).
  List<frb.ZkirCheckReportDto> get zkirReports => _inner.zkirReports();

  /// Structured per-contract ledger state diffs produced by this call.
  List<frb.ContractStateDiffDto> get stateDiffs => _inner.stateDiffs();

  /// Returns `true` if [secret] bytes appear verbatim in the public transcript.
  bool exposesBytes(Uint8List secret) => _inner.exposesBytes(secret: secret);

  /// Returns `true` if UTF-8 [secret] appears verbatim in the public transcript.
  bool exposesString(String secret) => _inner.exposesString(secret: secret);

  /// Returns `true` if integer [secret] appears in the public transcript.
  bool exposesInt(BigInt secret) => _inner.exposesInt(secret: secret.toString());
}

/// Result of invoking a circuit alongside structured per-contract ledger diffs.
class MoonproofCallWithDiff {
  MoonproofCallWithDiff(this.raw) : receipt = MoonproofReceipt(raw.receipt);

  /// Underlying FRB DTO.
  final frb.CallWithDiffDto raw;

  /// Wrapped transaction receipt (with `zkirReports`, `stateDiffs`, `result`).
  final MoonproofReceipt receipt;

  /// Structured per-contract ledger diffs caused by this call.
  List<frb.ContractStateDiffDto> get diffs => raw.diffs;

  /// Convenience shortcut for `receipt.result`.
  MoonproofValue get result => receipt.result;
}

/// Abstract chain surface implemented by the FRB-backed runtime and consumed
/// by generated Dart contract handles (`Counter.deploy(chain)`).
abstract interface class MoonproofChain {
  String get kind;

  Future<MoonproofContract> deploy(
    String contract, {
    DeployOptions? options,
  });

  Future<MoonproofContract> join(
    String contract,
    String address, {
    Object? privateState,
    Object? witnesses,
    String? runtimeIrCborBase64,
  });

  Future<BigInt> snapshot();
  Future<void> revert(BigInt snapshotId);

  Future<BigInt> beginBatch();
  Future<void> commitBatch(BigInt batchId);
  Future<void> abortBatch(BigInt batchId);

  // ---- Foundry verification, cheatcodes, diffs, profiling & invariants ----

  void setZkirCheck(bool enabled);
  bool get zkirCheckEnabled;

  Future<void> warp(Object timestampSecs);
  Future<void> deal(frb.HolderRef holder, BigInt amount, {String? token});

  Future<void> prank(frb.Account account);
  Future<void> startPrank(frb.Account account);
  Future<void> stopPrank();

  Future<List<frb.ContractStateDiffDto>> diffSince(BigInt snapshot);

  Future<List<frb.CircuitProfileDto>> profilerSummary();
  Future<String> profilerTable();
  Future<String> profilerJson();
  Future<void> resetProfiler();

  Future<List<frb.LedgerContractSnapshotDto>> inspectAllLedgers();

  InvariantSuite invariants();
}

/// Abstract contract handle surface implemented by the FRB-backed runtime.
abstract interface class MoonproofContract {
  String get name;
  String get address;

  MoonproofContract asAccount(String name);

  Future<MoonproofValue> call(
    String circuit, [
    List<MoonproofValue> args = const [],
  ]);
  Future<MoonproofReceipt> tx(
    String circuit, [
    List<Object?> args = const [],
  ]);
  Future<Uint8List> prove(
    String circuit, [
    List<MoonproofValue> args = const [],
  ]);
  Future<MoonproofValue> read(String field);
  Future<MoonproofValue?> merklePath(
    String field,
    MoonproofValue leaf, {
    int? index,
  });
  Future<Map<String, Object?>> state();

  // ---- Foundry layered witnesses, diffs & static privacy audit ----

  Future<void> setWitness(String name, Object? value);
  Future<void> setWitnessWithState(
    String name,
    Object? value,
    Object? nextPrivateState,
  );
  Future<void> setWitnessSequence(String name, List<Object?> values);
  Future<void> removeWitness(String name);
  Future<void> clearWitnesses();
  Future<List<frb.WitnessCallDto>> witnessCalls();
  Future<void> clearWitnessLog();
  Future<BigInt> snapshotWitnesses();
  Future<void> revertWitnesses(BigInt snapshot);

  Future<MoonproofCallWithDiff> txWithDiff(
    String circuit,
    List<Object?> args, {
    frb.Account? caller,
  });
  Future<MoonproofCallWithDiff> callWithDiff(
    String circuit,
    List<Object?> args, {
    frb.Account? caller,
  });

  Future<frb.StaticAuditReportDto> staticAudit();
  Future<frb.StaticAuditReportDto> audit();
  Future<frb.StaticAuditReportDto> assertPrivacyClean();
}

/// Scoped snapshot, prank, and atomic batch extensions matching
/// `@moonproof/node`, Kotlin, Swift, Python, Go, C#, and Ruby ergonomics.
extension MoonproofChainScopes on MoonproofChain {
  /// Save a snapshot before running [body] and always revert when it finishes.
  Future<T> withSnapshot<T>(Future<T> Function() body) async {
    final snap = await snapshot();
    try {
      return await body();
    } finally {
      await revert(snap);
    }
  }

  /// Impersonate [account] for the duration of [body], always calling
  /// [stopPrank] in `finally`.
  Future<T> withPrank<T>(
    frb.Account account,
    Future<T> Function() body,
  ) async {
    try {
      await startPrank(account);
      return await body();
    } finally {
      await stopPrank();
    }
  }

  /// Run [body] inside an atomic batch; commits on success, aborts on error.
  Future<T> batch<T>(Future<T> Function(BigInt batchId) body) async {
    final batchId = await beginBatch();
    try {
      final result = await body(batchId);
      await commitBatch(batchId);
      return result;
    } catch (_) {
      await abortBatch(batchId);
      rethrow;
    }
  }
}

/// Scoped witness override extension on [MoonproofContract].
extension MoonproofContractScopes on MoonproofContract {
  /// Snapshot witness overrides, apply [overrides], run [body], and always
  /// revert witnesses to the saved snapshot in `finally`.
  Future<T> withWitness<T>(
    Map<String, Object?> overrides,
    Future<T> Function() body,
  ) async {
    final snap = await snapshotWitnesses();
    try {
      for (final entry in overrides.entries) {
        await setWitness(entry.key, entry.value);
      }
      return await body();
    } finally {
      await revertWitnesses(snap);
    }
  }
}
