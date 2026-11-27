import 'dart:convert';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import 'chain.dart';
import 'generated/api/chain.dart' as frb;
import 'generated/api/keystore.dart' as frb_ks;
import 'generated/api/wallet.dart' as frb_wallet;
import 'generated/frb_generated.dart';
import 'values.dart';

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

/// Thread-safe, mutable off-chain witness container passed to contract
/// `deploy` / `join` calls. Private inputs stay strictly on device and can
/// be cleared immediately after each circuit execution via [clear] or
/// [withScoped].
class MoonproofWitnesses {
  MoonproofWitnesses([Map<String, Object?>? initial])
      : _inner = frb.witnessStoreNew() {
    if (initial != null && initial.isNotEmpty) {
      setAll(initial);
    }
  }

  final frb.WitnessStore _inner;

  /// Underlying FRB handle (used internally by [FrbMoonproofChain]).
  frb.WitnessStore get raw => _inner;

  /// Stage a single private witness value by its Compact witness name.
  void set(String name, Object? value) {
    _inner.set_(
      name: name,
      value: toFrbRuntimeValue(MoonproofValue.fromDynamic(value)),
    );
  }

  /// Stage multiple private witness values atomically.
  void setAll(Map<String, Object?> values) {
    final entries = values.entries
        .map(
          (e) => frb.RuntimeValueEntry(
            key: e.key,
            value: toFrbRuntimeValue(MoonproofValue.fromDynamic(e.value)),
          ),
        )
        .toList(growable: false);
    _inner.setAll(entries: entries);
  }

  /// Remove a single staged witness value.
  void remove(String name) => _inner.remove(name: name);

  /// Clear all staged witness values immediately.
  void clear() => _inner.clear();

  /// Stage [values], run [action], and unconditionally [clear] afterwards.
  Future<T> withScoped<T>(
    Map<String, Object?> values,
    Future<T> Function() action,
  ) async {
    setAll(values);
    try {
      return await action();
    } finally {
      clear();
    }
  }
}

/// Top-level entrypoint for initializing the Moonproof Flutter/Dart native
/// runtime and opening simulator or live Midnight network chains.
abstract final class MoonproofSdk {
  static bool _initialized = false;

  /// Whether the native Rust bridge has been initialized.
  static bool get isInitialized => _initialized;

  /// Initialize the Moonproof Rust bridge idempotently.
  ///
  /// When [externalLibrary] is omitted, checks [libraryPath], then the
  /// `MOONPROOF_FLUTTER_SDK_LIB` environment variable, then standard bundled
  /// library locations before falling back to FRB's default loader.
  static Future<void> init({
    String? libraryPath,
    ExternalLibrary? externalLibrary,
  }) async {
    if (_initialized) return;
    final lib = externalLibrary ?? _tryOpenLibrary(libraryPath);
    await MoonproofSdkBridge.init(externalLibrary: lib);
    _initialized = true;
  }

  static ExternalLibrary? _tryOpenLibrary(String? explicitPath) {
    final candidates = <String>[
      if (explicitPath != null && explicitPath.isNotEmpty) explicitPath,
      if (Platform.environment['MOONPROOF_FLUTTER_SDK_LIB'] case final envPath?
          when envPath.isNotEmpty)
        envPath,
    ];
    for (final path in candidates) {
      if (File(path).existsSync()) {
        return ExternalLibrary.open(path);
      }
    }
    if (Platform.isMacOS) {
      final exeDir = File(Platform.resolvedExecutable).parent.path;
      final bundleDylib = '$exeDir/../Frameworks/libmoonproof_flutter_sdk.dylib';
      if (File(bundleDylib).existsSync()) {
        return ExternalLibrary.open(bundleDylib);
      }
    }
    return null;
  }

  /// Open an in-process simulator resolved from CWD or `MOONPROOF_PROJECT_ROOT`.
  static FrbMoonproofChain simulator() =>
      FrbMoonproofChain(frb.simulator(), standalone: false);

