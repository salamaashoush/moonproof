import 'dart:typed_data';

import 'generated/api/crypto.dart' as frb_crypto;
import 'values.dart';

/// Off-chain Compact cryptographic primitives, Merkle inclusion proofs, and
/// `ProvenTx` inspection matching Moonproof's Rust, Swift, Kotlin, Python, Go,
/// C#, and Ruby `CompactCrypto` facades.
abstract final class CompactCrypto {
  /// Right-pad a UTF-8 string with zero bytes to 32 bytes (`pad(32, s)`).
  static Uint8List pad32(String label) =>
      frb_crypto.compactPad32(label: label);

  /// Encode a 64-bit unsigned integer as a 32-byte little-endian Compact
  /// `Field` (`v as Field as Bytes<32>`).
  static Uint8List fieldBytes32(int value) =>
      frb_crypto.compactFieldBytes32(value: BigInt.from(value));

  /// Encode an unsigned [BigInt] as a 32-byte little-endian Compact `Field`.
  static Uint8List fieldBytes32BigInt(BigInt value) =>
      frb_crypto.compactFieldBytes32(value: value);

  /// Compute SHA-256 over concatenated byte chunks, matching Compact's
  /// `persistentHash<Vector<N, Bytes<32>>>`.
  static Uint8List persistentHash(List<Uint8List> chunks) =>
      frb_crypto.compactPersistentHash(chunks: chunks);

  /// Convert a 32-byte persistent digest into a 32-byte little-endian BLS12-381
  /// field element matching Compact's `degradeToTransient(Bytes<32>)`.
  static Uint8List degradeToTransient(Uint8List bytes32) =>
      frb_crypto.compactDegradeToTransient(bytes32: bytes32);

  /// Hash 32-byte little-endian BLS12-381 field elements with Compact's
  /// Poseidon `transientHash`.
  static Uint8List transientHash(List<Uint8List> fields) =>
      frb_crypto.compactTransientHash(fields: fields);

  /// Compute Compact's `merkleTreePathRoot<DEPTH, Bytes<32>>` leaf hash.
  static Uint8List leafHashBytes32(Uint8List leaf) =>
      frb_crypto.compactLeafHashBytes32(leaf: leaf);

  /// Build an off-chain Merkle inclusion proof matching Compact's
  /// `merkleTreePathRoot<depth, Bytes<32>>` builtin.
  static frb_crypto.CompactMerklePathDto merkleTreePathBytes32({
    required int depth,
    required List<Uint8List> leaves,
    required int leafIndex,
  }) =>
      frb_crypto.compactMerkleTreePathBytes32(
        depth: depth,
        leaves: leaves,
        leafIndex: leafIndex,
      );

  /// Convert a [frb_crypto.CompactMerklePathDto] directly into the structured
  /// [MoonproofValue] expected by a Compact `MerkleTreePath<DEPTH, Bytes<32>>`
  /// witness (zero JSON serialization overhead).
  static MoonproofValue merklePathToValue(
    frb_crypto.CompactMerklePathDto proof,
  ) {
    return MoonproofObject({
      'leaf': MoonproofBytes(proof.leaf),
      'path': MoonproofArray([
        for (final entry in proof.path)
          MoonproofObject({
            'sibling': MoonproofObject({
              'field': MoonproofBytes(entry.siblingField),
            }),
            'goes_left': MoonproofBool(entry.goesLeft),
          }),
      ]),
    });
  }

  /// Decode and structurally inspect a hex-encoded Midnight `ProvenTx`.
  static frb_crypto.TxInspectionDto inspectProvenTxHex(String hexStr) =>
      frb_crypto.inspectProvenTxHex(hexStr: hexStr);
}
