/**
 * Named types mirroring `compact/runtime/src/compact-types.ts`.
 *
 * Same type SET as upstream; the layer the decoders run at differs.
 * Upstream's `CompactType<A>` operates on raw `ocrt.Value` atoms
 * (used inside the proving / IR-execution path). Our `*-rt` packages
 * operate on JSON — the canonical language-agnostic intermediate
 * produced by `runtime::ledger`. Each language gets the same typed
 * surface from a single JSON projection.
 *
 * Atom-level encoding/decoding (the `fromValue`/`toValue` methods in
 * upstream) stays in `crates/runtime/src/ir/descriptor.rs` since it
 * is shared across every binding language.
 */

/** A point in the embedded elliptic curve. Mirrors upstream `JubjubPoint`. */
export interface JubjubPoint {
  readonly x: bigint;
  readonly y: bigint;
}

/** Hash value of a Merkle tree. Mirrors upstream `MerkleTreeDigest`. */
export interface MerkleTreeDigest {
  readonly field: bigint;
}

/** Entry in a Merkle path. Mirrors upstream `MerkleTreePathEntry`. */
export interface MerkleTreePathEntry {
  readonly sibling: MerkleTreeDigest;
  readonly goes_left: boolean;
}

/** Path demonstrating inclusion in a Merkle tree. Mirrors upstream `MerkleTreePath<A>`. */
export interface MerkleTreePath<A> {
  readonly leaf: A;
  readonly path: MerkleTreePathEntry[];
}

/** Recipient of a coin produced by a circuit. Mirrors upstream `Recipient`. */
export interface Recipient {
  readonly is_left: boolean;
  readonly left: ZswapCoinPublicKey;
  readonly right: ContractAddress;
}

/** Mirrors upstream `ZswapCoinPublicKeyDescriptor`'s value shape. */
export interface ZswapCoinPublicKey {
  readonly bytes: Uint8Array;
}

/** Mirrors upstream `ContractAddressDescriptor`'s value shape. */
export interface ContractAddress {
  readonly bytes: Uint8Array;
}

/** Mirrors upstream `ShieldedCoinInfoDescriptor`'s value shape. */
export interface ShieldedCoinInfo {
  readonly nonce: Uint8Array;
  readonly color: Uint8Array;
  readonly value: bigint;
}

/** Mirrors upstream `ShieldedCoinRecipientDescriptor`'s value shape. */
export interface ShieldedCoinRecipient {
  readonly is_left: boolean;
  readonly left: ZswapCoinPublicKey;
  readonly right: ContractAddress;
}
