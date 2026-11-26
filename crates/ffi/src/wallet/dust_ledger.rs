//! Dust ledger-adapter helpers.
//!
//! Mirrors `moonproof_wallet::dust::ledger_adapter`. Three shapes
//! ride the wire as tagged-serialized bytes (the storage-bound
//! `Intent` / `Transaction` types can't surface as `UniFFI` Records):
//!
//! - `intent_bytes` — `Intent<Signature, ProofPreimageMarker,
//!   PedersenRandomness, InMemoryDB>` (pre-prove, pre-bind).
//! - `signed_tx_bytes` — `Transaction<Signature, ProofPreimageMarker,
//!   PedersenRandomness, InMemoryDB>` (signatures populated, proofs
//!   are still preimages, binding is still randomness).
//! - `finalized_tx_bytes` — `Transaction<Signature, ProofMarker,
//!   PureGeneratorPedersen, InMemoryDB>` (wire form the node accepts).
//!
//! Hosts that need to drive a registration-only flow (no dust spends)
//! can use [`finalize_dust_only_transaction`] — it runs the no-op
//! prover internally. Spend-bearing flows go through
//! [`crate::wallet::proving::finalize_unproven_transaction`] (the
//! same single-step prove + seal that the wallet facade uses).

use std::collections::BTreeSet;

use moonproof_ledger::signatures::{Signature, SigningKey, VerifyingKey};
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{Intent, ProofMarker, ProofPreimageMarker, Transaction};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use moonproof_wallet::dust::ledger_adapter as rust;
use rand::rngs::OsRng;

use crate::error::WalletError;
use crate::wallet::dust_recipes::{DustBalancingRecipe, DustGenerationRecipe};

type Db = InMemoryDB;
type DustIntent = Intent<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
type SignedDustTransaction = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
type FinalizedDustTransaction = Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;
type UnprovenDustSpend = moonproof_ledger::ledger::dust::DustSpend<ProofPreimageMarker, Db>;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(2048);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T, WalletError> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes)).map_err(|e| {
        WalletError::Serialization {
            details: format!("{context}: {e}"),
        }
    })
}

fn de_signing_key(bytes: &[u8], slot: &str) -> Result<SigningKey, WalletError> {
    de::<SigningKey>(bytes, "SigningKey").map_err(|e| WalletError::SigningFailed {
        details: format!("{slot}: {e}"),
    })
}

// =============================================================================
// build_dust_generation_intent
// =============================================================================

/// Wrap a [`DustGenerationRecipe`] in an unsigned `Intent`. Returns
/// `None` if the recipe is empty (no inputs and no registration
/// `dust_address`).
///
/// `spender_verifying_key_bytes` is a tagged-serialized
/// `moonproof_ledger::signatures::VerifyingKey` — see
/// [`crate::wallet::testing::Wallet::verifying_key_bytes`]
/// for the source.
#[uniffi::export]
pub fn build_dust_generation_intent(
    recipe: DustGenerationRecipe,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    spender_verifying_key_bytes: Vec<u8>,
    ttl_secs: u64,
) -> Result<Option<Vec<u8>>, WalletError> {
    let recipe = recipe.into_rust()?;
    let vk: VerifyingKey = de(&spender_verifying_key_bytes, "spender_verifying_key")?;
    let mut rng = OsRng;
    let intent =
        rust::build_dust_generation_intent(&recipe, &vk, Timestamp::from_secs(ttl_secs), &mut rng)
            .map_err(WalletError::from)?;
    match intent {
        None => Ok(None),
        Some(i) => Ok(Some(ser(&i, "build_dust_generation_intent")?)),
    }
}

// =============================================================================
// build_dust_balancing_intent
// =============================================================================

