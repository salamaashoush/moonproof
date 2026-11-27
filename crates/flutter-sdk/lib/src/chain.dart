import 'dart:typed_data';

import 'values.dart';

/// Canonical NIGHT token type string (64 zero hex digits).
const String nightToken =
    '0000000000000000000000000000000000000000000000000000000000000000';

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
}

/// Abstract contract handle surface implemented by the FRB-backed runtime.
abstract interface class MoonproofContract {
  String get name;
  String get address;

  MoonproofContract asAccount(String name);

  Future<MoonproofValue> call(String circuit, [List<MoonproofValue> args = const []]);
  Future<Uint8List> prove(String circuit, [List<MoonproofValue> args = const []]);
  Future<MoonproofValue> read(String field);
  Future<MoonproofValue?> merklePath(String field, MoonproofValue leaf, {int? index});
  Future<Map<String, Object?>> state();
}

/// Scoped snapshot & atomic batch extensions matching `@moonproof/node`,
/// Kotlin, Swift, Python, Go, C#, and Ruby ergonomics.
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
