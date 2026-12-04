//! The Midnight ledger crates moonproof builds against, re-exported
//! under names without a version, so a ledger upgrade is a change to
//! this crate and its pins rather than to every caller.
//!
//! ```ignore
//! use moonproof_ledger::{ledger, zswap, base_crypto};
//! ```

pub use midnight_base_crypto as base_crypto;
pub use midnight_coin_structure as coin_structure;
pub use midnight_ledger as ledger;
pub use midnight_onchain_runtime as onchain_runtime;
pub use midnight_storage as storage;
pub use midnight_transient_crypto as transient_crypto;
pub use midnight_zswap as zswap;

/// transient-crypto 2.x, which the built-in zswap and dust circuits
/// (ZKIR v2, minor 0) still prove with. Named so the prover can cache
/// their `ParamsProver` and `ProverKey` handles directly instead of
/// re-serializing them through ZKIR v2's bridge on every proof.
pub use midnight_transient_crypto_old as transient_crypto_old;
/// ZKIR v2: the built-in circuits and contracts whose key sits in an
/// operation's `v2` slot.
pub use midnight_zkir_v2 as zkir_v2;
/// ZKIR v3: what current Compact emits.
pub use midnight_zkir_v3 as zkir_v3;

pub mod foreign_curve;

/// `midnight-serialize`, with `tagged_deserialize` decoding the way the
/// ledger's own client libraries do.
pub mod serialize {
    pub use midnight_serialize::*;

    /// Decode a tagged value, accepting the short Merkle-Patricia
    /// extension chains an ordinary contract map write can leave behind
    /// (ledger 9.1.0.2, midnight-ledger #856). The ledger's JS client
    /// decodes everything under this flag; storage forbids it only for
    /// code that validates data for consensus, which moonproof never
    /// does.
    pub fn tagged_deserialize<T: Deserializable + Tagged>(
        reader: impl std::io::Read,
    ) -> std::io::Result<T> {
        crate::storage::merkle_patricia_trie::ALLOW_SHORT_EXTENSION_CHAINS
            .set(&(), || midnight_serialize::tagged_deserialize(reader))
    }
}

/// The ledger generation this build speaks, as `moonproof version` and
/// profile snapshots report it.
pub const GENERATION: &str = "ledger9";

/// The lowest protocol version a chain reports once it runs ledger 9:
/// midnight-node 2.x reports its runtime version scaled, from
/// `2_000_000`, where the 1.x line stayed below. Measured upstream
/// (midnight-wallet's `V9NativeForkVersion`). Anything older is
/// ledger-8 encoded, which this build cannot decode.
pub const LEDGER_9_PROTOCOL_VERSION: u32 = 2_000_000;

/// The in-memory storage backend every moonproof call site uses.
/// Spelled once here so a storage-backend change is one edit.
pub type Db = storage::db::InMemoryDB;

/// The deployed verifier key of `op`, tagged-serialized: the `v3` slot
/// if it holds one, else the `v2` slot. That is what the ledger's JS
/// `ContractOperation.verifierKey` returns, so a digest of these bytes
/// agrees with one taken in JS. Upstream's `ContractOperation::latest`
/// does not fall back to `v2`.
#[must_use]
pub fn operation_verifier_key_bytes(
    op: &onchain_runtime::state::ContractOperation,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if let Some(vk) = &op.v3 {
        serialize::tagged_serialize(vk, &mut out).ok()?;
    } else {
        serialize::tagged_serialize(op.v2.as_ref()?, &mut out).ok()?;
    }
    Some(out)
}

/// Wrap a verifier key in the versioned form a maintenance
/// verifier-key insert carries.
///
/// A transient-crypto 3.x key lives in an operation's `v3` slot, which
/// the maintenance enums call `V4`; `V3` names the older `v2` slot.
#[must_use]
pub fn versioned_verifier_key(
    vk: transient_crypto::proofs::VerifierKey,
) -> ledger::structure::ContractOperationVersionedVerifierKey {
    ledger::structure::ContractOperationVersionedVerifierKey::V4(vk)
}

/// The version a maintenance `VerifierKeyRemove` names to empty the
/// slot [`versioned_verifier_key`] fills. Naming `V3` instead removes
/// from the `v2` slot, empty for any key moonproof installs, and fails
/// with `VerifierKeyNotFound`.
#[must_use]
pub fn contract_operation_version() -> ledger::structure::ContractOperationVersion {
    ledger::structure::ContractOperationVersion::V4
}

/// Whether `op` holds a key in the slot [`contract_operation_version`]
/// names.
#[must_use]
pub fn has_installed_verifier_key(op: &onchain_runtime::state::ContractOperation) -> bool {
    op.v3.is_some()
}

/// `op` as a maintenance `VerifierKeyInsert` (`Some`) or
/// `VerifierKeyRemove` (`None`) leaves it.
#[must_use]
pub fn with_installed_verifier_key(
    op: &onchain_runtime::state::ContractOperation,
    vk: Option<transient_crypto::proofs::VerifierKey>,
) -> onchain_runtime::state::ContractOperation {
    let mut next = op.clone();
    next.v3 = vk;
    next
}

/// The signature scheme a transaction is signed under: an enum over
/// schnorr and ECDSA, which is what lets a maintenance authority be an
/// ECDSA key. `SigningKey::sign` and `SigningKey::verifying_key` come
/// from upstream; verification goes through [`signatures::verify`]
/// because upstream keeps `SignatureVerifyingKey::verify` private.
pub mod signatures {
    pub use super::ledger::structure::{
        Signature, SignatureVerifyingKey as VerifyingKey, SigningKey,
    };