  /// Open an in-process simulator rooted at [projectRoot].
  static FrbMoonproofChain simulatorAt(String projectRoot) =>
      FrbMoonproofChain(
        frb.simulatorAt(projectRoot: projectRoot),
        standalone: false,
      );

  /// Open a standalone in-process simulator without requiring `moonproof.toml`
  /// on disk (uses embedded contract IR emitted by `moonproof codegen --lang dart`).
  static FrbMoonproofChain simulatorStandalone() =>
      FrbMoonproofChain(frb.simulatorStandalone(), standalone: true);

  /// Connect asynchronously to a network configured in `moonproof.toml`.
  static Future<FrbMoonproofChain> connect({
    String? network,
    String? wallet,
  }) async =>
      FrbMoonproofChain(
        await frb.connect(network: network, wallet: wallet),
        standalone: false,
      );

  /// Connect asynchronously to a configured network rooted at [projectRoot].
  static Future<FrbMoonproofChain> connectAt(
    String projectRoot, {
    String? network,
    String? wallet,
  }) async =>
      FrbMoonproofChain(
        await frb.connectAt(
          projectRoot: projectRoot,
          network: network,
          wallet: wallet,
        ),
        standalone: false,
      );

  /// Connect directly to explicit Midnight endpoints (indexer + node + optional
  /// proof server) with a BIP39 mnemonic or hex seed — no `moonproof.toml` or
  /// CLI keystore required.
  static Future<FrbMoonproofChain> connectEndpoint({
    required String indexerUri,
    required String nodeWsUrl,
    required String networkId,
    String? proofServerUrl,
    String? walletMnemonic,
    String? walletSeedHex,
  }) async {
    final chain = await frb.connectEndpoint(
      config: frb.NetworkEndpointConfig(
        indexerUri: indexerUri,
        nodeWsUrl: nodeWsUrl,
        networkId: networkId,
        proofServerUrl: proofServerUrl,
        walletMnemonic: walletMnemonic,
        walletSeedHex: walletSeedHex,
      ),
    );
    return FrbMoonproofChain(chain, standalone: true);
  }

  /// Generate a BIP39 mnemonic phrase (`words`: 12, 15, 18, 21, or 24).
  static Future<String> generateMnemonic({int words = 24}) =>
      frb_ks.generateMnemonic(words: words);

  /// Validate a BIP39 mnemonic phrase against the English wordlist + checksum.
  static bool validateMnemonic(String phrase) =>
      frb_ks.validateMnemonic(phrase: phrase);

  /// Derive Midnight addresses (unshielded NIGHT, shielded, dust) from a
  /// BIP39 mnemonic phrase for [network].
  static Future<frb_wallet.DerivedAddresses> deriveAddresses(
    String mnemonic, {
    String network = 'undeployed',
  }) =>
      frb_wallet.deriveAddressesFromMnemonic(
        mnemonic: mnemonic,
        network: network,
      );
}

/// Concrete FRB-backed [MoonproofChain] connecting generated Dart contract
/// clients (`PredicateAge.deploy(chain)`, `IssuerRegistry.join(chain, addr)`)
/// to Moonproof's native Rust runtime.
class FrbMoonproofChain implements MoonproofChain {
  FrbMoonproofChain(this._inner, {required this.standalone});

  final frb.Chain _inner;

  /// Whether this chain was opened without a `moonproof.toml` project directory.
  final bool standalone;

  final Map<String, frb.Artifact> _artifactCache = {};

  /// Underlying FRB chain handle.
  frb.Chain get raw => _inner;

  @override
  String get kind => _inner.kind();

  frb.Account account(String name) => _inner.account(name: name);

  frb.HolderRef holderForAccount(String name) =>
      _inner.holderForAccount(name: name);

  Future<void> fund(
    frb.HolderRef holder,
    BigInt amount, {
    String? token,
  }) =>
      _inner.fund(holder: holder, amount: amount.toString(), token: token);

