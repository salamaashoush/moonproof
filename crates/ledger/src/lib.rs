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
//! `ledger8` is the default because it is the only generation any live
//! network runs. Build the other side with
//! `--no-default-features --features ledger9`; with both enabled ledger
//! 9 wins, so `--all-features` stays coherent.
//!
//! Where the two generations diverge in *behaviour* rather than in
//! types, branch on [`ERA`] rather than on a `cfg`, so the divergence
//! stays visible to both compilations.

#[cfg(not(any(feature = "ledger8", feature = "ledger9")))]
compile_error!(
    "moonproof-ledger needs one of `ledger8` / `ledger9`; the workspace default is `ledger8`"
);

/// Which ledger generation this build targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LedgerEra {
    /// Ledger 8 — mainnet, preview and preprod.
    V8,
    /// Ledger 9 — release candidate, no live network yet.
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

#[cfg(feature = "ledger9")]
mod selected {
    pub use midnight_coin_structure_9 as coin_structure;
    pub use midnight_ledger_9 as ledger;
    pub use midnight_onchain_runtime_9 as onchain_runtime;
    pub use midnight_transient_crypto_9 as transient_crypto;
    pub use midnight_zswap_9 as zswap;

    /// ZKIR v3 is built against transient-crypto 3.x and no ledger-8
    /// release references it, so it exists on this side only.
    pub use midnight_zkir_v3 as zkir_v3;

    pub const ERA: super::LedgerEra = super::LedgerEra::V9;
}

#[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
mod selected {
    pub use midnight_coin_structure_8 as coin_structure;
    pub use midnight_ledger_8 as ledger;
    pub use midnight_onchain_runtime_8 as onchain_runtime;
    pub use midnight_transient_crypto_8 as transient_crypto;
    pub use midnight_zswap_8 as zswap;

    pub const ERA: super::LedgerEra = super::LedgerEra::V8;
}

pub use selected::{coin_structure, ledger, onchain_runtime, transient_crypto, zswap, ERA};

#[cfg(feature = "ledger9")]
pub use selected::zkir_v3;

/// Whether this build can prove ZKIR v3 circuits. False on ledger 8,
/// which has no ZKIR v3 in its stack.
pub const HAS_ZKIR_V3: bool = cfg!(feature = "ledger9");

// Same version serves both generations.
pub use midnight_base_crypto as base_crypto;
pub use midnight_serialize as serialize;
pub use midnight_storage as storage;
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
#[cfg(feature = "ledger9")]
pub type VmLogItem = onchain_runtime::ops::VersionedLogItem<Db>;

/// See [`VmLogItem`].
#[cfg(not(feature = "ledger9"))]
pub type VmLogItem = onchain_runtime::state::StateValue<Db>;

/// The logged state value, whichever shape the generation wraps it in.
#[cfg(feature = "ledger9")]
#[must_use]
pub fn log_item_state(item: &VmLogItem) -> &onchain_runtime::state::StateValue<Db> {
    &item.data
}

/// See [`log_item_state`].
#[cfg(not(feature = "ledger9"))]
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
    #[cfg(feature = "ledger9")]
    {
        onchain_runtime::state::ContractOperation::new(vk, None)
    }
    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    {
        onchain_runtime::state::ContractOperation::new(vk)
    }
}

/// Top up the reserve pool — the first half of seeding NIGHT at
/// genesis.
///
/// `SystemTransaction::DistributeReserve` is a tuple variant on ledger
/// 8 and a struct variant on ledger 9.
#[must_use]
pub fn system_distribute_reserve(amount: u128) -> ledger::structure::SystemTransaction {
    #[cfg(feature = "ledger9")]
    {
        ledger::structure::SystemTransaction::DistributeReserve { amount }
    }
    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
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
    #[cfg(feature = "ledger9")]
    {
        ledger::structure::ContractOperationVersionedVerifierKey::V4(vk)
    }
    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    {
        ledger::structure::ContractOperationVersionedVerifierKey::V3(vk)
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
    #[cfg(feature = "ledger9")]
    {
        state.post_block_update(tblock, ledger::structure::INITIAL_PARAMETERS.global_ttl)
    }
    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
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
    #[cfg(feature = "ledger9")]
    pub use super::ledger::structure::{
        Signature, SignatureVerifyingKey as VerifyingKey, SigningKey,
    };

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    pub use super::base_crypto::signatures::{Signature, SigningKey, VerifyingKey};

    use rand::{CryptoRng, Rng};

    /// Parse a schnorr signing key from its 32 raw bytes — the scheme
    /// both generations support, and the only one ledger 8 has.
    #[cfg(feature = "ledger9")]
    pub fn schnorr_signing_key(bytes: &[u8]) -> Result<SigningKey, Box<dyn std::error::Error>> {
        super::base_crypto::schnorr::SigningKey::from_bytes(bytes).map(SigningKey::Schnorr)
    }

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    pub fn schnorr_signing_key(bytes: &[u8]) -> Result<SigningKey, Box<dyn std::error::Error>> {
        SigningKey::from_bytes(bytes)
    }

    /// Draw a fresh schnorr signing key.
    #[cfg(feature = "ledger9")]
    pub fn sample_signing_key<R: Rng + CryptoRng>(rng: R) -> SigningKey {
        SigningKey::Schnorr(super::base_crypto::schnorr::SigningKey::sample(rng))
    }

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    pub fn sample_signing_key<R: Rng + CryptoRng>(rng: R) -> SigningKey {
        SigningKey::sample(rng)
    }

    /// The key type a contract's maintenance committee holds. Ledger 9
    /// gives the committee its own scheme enum; ledger 8 reuses the
    /// transaction verifying key.
    #[cfg(feature = "ledger9")]
    pub type MaintenanceVerifyingKey =
        super::onchain_runtime::state::ContractMaintenanceVerifyingKey;

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    pub type MaintenanceVerifyingKey = VerifyingKey;

    /// The key that names `sk` on a contract's maintenance committee.
    ///
    /// Ledger 8's committee holds plain verifying keys. Ledger 9 gives
    /// the committee its own scheme enum, distinct from the one used
    /// for transaction signatures, so an ECDSA authority can be
    /// expressed.
    #[cfg(feature = "ledger9")]
    #[must_use]
    pub fn maintenance_verifying_key(sk: &SigningKey) -> MaintenanceVerifyingKey {
        match sk {
            SigningKey::Schnorr(k) => MaintenanceVerifyingKey::Schnorr(k.verifying_key()),
            SigningKey::ECDSA(k) => MaintenanceVerifyingKey::ECDSA(k.verifying_key()),
        }
    }

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
    #[must_use]
    pub fn maintenance_verifying_key(sk: &SigningKey) -> MaintenanceVerifyingKey {
        sk.verifying_key()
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
    #[cfg(feature = "ledger9")]
    #[must_use]
    pub fn verify(vk: &VerifyingKey, msg: &[u8], sig: &Signature) -> bool {
        use super::ledger::structure::SignatureKind;
        <Signature as SignatureKind<super::Db>>::signature_verify::<()>(msg, vk.clone(), sig)
    }

    #[cfg(all(feature = "ledger8", not(feature = "ledger9")))]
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
        if cfg!(feature = "ledger9") {
            assert_eq!(ERA, LedgerEra::V9);
        } else {
            assert_eq!(ERA, LedgerEra::V8);
        }
    }

    #[test]
    fn era_renders_its_feature_name() {
        assert_eq!(LedgerEra::V8.to_string(), "ledger8");
        assert_eq!(LedgerEra::V9.to_string(), "ledger9");
    }
}