    use rand::{CryptoRng, Rng};

    /// Parse a schnorr signing key from its 32 raw bytes.
    pub fn schnorr_signing_key(bytes: &[u8]) -> Result<SigningKey, Box<dyn std::error::Error>> {
        super::base_crypto::schnorr::SigningKey::from_bytes(bytes).map(SigningKey::Schnorr)
    }

    /// Draw a fresh schnorr signing key.
    pub fn sample_signing_key<R: Rng + CryptoRng>(rng: R) -> SigningKey {
        SigningKey::Schnorr(super::base_crypto::schnorr::SigningKey::sample(rng))
    }

    /// The key type a contract's maintenance committee holds: its own
    /// scheme enum, distinct from the transaction one.
    pub type MaintenanceVerifyingKey =
        super::onchain_runtime::state::ContractMaintenanceVerifyingKey;

    /// The key that names `sk` on a contract's maintenance committee.
    /// Upstream has no conversion between the two scheme enums.
    #[must_use]
    pub fn maintenance_verifying_key(sk: &SigningKey) -> MaintenanceVerifyingKey {
        match sk {
            SigningKey::Schnorr(k) => MaintenanceVerifyingKey::Schnorr(k.verifying_key()),
            SigningKey::ECDSA(k) => MaintenanceVerifyingKey::ECDSA(k.verifying_key()),
        }
    }

    /// A signature scheme, spelled as the dapp-connector API's
    /// `Signature.scheme` spells it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SignatureScheme {
        SchnorrBip340,
        EcdsaSecp256k1Sha256,
    }

    impl SignatureScheme {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::SchnorrBip340 => "schnorr_bip340",
                Self::EcdsaSecp256k1Sha256 => "ecdsa_secp256k1_sha256",
            }
        }

        #[must_use]
        pub fn parse(name: &str) -> Option<Self> {
            match name {
                "schnorr_bip340" => Some(Self::SchnorrBip340),
                "ecdsa_secp256k1_sha256" => Some(Self::EcdsaSecp256k1Sha256),
                _ => None,
            }
        }
    }

    fn de_exact<T: super::serialize::Deserializable>(bytes: &[u8]) -> std::io::Result<T> {
        let mut rest = bytes;
        let value = T::deserialize(&mut rest, 0)?;
        if !rest.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} trailing bytes", rest.len()),
            ));
        }
        Ok(value)
    }

    /// Verify a bare-encoded signature (see [`RawSignature`]) over `msg`.
    pub fn verify_raw(
        scheme: SignatureScheme,
        verifying_key: &[u8],
        msg: &[u8],
        signature: &[u8],
    ) -> std::io::Result<bool> {
        use super::base_crypto::{ecdsa, schnorr};
        Ok(match scheme {
            SignatureScheme::SchnorrBip340 => de_exact::<schnorr::VerifyingKey>(verifying_key)?
                .verify(msg, &de_exact::<schnorr::Signature>(signature)?),
            SignatureScheme::EcdsaSecp256k1Sha256 => {
                de_exact::<ecdsa::VerifyingKey>(verifying_key)?
                    .verify(msg, &de_exact::<ecdsa::Signature>(signature)?)
            }
        })
    }

    /// A signature over raw bytes with the bare scheme encodings: a
    /// 64-byte `r || s` signature, and a 32-byte x-only (schnorr) or
    /// 33-byte SEC1-compressed (ECDSA) verifying key. Ledger 9's
    /// serialization of its scheme enums adds framing a verifier outside
    /// the ledger does not expect.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RawSignature {
        pub scheme: SignatureScheme,
        pub signature: Vec<u8>,
        pub verifying_key: Vec<u8>,
    }

    fn ser(value: &impl super::serialize::Serializable) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new();
        value.serialize(&mut out)?;
        Ok(out)
    }

    /// Sign `msg` with `sk`. Upstream offers raw signing only in its
    /// wasm bindings (`signData`).
    pub fn sign_raw<R: Rng + CryptoRng>(
        sk: &SigningKey,
        rng: &mut R,
        msg: &[u8],
    ) -> std::io::Result<RawSignature> {
        Ok(match sk {
            SigningKey::Schnorr(k) => RawSignature {
                scheme: SignatureScheme::SchnorrBip340,
                signature: ser(&k.sign(rng, msg))?,
                verifying_key: ser(&k.verifying_key())?,
            },
            SigningKey::ECDSA(k) => RawSignature {
                scheme: SignatureScheme::EcdsaSecp256k1Sha256,
                signature: ser(&k.sign(msg))?,
                verifying_key: ser(&k.verifying_key())?,
            },
        })
    }

    /// Where `sk`'s key sits on `committee`, if at all.
    #[must_use]
    pub fn committee_position(
        committee: &[MaintenanceVerifyingKey],
        sk: &SigningKey,
    ) -> Option<usize> {
        let mine = maintenance_verifying_key(sk);
        committee.iter().position(|vk| vk == &mine)
    }

    /// Verify `sig` over `msg`.
    #[must_use]
    pub fn verify(vk: &VerifyingKey, msg: &[u8], sig: &Signature) -> bool {
        use super::ledger::structure::SignatureKind;
        <Signature as SignatureKind<super::Db>>::signature_verify::<()>(msg, vk.clone(), sig)
    }
}