  Future<BigInt> balance(frb.HolderRef holder, {String? token}) async {
    final rawBal = await _inner.balance(holder: holder, token: token);
    return BigInt.parse(rawBal);
  }

  Future<BigInt> now() => _inner.now();

  Future<void> advance(BigInt seconds) => _inner.advance(seconds: seconds);

  frb.Artifact _embeddedArtifact(String contract, String cborBase64) {
    final key = '$contract:${cborBase64.length}:${cborBase64.hashCode}';
    return _artifactCache.putIfAbsent(
      key,
      () => frb.artifactFromBytes(
        name: contract,
        runtimeIr: base64Decode(cborBase64),
        verifierKeys: const {},
      ),
    );
  }

  frb.WitnessStore? _resolveWitnesses(Object? witnesses) {
    if (witnesses == null) return null;
    if (witnesses is MoonproofWitnesses) return witnesses.raw;
    if (witnesses is frb.WitnessStore) return witnesses;
    if (witnesses is Map) {
      final store = MoonproofWitnesses({
        for (final entry in witnesses.entries)
          entry.key.toString(): entry.value,
      });
      return store.raw;
    }
    throw ArgumentError(
      'Unsupported witnesses type ${witnesses.runtimeType}; '
      'expected MoonproofWitnesses, WitnessStore, or Map<String, Object?>',
    );
  }

  frb.DeployOptions _toFrbDeployOptions(DeployOptions? options) {
    if (options == null) return const frb.DeployOptions();
    return frb.DeployOptions(
      account: options.account,
      args: options.args == null
          ? null
          : toFrbRuntimeValue(MoonproofValue.fromDynamic(options.args)),
      privateState: options.privateState == null
          ? null
          : toFrbRuntimeValue(MoonproofValue.fromDynamic(options.privateState)),
    );
  }

  @override
  Future<MoonproofContract> deploy(
    String contract, {
    DeployOptions? options,
  }) async {
    final frbOpts = _toFrbDeployOptions(options);
    final w = _resolveWitnesses(options?.witnesses);
    final embeddedB64 = options?.runtimeIrCborBase64;

    if (!standalone) {
      try {
        final handle = w != null
            ? await _inner.deployWithWitnesses(
                contract: contract,
                options: frbOpts,
                witnesses: w,
              )
            : await _inner.deployWith(contract: contract, options: frbOpts);
        return FrbMoonproofContract(handle);
      } catch (_) {
        if (embeddedB64 == null) rethrow;
      }
    }

    if (embeddedB64 == null) {
      throw StateError(
        'Cannot deploy `$contract` on a standalone chain without embedded '
        'runtimeIrCborBase64 (re-run `moonproof codegen --lang dart`).',
      );
    }
    final artifact = _embeddedArtifact(contract, embeddedB64);
    final handle = w != null
        ? await _inner.deployArtifactWithWitnesses(
            artifact: artifact,
            options: frbOpts,
            witnesses: w,
          )
        : await _inner.deployArtifactWith(artifact: artifact, options: frbOpts);
    return FrbMoonproofContract(handle);
  }

  @override
  Future<MoonproofContract> join(
    String contract,
    String address, {
    Object? privateState,
    Object? witnesses,
    String? runtimeIrCborBase64,
  }) async {
    final ps = privateState == null
        ? null
        : toFrbRuntimeValue(MoonproofValue.fromDynamic(privateState));
    final w = _resolveWitnesses(witnesses);

    if (!standalone) {
      try {
        final handle = w != null
            ? await _inner.joinWithWitnesses(
                contract: contract,
                address: address,
                privateState: ps,
                witnesses: w,
              )
            : await _inner.join(
                contract: contract,
                address: address,
                privateState: ps,
              );
        return FrbMoonproofContract(handle);
      } catch (_) {
        if (runtimeIrCborBase64 == null) rethrow;
      }
    }

    if (runtimeIrCborBase64 == null) {
      throw StateError(
        'Cannot join `$contract` on a standalone chain without embedded '
        'runtimeIrCborBase64 (re-run `moonproof codegen --lang dart`).',
      );
    }
    final artifact = _embeddedArtifact(contract, runtimeIrCborBase64);
    final handle = w != null
        ? await _inner.joinArtifactWithWitnesses(
            artifact: artifact,
            address: address,
            privateState: ps,
            witnesses: w,
          )
        : await _inner.joinArtifact(
            artifact: artifact,
            address: address,
            privateState: ps,
          );
    return FrbMoonproofContract(handle);
  }

