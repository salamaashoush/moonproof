//! Which Midnight ledger generation moonproof builds against.
//!
//! Ledger 8 and ledger 9 are separate crate graphs — `midnight-ledger`
//! and `midnight-ledger-v9`, plus five sibling crates that went
//! semver-major between them. Both resolve in one dependency graph;
//! this crate picks one and re-exports it under names that don't carry
//! a generation, so the rest of the workspace never spells a versioned
//! package.
//!
//! ```ignore
//! use moonproof_ledger::{ledger, zswap, base_crypto};
//! ```
//!
//! `ledger9` is the default because every live network has run it since
//! the November 2026 hard fork. `ledger8` is the explicit opt-in for the
//! pre-fork generation, and it wins when both are enabled: cargo unifies
//! features, so a default can never be switched off from below, and
//! `--all-features` stays coherent.
//!
//! Where the two generations diverge in *behaviour* rather than in
//! types, branch on [`ERA`] rather than on a `cfg`, so the divergence
//! stays visible to both compilations.

#[cfg(not(any(feature = "ledger8", feature = "ledger9")))]
compile_error!("moonproof-ledger needs one of `ledger8` / `ledger9`; the default is `ledger9`");

/// Which ledger generation this build targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LedgerEra {
    /// Ledger 8 — pre-fork history on mainnet and preprod.
    V8,
    /// Ledger 9 — every live network since the November 2026 hard fork.
    V9,
}

impl LedgerEra {
    /// Wire name used by the harness, the node's `CFG_PRESET` and the
    /// indexer's protocol-version reporting.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V8 => "ledger8",
            Self::V9 => "ledger9",
        }
    }
}

impl std::fmt::Display for LedgerEra {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(not(feature = "ledger8"))]
mod selected {
    pub use midnight_coin_structure_9 as coin_structure;
    pub use midnight_ledger_9 as ledger;
    pub use midnight_onchain_runtime_9 as onchain_runtime;
    pub use midnight_storage_9 as storage;
    pub use midnight_transient_crypto_9 as transient_crypto;
    pub use midnight_zswap_9 as zswap;

    /// Legacy transient-crypto 2.x used by `midnight-zkir` 2.2's v1
    /// (`IrMinorVersion::V0 | V1`) built-in Dust/ZSwap proving bridge.
    /// Re-exported so `moonproof-prover` can cache v1 `ParamsProver` and
    /// `ProverKey` handles directly instead of re-serializing them through
    /// `V1Params` on every proof.
    pub use midnight_transient_crypto_8 as transient_crypto_v1;

    pub const ERA: super::LedgerEra = super::LedgerEra::V9;
}

#[cfg(feature = "ledger8")]
mod selected {
    pub use midnight_coin_structure_8 as coin_structure;
    pub use midnight_ledger_8 as ledger;
    pub use midnight_onchain_runtime_8 as onchain_runtime;
    pub use midnight_storage_8 as storage;
    pub use midnight_transient_crypto_8 as transient_crypto;
    pub use midnight_zswap_8 as zswap;

    pub const ERA: super::LedgerEra = super::LedgerEra::V8;
}

pub use selected::{
    coin_structure, ledger, onchain_runtime, storage, transient_crypto, zswap, ERA,
};

#[cfg(not(feature = "ledger8"))]
pub use selected::transient_crypto_v1;

/// ZKIR v3 crate — available whenever the `ledger9` feature is enabled
/// (including mixed workspace builds where `--features moonproof-cli/ledger8`
/// unifies `ledger8` on top of default `ledger9` for standalone crates like
/// `moonproof-playground-wasm`).
#[cfg(feature = "ledger9")]
pub use midnight_zkir_v3 as zkir_v3;

/// The most operations one contract may hold, or `None` where the
/// generation sets no cap. Ledger 9 refuses a deploy over it
/// (`TooManyOperations`, node error 146) and a maintenance update that
/// grows a contract past it (node error 252).
#[cfg(not(feature = "ledger8"))]
pub const MAX_CONTRACT_OPERATIONS: Option<u64> =
    Some(selected::ledger::structure::MAX_CONTRACT_OPERATIONS);

/// See the ledger-9 definition.
#[cfg(feature = "ledger8")]
pub const MAX_CONTRACT_OPERATIONS: Option<u64> = None;

/// The lowest protocol version a chain reports once it runs ledger 9:
/// midnight-node 2.x reports its runtime version scaled, from
/// `2_000_000`, where the 1.x line stayed below. Measured upstream
/// (midnight-wallet's `V9NativeForkVersion`).
pub const LEDGER_9_PROTOCOL_VERSION: u32 = 2_000_000;

