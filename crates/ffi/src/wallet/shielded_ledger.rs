//! Shielded ledger-adapter helpers.
//!
//! Mirrors `moonproof_wallet::shielded::ledger_adapter`. Hosts use
//! these to drive a [`ShieldedTransferRecipe`] through to a wire-
//! format transaction:
//!
//! 1. [`build_shielded_offer`] — spend recipe inputs into a zswap
//!    [`ZswapOffer<ProofPreimage, Db>`] and update the wallet state.
//! 2. [`build_shielded_transaction`] — wrap the offer into a
//!    `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>`.
//! 3. *(prove)* — finalize via the host's [`ProofProvider`] callback
//!    (the runtime's `prove_tx` does this transparently for the
//!    facade pipeline; standalone shielded-only flows that want to
//!    drive the prover directly need to implement that step in the
//!    host).
//! 4. [`serialize_finalized_shielded_transaction`] — produce the
//!    bytes the node's `pallet_midnight.send_mn_transaction` accepts.
//!
//! Storage-bound midnight types ride as tagged-serialize bytes per
//! the established orphan-rule pattern.

use std::sync::Arc;

use moonproof_wallet::shielded::ledger_adapter as rust;
use rand::rngs::OsRng;

use crate::error::WalletError;
use crate::wallet::midnight_keys::ZswapSecretKeys;
use crate::wallet::shielded::{ShieldedState, ShieldedTransferRecipe};

/// Output of [`build_shielded_offer`] — the new wallet state plus the
/// tagged-serialized zswap offer. `None` for empty recipes (no
/// inputs, no outputs).
#[derive(Clone, uniffi::Record)]
pub struct ShieldedOfferBuild {
    pub offer_bytes: Vec<u8>,
    pub new_state: Arc<ShieldedState>,
}

/// Build a zswap offer for the given transfer recipe under `segment`.
/// Mutates state through `ShieldedState::spend` for each input and
/// watches outputs we own; returns the new state alongside the
/// tagged-serialized `ZswapOffer<ProofPreimage, InMemoryDB>`. Returns
/// `None` when the recipe is empty.
#[uniffi::export]
pub fn build_shielded_offer(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ShieldedState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    secret_keys: Arc<ZswapSecretKeys>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    recipe: Arc<ShieldedTransferRecipe>,
    segment: u16,
) -> Result<Option<ShieldedOfferBuild>, WalletError> {
    let snap = state.snapshot();
    let recipe_inner = recipe.inner.clone();
    let mut rng = OsRng;
    let result =
        rust::build_shielded_offer(&mut rng, snap, &secret_keys.inner, &recipe_inner, segment)
            .map_err(WalletError::from)?;
    match result {
        None => Ok(None),
        Some((offer, new_state)) => {
            let mut buf = Vec::with_capacity(1024);
            moonproof_ledger::serialize::tagged_serialize(&offer, &mut buf).map_err(|e| {
                WalletError::Serialization {
                    details: format!("build_shielded_offer: serialize offer: {e}"),
                }
            })?;
            Ok(Some(ShieldedOfferBuild {
                offer_bytes: buf,
                new_state: Arc::new(ShieldedState::from_inner(new_state)),
            }))
        }
    }
}

/// Wrap a tagged-serialized
/// `ZswapOffer<ProofPreimage, InMemoryDB>` into a
/// `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`.
/// Returns the tagged-serialized signed-but-unproven transaction
/// bytes — feed these into the host's [`ProofProvider`] to obtain
/// the proven form.
#[uniffi::export]
pub fn build_shielded_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    offer_bytes: Vec<u8>,
    network_id: String,
) -> Result<Vec<u8>, WalletError> {
    use moonproof_ledger::storage::db::InMemoryDB;
    use moonproof_ledger::transient_crypto::proofs::ProofPreimage;
    use moonproof_ledger::zswap::Offer as ZswapOffer;

    let offer: ZswapOffer<ProofPreimage, InMemoryDB> =
        moonproof_ledger::serialize::tagged_deserialize(&mut offer_bytes.as_slice()).map_err(|e| {
            WalletError::Serialization {
                details: format!("build_shielded_transaction: deserialize offer: {e}"),
            }
        })?;
    let tx = rust::build_shielded_transaction(offer, network_id);
    let mut buf = Vec::with_capacity(2048);
    moonproof_ledger::serialize::tagged_serialize(&tx, &mut buf).map_err(|e| {
        WalletError::Serialization {
            details: format!("build_shielded_transaction: serialize tx: {e}"),
        }
    })?;
    Ok(buf)
}

/// Tagged-serialize an already-finalized shielded transaction (the
/// output of running the prover + sealing) into the bytes the node's
/// `pallet_midnight.send_mn_transaction` extrinsic accepts.
///
/// `tx_bytes` is a tagged-serialized
/// `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>`.
/// This helper validates parses + re-serializes — useful as a sanity
/// check before submission.
#[uniffi::export]
pub fn serialize_finalized_shielded_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let tx: rust::ShieldedFinalizedTransaction =
        moonproof_ledger::serialize::tagged_deserialize(&mut tx_bytes.as_slice()).map_err(|e| {
            WalletError::Serialization {
                details: format!("serialize_finalized_shielded_transaction: deserialize: {e}"),
            }
        })?;
    rust::serialize_finalized_shielded_transaction(&tx).map_err(WalletError::from)
}