  @override
  Future<BigInt> snapshot() => _inner.snapshot();

  @override
  Future<void> revert(BigInt snapshotId) =>
      _inner.revert(snapshotId: snapshotId);

  @override
  Future<BigInt> beginBatch() => _inner.beginBatch();

  @override
  Future<void> commitBatch(BigInt batchId) async {
    await _inner.commitBatch(batchId: batchId);
  }

  @override
  Future<void> abortBatch(BigInt batchId) =>
      _inner.abortBatch(batchId: batchId);
}

/// Concrete FRB-backed [MoonproofContract] wrapping a deployed or joined
/// Midnight contract instance.
class FrbMoonproofContract implements MoonproofContract {
  const FrbMoonproofContract(this._inner);

  final frb.Contract _inner;

  /// Underlying FRB contract handle.
  frb.Contract get raw => _inner;

  @override
  String get name => _inner.name();

  @override
  String get address => _inner.address();

  @override
  MoonproofContract asAccount(String name) =>
      FrbMoonproofContract(_inner.asAccount(name: name));

  @override
  Future<MoonproofValue> call(
    String circuit, [
    List<MoonproofValue> args = const [],
  ]) async {
    final res = await _inner.call(
      circuit: circuit,
      args: args.map(toFrbRuntimeValue).toList(growable: false),
    );
    return fromFrbRuntimeValue(res);
  }

  /// Invoke [circuit] and return the full [frb.Receipt] (events, effects,
  /// balance changes, tx hash, and privacy assertions).
  Future<frb.Receipt> tx(
    String circuit, [
    List<MoonproofValue> args = const [],
  ]) =>
      _inner.tx(
        circuit: circuit,
        args: args.map(toFrbRuntimeValue).toList(growable: false),
      );

  @override
  Future<Uint8List> prove(
    String circuit, [
    List<MoonproofValue> args = const [],
  ]) =>
      _inner.prove(
        circuit: circuit,
        args: args.map(toFrbRuntimeValue).toList(growable: false),
      );

  @override
  Future<MoonproofValue> read(String field) async =>
      fromFrbRuntimeValue(await _inner.read(field: field));

  @override
  Future<MoonproofValue?> merklePath(
    String field,
    MoonproofValue leaf, {
    int? index,
  }) async {
    final res = await _inner.merklePath(
      field: field,
      leaf: toFrbRuntimeValue(leaf),
      index: index == null ? null : BigInt.from(index),
    );
    return res == null ? null : fromFrbRuntimeValue(res);
  }

  @override
  Future<Map<String, Object?>> state() async {
    final rawState = fromFrbRuntimeValue(await _inner.state());
    final native = rawState.toNative();
    if (native is Map<String, Object?>) return native;
    return const {};
  }

  Future<MoonproofValue> privateState() async =>
      fromFrbRuntimeValue(await _inner.privateState());

  Future<Uint8List> publicState() => _inner.publicState();

  Future<bool> exposesBytes(Uint8List secret) =>
      _inner.exposesBytes(secret: secret);

  Future<bool> exposesString(String secret) =>
      _inner.exposesString(secret: secret);

  Future<bool> exposesInt(BigInt secret) =>
      _inner.exposesInt(secret: secret.toString());
}