pub mod foreign_curve;

/// Whether this build can prove ZKIR v3 circuits. False on ledger 8,
/// which has no ZKIR v3 in its stack.
pub const HAS_ZKIR_V3: bool = cfg!(not(feature = "ledger8"));

// Same version serves both generations.
pub use midnight_base_crypto as base_crypto;
pub use midnight_serialize as serialize;
pub use midnight_zkir as zkir;

/// The in-memory storage backend every moonproof call site uses.
/// Spelled once here so a storage-backend change is one edit.
pub type Db = storage::db::InMemoryDB;

/// The payload a `GatherEvent::Log` carries.
///
/// Ledger 8 logs a bare `StateValue`. Ledger 9 wraps it in a
/// `VersionedLogItem`, which also carries the emitting event's version
/// and type — the MIP-0002 shape, modelled at the ledger layer rather
/// than reconstructed by the caller. [`log_item_state`] projects out the
/// state value both generations agree on.
#[cfg(not(feature = "ledger8"))]
pub type VmLogItem = onchain_runtime::ops::VersionedLogItem<Db>;

/// See [`VmLogItem`].
#[cfg(feature = "ledger8")]
pub type VmLogItem = onchain_runtime::state::StateValue<Db>;

/// The logged state value, whichever shape the generation wraps it in.
#[cfg(not(feature = "ledger8"))]
#[must_use]
pub fn log_item_state(item: &VmLogItem) -> &onchain_runtime::state::StateValue<Db> {
    &item.data
}

/// See [`log_item_state`].
#[cfg(feature = "ledger8")]
#[must_use]
pub fn log_item_state(item: &VmLogItem) -> &onchain_runtime::state::StateValue<Db> {
    item
}

/// Build a [`onchain_runtime::state::ContractOperation`] holding just a
/// verifier key.
///
/// Ledger 9 splits the operation into a v2 key, a v3 key and the IR
/// that produced them, so its constructor takes the IR as a second
/// argument. A key deserialized from a contract's `keys/` directory
/// carries no IR alongside it, so both generations get the same
/// one-argument call here.
#[must_use]
pub fn contract_operation(
    vk: Option<transient_crypto::proofs::VerifierKey>,
) -> onchain_runtime::state::ContractOperation {
    #[cfg(not(feature = "ledger8"))]
    {
        onchain_runtime::state::ContractOperation::new(vk, None)
    }
    #[cfg(feature = "ledger8")]
    {
        onchain_runtime::state::ContractOperation::new(vk)
    }
}

/// The deployed verifier key of `op`, tagged-serialized: the latest
/// slot that holds one (ledger 9's `v3`, else its zk-stdlib-v1 `v2`),
/// matching what the ledger's JS `ContractOperation.verifierKey`
/// returns, so a digest of these bytes agrees with one taken in JS.
#[must_use]
pub fn operation_verifier_key_bytes(
    op: &onchain_runtime::state::ContractOperation,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    #[cfg(not(feature = "ledger8"))]
    {
        if let Some(vk) = &op.v3 {
            serialize::tagged_serialize(vk, &mut out).ok()?;
        } else {
            serialize::tagged_serialize(op.v2.as_ref()?, &mut out).ok()?;
        }
    }
    #[cfg(feature = "ledger8")]
    {
        serialize::tagged_serialize(op.v2.as_ref()?, &mut out).ok()?;
    }
    Some(out)
}

/// Top up the reserve pool — the first half of seeding NIGHT at
/// genesis.
///
/// `SystemTransaction::DistributeReserve` is a tuple variant on ledger
/// 8 and a struct variant on ledger 9.
#[must_use]
pub fn system_distribute_reserve(amount: u128) -> ledger::structure::SystemTransaction {
    #[cfg(not(feature = "ledger8"))]
    {
        ledger::structure::SystemTransaction::DistributeReserve { amount }
    }
    #[cfg(feature = "ledger8")]
    {
        ledger::structure::SystemTransaction::DistributeReserve(amount)
    }
}

/// Wrap a verifier key in the versioned form a maintenance
/// verifier-key insert carries.
///
/// Ledger 8 has one live variant, `V3`. Ledger 9 added `V4` for the
/// zk-stdlib-v2 key and re-pointed `V3` at the older zk-stdlib-v1 one,
/// so the same key lands under a different variant name depending on
/// the generation.
#[must_use]
pub fn versioned_verifier_key(
    vk: transient_crypto::proofs::VerifierKey,
) -> ledger::structure::ContractOperationVersionedVerifierKey {
    #[cfg(not(feature = "ledger8"))]
    {
        ledger::structure::ContractOperationVersionedVerifierKey::V4(vk)
    }
    #[cfg(feature = "ledger8")]
    {
        ledger::structure::ContractOperationVersionedVerifierKey::V3(vk)
    }
}

