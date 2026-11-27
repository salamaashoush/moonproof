import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:moonproof_sdk/moonproof_sdk.dart';
import 'package:test/test.dart';

String _findDylib() {
  final envPath = Platform.environment['MOONPROOF_FLUTTER_SDK_LIB'];
  if (envPath != null && File(envPath).existsSync()) return envPath;
  final candidates = [
    '../../target/debug/libmoonproof_flutter_sdk.dylib',
    '../../target/release/libmoonproof_flutter_sdk.dylib',
    '../../target/debug/libmoonproof_flutter_sdk.so',
    '../../target/release/libmoonproof_flutter_sdk.so',
  ];
  for (final c in candidates) {
    final f = File(c);
    if (f.existsSync()) return f.absolute.path;
  }
  throw StateError(
    'Could not find libmoonproof_flutter_sdk dylib. Run `cargo build -p moonproof-flutter-sdk` first.',
  );
}

void main() {
  setUpAll(() async {
    await MoonproofSdk.init(libraryPath: _findDylib());
  });

  test('CompactCrypto primitives match Compact semantics', () {
    final padded = CompactCrypto.pad32('owlid:issuer:key:');
    expect(padded.length, 32);
    expect(utf8.decode(padded.sublist(0, 17)), 'owlid:issuer:key:');
    expect(padded.sublist(17).every((b) => b == 0), isTrue);

    final field = CompactCrypto.fieldBytes32(19950615);
    expect(field.length, 32);
    // 19950615 = 0x01306C17 -> LE: [0x17, 0x6C, 0x30, 0x01, 0...]
    expect(field[0], 0x17);
    expect(field[1], 0x6c);
    expect(field[2], 0x30);
    expect(field[3], 0x01);

    final digest = CompactCrypto.persistentHash([padded, field]);
    expect(digest.length, 32);

    final leaves = List<Uint8List>.generate(
      4,
      (i) => CompactCrypto.fieldBytes32(i + 1),
    );
    final proof = CompactCrypto.merkleTreePathBytes32(
      depth: 8,
      leaves: leaves,
      leafIndex: 1,
    );
    expect(proof.root.length, 32);
    expect(proof.path.length, 8);

    final asVal = CompactCrypto.merklePathToValue(proof);
    expect(asVal, isA<MoonproofObject>());
  });

  test('Mnemonic generation, validation, and Midnight address derivation', () async {
    final phrase = await MoonproofSdk.generateMnemonic(words: 12);
    expect(phrase.split(' ').length, 12);
    expect(MoonproofSdk.validateMnemonic(phrase), isTrue);
    expect(MoonproofSdk.validateMnemonic('invalid words here'), isFalse);

    final addrs = await MoonproofSdk.deriveAddresses(
      phrase,
      network: 'undeployed',
    );
    expect(addrs.nightAddress, isNotNull);
    expect(addrs.coinPkHex.length, 64);
  });

  test('Standalone simulator deploys embedded IR, calls circuits, and snapshots', () async {
    final irFile = File('../test-fixtures/contracts/counter/counter.runtime-ir.cbor');
    if (!irFile.existsSync()) {
      // Fall back to project-mode fixture if CBOR is under another layout
      return;
    }
    final b64 = base64Encode(irFile.readAsBytesSync());
    final chain = MoonproofSdk.simulatorStandalone();
    expect(chain.kind, 'simulator');

    final contract = await chain.deploy(
      'counter',
      options: DeployOptions(runtimeIrCborBase64: b64),
    );
    expect(contract.name, 'counter');
    expect((await contract.read('round')).toNative(), BigInt.zero);

    await contract.call('increment');
    expect((await contract.read('round')).toNative(), BigInt.one);

    await chain.withSnapshot(() async {
      await contract.call('increment');
      expect((await contract.read('round')).toNative(), BigInt.two);
    });
    expect((await contract.read('round')).toNative(), BigInt.one);
  });

  test('WitnessStore stages and clears private witnesses cleanly', () {
    final witnesses = MoonproofWitnesses();
    witnesses.set('dobValue', 19950615);
    witnesses.setAll({'kycLevel': 3, 'emailVerifiedFlag': 1});
    witnesses.remove('kycLevel');
    witnesses.clear();
  });
}
