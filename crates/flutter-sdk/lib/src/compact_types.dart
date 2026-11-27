import 'dart:typed_data';

import 'chain.dart';
import 'values.dart';

/// Canonical Compact / Midnight standard-library types shared across all
/// `moonproof codegen --lang dart` generated contract bindings.
///
/// Keeping these once in `moonproof_sdk` avoids repeating identical stdlib
/// classes in every generated `<contract>.dart` file and lets multi-contract
/// apps pass one `Either` / `ZswapCoinPublicKey` / `ContractAddress` across
/// all contracts without import aliases.

class ZswapCoinPublicKey {
  const ZswapCoinPublicKey({required this.bytes});
  final Uint8List bytes;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'bytes': MoonproofBytes(bytes),
      });
}

class ContractAddress {
  const ContractAddress({required this.bytes});
  final Uint8List bytes;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'bytes': MoonproofBytes(bytes),
      });
}

class UserAddress {
  const UserAddress({required this.bytes});
  final Uint8List bytes;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'bytes': MoonproofBytes(bytes),
      });
}

/// Canonical OpenZeppelin `Either<ZswapCoinPublicKey, ContractAddress>` union.
class Either {
  const Either({
    required this.isLeft,
    required this.left,
    required this.right,
  });

  final bool isLeft;
  final ZswapCoinPublicKey left;
  final ContractAddress right;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'is_left': MoonproofBool(isLeft),
        'left': left.toMoonproofValue(),
        'right': right.toMoonproofValue(),
      });

  factory Either.coinPublicKey(Uint8List bytes) => Either(
        isLeft: true,
        left: ZswapCoinPublicKey(bytes: bytes),
        right: ContractAddress(bytes: Uint8List(32)),
      );

  factory Either.contract(Uint8List bytes) => Either(
        isLeft: false,
        left: ZswapCoinPublicKey(bytes: Uint8List(32)),
        right: ContractAddress(bytes: bytes),
      );
}

class MerkleTreeDigest {
  const MerkleTreeDigest({required this.field});
  final Uint8List field;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'field': MoonproofBytes(field),
      });
}

class MerkleTreePathEntry {
  const MerkleTreePathEntry({
    required this.sibling,
    required this.goesLeft,
  });

  final MerkleTreeDigest sibling;
  final bool goesLeft;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'sibling': sibling.toMoonproofValue(),
        'goes_left': MoonproofBool(goesLeft),
      });
}

class MerkleTreePath {
  const MerkleTreePath({
    required this.leaf,
    required this.path,
  });

  final Uint8List leaf;
  final List<MerkleTreePathEntry> path;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'leaf': MoonproofBytes(leaf),
        'path': MoonproofArray(
          path.map((e) => e.toMoonproofValue()).toList(growable: false),
        ),
      });
}

class LeafPreimage {
  const LeafPreimage({
    required this.domainSep,
    required this.data,
  });

  final Uint8List domainSep;
  final Uint8List data;

  MoonproofValue toMoonproofValue() => MoonproofObject({
        'domain_sep': MoonproofBytes(domainSep),
        'data': MoonproofBytes(data),
      });
}

class JubjubPoint {
  const JubjubPoint({required this.x, required this.y});
  final Uint8List x;
  final Uint8List y;
}

class Curve25519Point {
  const Curve25519Point({required this.x, required this.y});
  final Uint8List x;
  final Uint8List y;
}

class Secp256k1Point {
  const Secp256k1Point({
    required this.x,
    required this.y,
    required this.identity,
  });

  final Uint8List x;
  final Uint8List y;
  final bool identity;
}

class Secp256r1Point {
  const Secp256r1Point({
    required this.x,
    required this.y,
    required this.identity,
  });

  final Uint8List x;
  final Uint8List y;
  final bool identity;
}

/// Interface implemented by generated `<Contract>Args` classes so deploy
/// helpers encode typed arguments automatically.
abstract interface class MoonproofEncodable {
  MoonproofValue toMoonproofValue();
}

/// Shared base class for all generated `<Contract>Handle` classes, avoiding
/// repetitive `address` / `name` / `state()` / counter-reading boilerplate.
abstract class MoonproofContractHandle {
  const MoonproofContractHandle(this.contract);

  final MoonproofContract contract;

  String get address => contract.address;
  String get name => contract.name;

  Future<Map<String, Object?>> state() => contract.state();

  Future<BigInt> readCounter(String field) async {
    final value = await contract.read(field);
    return switch (value) {
      MoonproofInt(:final asBigInt) => asBigInt,
      _ => throw StateError('Expected integer for ledger field `$field`'),
    };
  }
}

/// Shared deploy / join helpers used by generated contract facades.
abstract final class MoonproofContractBinding {
  static Future<H> deploy<H extends MoonproofContractHandle>({
    required MoonproofChain chain,
    required String contractName,
    required String runtimeIrCborBase64,
    required H Function(MoonproofContract) wrap,
    String? account,
    Object? args,
    Object? privateState,
    Object? witnesses,
  }) async {
    final encodedArgs =
        args is MoonproofEncodable ? args.toMoonproofValue() : args;
    final contract = await chain.deploy(
      contractName,
      options: DeployOptions(
        account: account,
        args: encodedArgs,
        privateState: privateState,
        witnesses: witnesses,
        runtimeIrCborBase64: runtimeIrCborBase64,
      ),
    );
    return wrap(contract);
  }

  static Future<H> join<H extends MoonproofContractHandle>({
    required MoonproofChain chain,
    required String contractName,
    required String runtimeIrCborBase64,
    required String address,
    required H Function(MoonproofContract) wrap,
    Object? privateState,
    Object? witnesses,
  }) async {
    final contract = await chain.join(
      contractName,
      address,
      privateState: privateState,
      witnesses: witnesses,
      runtimeIrCborBase64: runtimeIrCborBase64,
    );
    return wrap(contract);
  }
}