/// Whether `op` holds a key in the slot [`contract_operation_version`]
/// names: the one a maintenance `VerifierKeyRemove` empties.
#[must_use]
pub fn has_installed_verifier_key(op: &onchain_runtime::state::ContractOperation) -> bool {
    #[cfg(not(feature = "ledger8"))]
    {
        op.v3.is_some()
    }
    #[cfg(feature = "ledger8")]
    {
        op.v2.is_some()
    }
}

/// `op` with the slot [`contract_operation_version`] names set to `vk`,
/// as a maintenance `VerifierKeyInsert` (`Some`) or `VerifierKeyRemove`
/// (`None`) leaves it.
#[must_use]
pub fn with_installed_verifier_key(
    op: &onchain_runtime::state::ContractOperation,
    vk: Option<transient_crypto::proofs::VerifierKey>,
) -> onchain_runtime::state::ContractOperation {
    let mut next = op.clone();
    #[cfg(not(feature = "ledger8"))]
    {
        next.v3 = vk;
    }
    #[cfg(feature = "ledger8")]
    {
        next.v2 = vk;
    }
    next
}

/// The version slot [`contract_operation`] and [`versioned_verifier_key`]
/// put a key in, which a maintenance `VerifierKeyRemove` has to name.
///
/// Ledger 9 stores a zk-stdlib-v2 key in the operation's `v3` field,
/// which `V4` names; `V3` names the zk-stdlib-v1 slot, empty for any
/// key moonproof installs, and removing from it fails with
/// `VerifierKeyNotFound`. Ledger 8 has the one slot.
#[must_use]
pub fn contract_operation_version() -> ledger::structure::ContractOperationVersion {
    #[cfg(not(feature = "ledger8"))]
    {
        ledger::structure::ContractOperationVersion::V4
    }
    #[cfg(feature = "ledger8")]
    {
        ledger::structure::ContractOperationVersion::V3
    }
}

/// Roll a zswap chain state forward to `tblock`, the view that
/// anchoring a contract-owned input needs.
///
/// Ledger 9 made the past-root retention window an explicit argument
/// instead of a fixed internal constant; a root outside the window can
/// no longer anchor an input. Passing the ledger's own default keeps
/// both generations anchoring against the same window.
///
/// The returned `State` is already `#[must_use]`, so this one is not.
pub fn zswap_post_block_update(
    state: &zswap::ledger::State<Db>,
    tblock: base_crypto::time::Timestamp,
) -> zswap::ledger::State<Db> {
    #[cfg(not(feature = "ledger8"))]
    {
        state.post_block_update(tblock, ledger::structure::INITIAL_PARAMETERS.global_ttl)
    }
    #[cfg(feature = "ledger8")]
    {
        state.post_block_update(tblock)
    }
}

/// The signature scheme a transaction is signed under.
///
/// The two generations disagree on both shape and location. Ledger 8 is
/// schnorr-only and spells these in `base-crypto`. Ledger 9 makes each
/// one an enum over schnorr and ECDSA — supporting ECDSA maintenance
/// authorities — and moves them into the ledger crate. Importing from
/// here keeps call sites off both spellings.
///
/// `SigningKey::sign` and `VerifyingKey::verify` are the operations
/// that survive the change; construction differs, so build keys through
/// [`signatures::schnorr_signing_key`].
pub mod signatures {
    #[cfg(not(feature = "ledger8"))]
    pub use super::ledger::structure::{
        Signature, SignatureVerifyingKey as VerifyingKey, SigningKey,
    };

    #[cfg(feature = "ledger8")]
    pub use super::base_crypto::signatures::{Signature, SigningKey, VerifyingKey};

    use rand::{CryptoRng, Rng};

    /// Parse a schnorr signing key from its 32 raw bytes — the scheme
    /// both generations support, and the only one ledger 8 has.
    #[cfg(not(feature = "ledger8"))]
    pub fn schnorr_signing_key(bytes: &[u8]) -> Result<SigningKey, Box<dyn std::error::Error>> {
        super::base_crypto::schnorr::SigningKey::from_bytes(bytes).map(SigningKey::Schnorr)
    }

