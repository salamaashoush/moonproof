//! Versioned proof types compatible with the official Midnight proof server.
//!
//! The Midnight SDK sends `ProofPreimageVersioned` (not bare `ProofPreimage`)
//! and expects `ProofVersioned` (not bare `Proof`) in responses.
//! These wrappers implement the same tagged serialization format.

use std::borrow::Cow;
use std::io::{Read, Write};
use std::sync::Arc;

use moonproof_ledger::serialize::{Deserializable, Serializable, Tagged};
use moonproof_ledger::transient_crypto::proofs::{Proof, ProofPreimage};

/// Versioned proof preimage — matches the official `ProofPreimageVersioned`.
///
/// Tag: `"proof-preimage-versioned"`
/// Discriminant: 0 = invalid (V1, rejected), 1 = V2
#[derive(Clone, Debug)]
pub enum ProofPreimageVersioned {
    V2(Arc<ProofPreimage>),
}

impl Serializable for ProofPreimageVersioned {
    fn serialize(&self, writer: &mut impl Write) -> std::io::Result<()> {
        match self {
            ProofPreimageVersioned::V2(preimage) => {
                Serializable::serialize(&1u8, writer)?;
                preimage.serialize(writer)
            }
        }
    }

    fn serialized_size(&self) -> usize {
        match self {
            ProofPreimageVersioned::V2(preimage) => preimage.serialized_size() + 1,
        }
    }
}

impl Deserializable for ProofPreimageVersioned {
    fn deserialize(reader: &mut impl Read, recursion_depth: u32) -> std::io::Result<Self> {
        let discrim: u8 = Deserializable::deserialize(reader, recursion_depth)?;
        match discrim {
            0 => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid old discriminant for ProofPreimageVersioned: {discrim}"),
            )),
            1 => Ok(ProofPreimageVersioned::V2(Arc::new(
                ProofPreimage::deserialize(reader, recursion_depth)?,
            ))),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown discriminant for ProofPreimageVersioned: {discrim}"),
            )),
        }
    }
}

impl Tagged for ProofPreimageVersioned {
    fn tag() -> Cow<'static, str> {
        "proof-preimage-versioned".into()
    }
    fn tag_unique_factor() -> String {
        format!("[[],{}]", ProofPreimage::tag())
    }
}

impl ProofPreimageVersioned {
    /// Get the inner `ProofPreimage` reference.
    pub fn inner(&self) -> &ProofPreimage {
        match self {
            ProofPreimageVersioned::V2(ppi) => ppi,
        }
    }

    /// Get the key location from the inner preimage.
    pub fn key_location(&self) -> &moonproof_ledger::transient_crypto::proofs::KeyLocation {
        match self {
            ProofPreimageVersioned::V2(ppi) => &ppi.key_location,
        }
    }
}

/// Versioned proof — matches the official `ProofVersioned`.
///
/// Tag: `"proof-versioned"`
/// Discriminant: 0 = invalid (V1, rejected), 1 = V2
#[derive(Clone, Debug)]
pub enum ProofVersioned {
    V2(Proof),
}

impl Serializable for ProofVersioned {
    fn serialize(&self, writer: &mut impl Write) -> std::io::Result<()> {
        match self {
            ProofVersioned::V2(proof) => {
                Serializable::serialize(&1u8, writer)?;
                proof.serialize(writer)
            }
        }
    }

    fn serialized_size(&self) -> usize {
        match self {
            ProofVersioned::V2(proof) => proof.serialized_size() + 1,
        }
    }
}

impl Deserializable for ProofVersioned {
    fn deserialize(reader: &mut impl Read, recursion_depth: u32) -> std::io::Result<Self> {
        let discrim: u8 = Deserializable::deserialize(reader, recursion_depth)?;
        match discrim {
            0 => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid old discriminant for ProofVersioned: {discrim}"),
            )),
            1 => Ok(ProofVersioned::V2(Proof::deserialize(
                reader,
                recursion_depth,
            )?)),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown discriminant for ProofVersioned: {discrim}"),
            )),
        }
    }
}

impl Tagged for ProofVersioned {
    fn tag() -> Cow<'static, str> {
        "proof-versioned".into()
    }
    fn tag_unique_factor() -> String {
        format!("[[],{}]", Proof::tag())
    }
}
