//! Named types mirroring `compact/runtime/src/compact-types.ts`.
//!
//! Same type SET as upstream; the layer the decoders run at differs.
//! Upstream's `CompactType<A>` operates on raw `ocrt.Value` atoms
//! (used inside the proving / IR-execution path). Our `*-rt`
//! packages operate on JSON — the canonical language-agnostic
//! intermediate produced by `runtime::ledger`. Each language gets
//! the same typed surface from a single JSON projection.
//!
//! Atom-level encoding/decoding (the `fromValue`/`toValue` methods
//! in upstream) stays in `crates/runtime/src/ir/descriptor.rs` since
//! it is shared across every binding language.

/// A point in the embedded elliptic curve. Mirrors upstream
/// `JubjubPoint`. Field elements are stored as their little-endian
/// 32-byte BLS-scalar repr — same byte order the runtime emits as
/// hex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JubjubPoint {
    pub x: [u8; 32],
    pub y: [u8; 32],
}

/// Hash value of a Merkle tree. Mirrors upstream `MerkleTreeDigest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MerkleTreeDigest {
    pub field: [u8; 32],
}

/// Entry in a Merkle path. Mirrors upstream `MerkleTreePathEntry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MerkleTreePathEntry {
    pub sibling: MerkleTreeDigest,
    pub goes_left: bool,
}

/// Path demonstrating inclusion in a Merkle tree. Mirrors upstream
/// `MerkleTreePath<A>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerkleTreePath<A> {
    pub leaf: A,
    pub path: Vec<MerkleTreePathEntry>,
}

/// Coin public key wrapper. Mirrors upstream
/// `ZswapCoinPublicKeyDescriptor`'s value shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZswapCoinPublicKey {
    pub bytes: [u8; 32],
}

/// Contract-address wrapper. Mirrors upstream
/// `ContractAddressDescriptor`'s value shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContractAddress {
    pub bytes: [u8; 32],
}

/// Shielded coin descriptor. Mirrors upstream
/// `ShieldedCoinInfoDescriptor`'s value shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedCoinInfo {
    pub nonce: [u8; 32],
    pub color: [u8; 32],
    pub value: u128,
}

/// Recipient of a coin produced by a circuit. Mirrors upstream
/// `Recipient`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipient {
    pub is_left: bool,
    pub left: ZswapCoinPublicKey,
    pub right: ContractAddress,
}

/// Mirrors upstream `ShieldedCoinRecipientDescriptor`'s value shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShieldedCoinRecipient {
    pub is_left: bool,
    pub left: ZswapCoinPublicKey,
    pub right: ContractAddress,
}