    #[cfg(feature = "ledger8")]
    pub fn schnorr_signing_key(bytes: &[u8]) -> Result<SigningKey, Box<dyn std::error::Error>> {
        SigningKey::from_bytes(bytes)
    }

    /// Draw a fresh schnorr signing key.
    #[cfg(not(feature = "ledger8"))]
    pub fn sample_signing_key<R: Rng + CryptoRng>(rng: R) -> SigningKey {
        SigningKey::Schnorr(super::base_crypto::schnorr::SigningKey::sample(rng))
    }

    #[cfg(feature = "ledger8")]
    pub fn sample_signing_key<R: Rng + CryptoRng>(rng: R) -> SigningKey {
        SigningKey::sample(rng)
    }

    /// The key type a contract's maintenance committee holds. Ledger 9
    /// gives the committee its own scheme enum; ledger 8 reuses the
    /// transaction verifying key.
    #[cfg(not(feature = "ledger8"))]
    pub type MaintenanceVerifyingKey =
        super::onchain_runtime::state::ContractMaintenanceVerifyingKey;

    #[cfg(feature = "ledger8")]
    pub type MaintenanceVerifyingKey = VerifyingKey;

    /// The key that names `sk` on a contract's maintenance committee.
    ///
    /// Ledger 8's committee holds plain verifying keys. Ledger 9 gives
    /// the committee its own scheme enum, distinct from the one used
    /// for transaction signatures, so an ECDSA authority can be
    /// expressed.
    #[cfg(not(feature = "ledger8"))]
    #[must_use]
    pub fn maintenance_verifying_key(sk: &SigningKey) -> MaintenanceVerifyingKey {
        match sk {
            SigningKey::Schnorr(k) => MaintenanceVerifyingKey::Schnorr(k.verifying_key()),
            SigningKey::ECDSA(k) => MaintenanceVerifyingKey::ECDSA(k.verifying_key()),
        }
    }

    #[cfg(feature = "ledger8")]
    #[must_use]
    pub fn maintenance_verifying_key(sk: &SigningKey) -> MaintenanceVerifyingKey {
        sk.verifying_key()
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
    /// Both schemes live in the base-crypto version the generations
    /// share.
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

    /// Sign `msg` with `sk`.
    #[cfg(not(feature = "ledger8"))]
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

    /// Sign `msg` with `sk`.
    #[cfg(feature = "ledger8")]
    pub fn sign_raw<R: Rng + CryptoRng>(
        sk: &SigningKey,
        rng: &mut R,
        msg: &[u8],
    ) -> std::io::Result<RawSignature> {
        Ok(RawSignature {
            scheme: SignatureScheme::SchnorrBip340,
            signature: ser(&sk.sign(rng, msg))?,
            verifying_key: ser(&sk.verifying_key())?,
        })
    }

    /// Where `sk`'s key sits on `committee`, if at all.
    ///
    /// Committee entries and transaction verifying keys are the same
    /// type on ledger 8 and two distinct scheme enums on ledger 9, so
    /// the comparison belongs here rather than at the call site.
    #[must_use]
    pub fn committee_position(
        committee: &[MaintenanceVerifyingKey],
        sk: &SigningKey,
    ) -> Option<usize> {
        let mine = maintenance_verifying_key(sk);
        committee.iter().position(|vk| vk == &mine)
    }

    /// Verify `sig` over `msg`.
    ///
    /// Ledger 8 exposes this on the verifying key. Ledger 9 makes that
    /// method private and routes verification through the
    /// `SignatureKind` trait instead, since the key and the signature
    /// have to agree on a scheme.
    #[cfg(not(feature = "ledger8"))]
    #[must_use]
    pub fn verify(vk: &VerifyingKey, msg: &[u8], sig: &Signature) -> bool {
        use super::ledger::structure::SignatureKind;
        <Signature as SignatureKind<super::Db>>::signature_verify::<()>(msg, vk.clone(), sig)
    }

    #[cfg(feature = "ledger8")]
    #[must_use]
    pub fn verify(vk: &VerifyingKey, msg: &[u8], sig: &Signature) -> bool {
        vk.verify(msg, sig)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn era_matches_the_enabled_feature() {
        if cfg!(feature = "ledger8") {
            assert_eq!(ERA, LedgerEra::V8);
        } else {
            assert_eq!(ERA, LedgerEra::V9);
        }
    }

    #[test]
    fn era_renders_its_feature_name() {
        assert_eq!(LedgerEra::V8.to_string(), "ledger8");
        assert_eq!(LedgerEra::V9.to_string(), "ledger9");
    }
}