/// Wrap a [`DustBalancingRecipe`] (plus its already-spent
/// [`UnprovenDustSpend`] list, one per input) in an unsigned `Intent`.
/// Returns `None` if `spends` is empty — nothing to balance.
///
/// `spends_bytes` is a list of tagged-serialized
/// `moonproof_ledger::ledger::dust::DustSpend<ProofPreimageMarker, InMemoryDB>`
/// — produced by [`super::dust_sync::spend_coins`].
#[uniffi::export]
pub fn build_dust_balancing_intent(
    recipe: DustBalancingRecipe,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    spends_bytes: Vec<Vec<u8>>,
    ctime_secs: u64,
    ttl_secs: u64,
) -> Result<Option<Vec<u8>>, WalletError> {
    let recipe = recipe.into_rust()?;
    let spends = spends_bytes
        .iter()
        .map(|b| de::<UnprovenDustSpend>(b, "DustSpend"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut rng = OsRng;
    let intent = rust::build_dust_balancing_intent(
        &recipe,
        spends,
        Timestamp::from_secs(ctime_secs),
        Timestamp::from_secs(ttl_secs),
        &mut rng,
    )
    .map_err(WalletError::from)?;
    match intent {
        None => Ok(None),
        Some(i) => Ok(Some(ser(&i, "build_dust_balancing_intent")?)),
    }
}

// =============================================================================
// sign_dust_intent (single-key + multi-key variants)
// =============================================================================

/// Sign a tagged-serialized [`DustIntent`] in place using one NIGHT
/// signing key for every input + every registration. Returns the
/// re-serialized intent bytes with `signatures` populated.
///
/// `night_signing_key_bytes` is a tagged-serialized
/// `moonproof_ledger::signatures::SigningKey` — see
/// [`crate::wallet::testing::Wallet::signing_key_bytes`].
#[uniffi::export]
pub fn sign_dust_intent(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    intent_bytes: Vec<u8>,
    segment_id: u16,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    night_signing_key_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let intent: DustIntent = de(&intent_bytes, "DustIntent")?;
    let key = de_signing_key(&night_signing_key_bytes, "sign_dust_intent.signing_key")?;
    let mut rng = OsRng;
    let signed =
        rust::sign_dust_intent(intent, segment_id, &key, &mut rng).map_err(WalletError::from)?;
    ser(&signed, "sign_dust_intent")
}

/// Multi-key variant: caller supplies one tagged-serialized signing
/// key per guaranteed input, one per fallible input, and one per
/// registration. Length-mismatch guards on every section mirror
/// [`sign_dust_intent`].
#[uniffi::export]
pub fn sign_dust_intent_multi(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    intent_bytes: Vec<u8>,
    segment_id: u16,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    guaranteed_signing_keys: Vec<Vec<u8>>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    fallible_signing_keys: Vec<Vec<u8>>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    dust_registration_signing_keys: Vec<Vec<u8>>,
) -> Result<Vec<u8>, WalletError> {
    let intent: DustIntent = de(&intent_bytes, "DustIntent")?;
    let guaranteed = guaranteed_signing_keys
        .iter()
        .map(|b| de_signing_key(b, "guaranteed_signing_keys"))
        .collect::<Result<Vec<_>, _>>()?;
    let fallible = fallible_signing_keys
        .iter()
        .map(|b| de_signing_key(b, "fallible_signing_keys"))
        .collect::<Result<Vec<_>, _>>()?;
    let registrations = dust_registration_signing_keys
        .iter()
        .map(|b| de_signing_key(b, "dust_registration_signing_keys"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut rng = OsRng;
    let signed = rust::sign_dust_intent_multi(
        intent,
        segment_id,
        &guaranteed,
        &fallible,
        &registrations,
        &mut rng,
    )
    .map_err(WalletError::from)?;
    ser(&signed, "sign_dust_intent_multi")
}

// =============================================================================
// build_dust_transaction
// =============================================================================

/// Wrap a signed dust intent into a single-segment
/// [`SignedDustTransaction`]. For multi-intent merging (e.g. balancing
/// merged into a transfer), the caller should run a subsequent
/// `Transaction::merge` outside the FFI boundary — currently exposed
/// as part of the facade composition pipeline.
#[uniffi::export]
pub fn build_dust_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    intent_bytes: Vec<u8>,
    segment_id: u16,
    network_id: String,
) -> Result<Vec<u8>, WalletError> {
    let intent: DustIntent = de(&intent_bytes, "DustIntent")?;
    let tx = rust::build_dust_transaction(intent, segment_id, network_id);
    ser(&tx, "build_dust_transaction")
}

// =============================================================================
// serialize_signed_dust_transaction (round-trip helper)
// =============================================================================

/// Round-trip a tagged-serialized [`SignedDustTransaction`] — useful
/// as a sanity check that the bytes parse cleanly into the
/// pre-prove/pre-bind shape before sending to a proof server.
#[uniffi::export]
pub fn serialize_signed_dust_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let tx: SignedDustTransaction = de(&tx_bytes, "SignedDustTransaction")?;
    rust::serialize_signed_dust_transaction(&tx).map_err(WalletError::from)
}

// =============================================================================
// finalize_dust_only_transaction (registration-only — no spends)
// =============================================================================

/// Upgrade a tagged-serialized [`SignedDustTransaction`] that contains
/// **no dust spends** (registration-only) into a
/// [`FinalizedDustTransaction`] using the no-op proving provider —
/// no real prover is needed because dust registrations don't carry
/// proofs, only signatures.
///
/// For spend-bearing transactions, use
/// [`crate::wallet::proving::finalize_unproven_transaction`] with a
/// real prover.
#[uniffi::export]
pub fn finalize_dust_only_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let tx: SignedDustTransaction = de(&tx_bytes, "SignedDustTransaction")?;
    let finalized = rust::finalize_dust_only_transaction(&tx).map_err(WalletError::from)?;
    ser(&finalized, "finalize_dust_only_transaction")
}

// =============================================================================
// serialize_finalized_dust_transaction
// =============================================================================

/// Tagged-serialize a [`FinalizedDustTransaction`] in the byte form
/// `pallet_midnight.send_mn_transaction` accepts. Round-trip helper —
/// the wire form is what every other "`serialize_finalized`_*" returns.
#[uniffi::export]
pub fn serialize_finalized_dust_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let tx: FinalizedDustTransaction = de(&tx_bytes, "FinalizedDustTransaction")?;
    rust::serialize_finalized_dust_transaction(&tx).map_err(WalletError::from)
}

// =============================================================================
// dust_used_segment_ids — helper for picking a balancing-intent slot.
// =============================================================================

/// Collect the segment ids in use across the intent map of a
/// tagged-serialized [`SignedDustTransaction`]. Pair with
/// [`crate::wallet::dust_recipes::find_available_segment_id`] when
/// picking the slot for a balancing intent that's about to be merged
/// in.
#[uniffi::export]
pub fn dust_used_segment_ids(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
) -> Result<Vec<u16>, WalletError> {
    let tx: SignedDustTransaction = de(&tx_bytes, "SignedDustTransaction")?;
    let used: BTreeSet<u16> = rust::used_segment_ids(&tx);
    Ok(used.into_iter().collect())
}
