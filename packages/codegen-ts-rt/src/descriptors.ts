/**
 * JSON decoders for the named types in `./types.ts`. Mirrors the
 * `Descriptor.fromValue` exports in compactc's
 * `compact/runtime/src/compact-types.ts`, but operates on the JSON
 * shape `runtime::ledger` emits rather than raw `ocrt.Value` atoms.
 *
 * JSON shapes (set by `crates/runtime/src/ir/descriptor.rs`):
 *
 * - Bytes<N> / Field / Opaque<Uint8Array>: hex string.
 * - Field: 32-byte little-endian hex (BLS scalar `Fr` repr).
 * - Boolean: JSON bool.
 * - Uint<…>: JSON number when ≤ 2^53, JSON string otherwise.
 * - Struct: JSON object keyed by field name.
 * - Enum: JSON string (variant name).
 */

import {
  DecodeError,
  decodeBigInt,
  decodeBool,
  decodeHexBytes,
  decodeHexBytesN,
  decodeObject,
  objectField,
} from "./decode.js";
import type {
  ContractAddress,
  JubjubPoint,
  MerkleTreeDigest,
  MerkleTreePath,
  MerkleTreePathEntry,
  Recipient,
  ShieldedCoinInfo,
  ShieldedCoinRecipient,
  ZswapCoinPublicKey,
} from "./types.js";

/**
 * Decode a `Field`-typed value into a bigint. Runtime emits Field as
 * a 32-byte little-endian hex string (matching upstream `Fr`).
 */
export function decodeField(v: unknown): bigint {
  const bytes = decodeHexBytesN(v, 32);
  let n = 0n;
  for (let i = bytes.length - 1; i >= 0; i--) {
    n = (n << 8n) | BigInt(bytes[i]);
  }
  return n;
}

/** Mirrors `CompactTypeJubjubPoint.fromValue` against the JSON projection. */
export function decodeJubjubPoint(v: unknown): JubjubPoint {
  const obj = decodeObject(v);
  return {
    x: decodeField(objectField(obj, "x")),
    y: decodeField(objectField(obj, "y")),
  };
}

/** Mirrors `CompactTypeMerkleTreeDigest.fromValue` against the JSON projection. */
export function decodeMerkleTreeDigest(v: unknown): MerkleTreeDigest {
  if (typeof v === "string") {
    return { field: decodeField(v) };
  }
  const obj = decodeObject(v);
  if ("field" in obj) {
    return { field: decodeBigInt(objectField(obj, "field")) };
  }
  throw new DecodeError(
    `expected MerkleTreeDigest as 32-byte hex or { field: bigint }, got ${typeof v}`,
  );
}

/** Mirrors `CompactTypeMerkleTreePathEntry.fromValue`. */
export function decodeMerkleTreePathEntry(v: unknown): MerkleTreePathEntry {
  const obj = decodeObject(v);
  return {
    sibling: decodeMerkleTreeDigest(objectField(obj, "sibling")),
    goes_left: decodeBool(objectField(obj, "goes_left")),
  };
}

/** Mirrors `CompactTypeMerkleTreePath.fromValue`. */
export function decodeMerkleTreePath<A>(
  v: unknown,
  decodeLeaf: (v: unknown) => A,
): MerkleTreePath<A> {
  const obj = decodeObject(v);
  const pathRaw = objectField(obj, "path");
  if (!Array.isArray(pathRaw)) {
    throw new DecodeError("expected MerkleTreePath.path to be an array");
  }
  return {
    leaf: decodeLeaf(objectField(obj, "leaf")),
    path: pathRaw.map(decodeMerkleTreePathEntry),
  };
}

export function decodeZswapCoinPublicKey(v: unknown): ZswapCoinPublicKey {
  const obj = decodeObject(v);
  return { bytes: decodeHexBytesN(objectField(obj, "bytes"), 32) };
}

export function decodeContractAddress(v: unknown): ContractAddress {
  const obj = decodeObject(v);
  return { bytes: decodeHexBytesN(objectField(obj, "bytes"), 32) };
}

export function decodeShieldedCoinInfo(v: unknown): ShieldedCoinInfo {
  const obj = decodeObject(v);
  return {
    nonce: decodeHexBytesN(objectField(obj, "nonce"), 32),
    color: decodeHexBytesN(objectField(obj, "color"), 32),
    value: decodeBigInt(objectField(obj, "value")),
  };
}

export function decodeShieldedCoinRecipient(v: unknown): ShieldedCoinRecipient {
  const obj = decodeObject(v);
  return {
    is_left: decodeBool(objectField(obj, "is_left")),
    left: decodeZswapCoinPublicKey(objectField(obj, "left")),
    right: decodeContractAddress(objectField(obj, "right")),
  };
}

export function decodeRecipient(v: unknown): Recipient {
  const obj = decodeObject(v);
  return {
    is_left: decodeBool(objectField(obj, "is_left")),
    left: decodeZswapCoinPublicKey(objectField(obj, "left")),
    right: decodeContractAddress(objectField(obj, "right")),
  };
}
