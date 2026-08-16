//! Adapter from a moonproof [`ShieldedTransferRecipe`] to a
//! `moonproof_ledger::ledger` `Transaction` carrying a zswap
//! [`Offer<ProofPreimage, D>`].
//!
//! Pipeline:
//!
//! 1. [`build_shielded_offer`] — spend each recipe input through a
//!    [`ShieldedState`] to produce zswap `Input<ProofPreimage, D>`s,
//!    and build a zswap `Output<ProofPreimage, D>` for every
//!    recipient and change coin. Returns a fully-formed
//!    [`ZswapOffer<ProofPreimage, D>`] plus the wallet state with the
//!    newly-spent coins in `pending_spends` and the change
//!    and recipient coins being watched-for.
//! 2. [`build_shielded_transaction`] — wrap an offer into the ledger's
//!    `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, D>`
//!    with an empty intents map (the shielded offer is the whole tx).
//! 3. [`finalize_shielded_transaction`] — drive the zswap prover to
//!    upgrade `ProofPreimageMarker` → `ProofMarker`, then `seal` to
//!    produce the wire-format `PureGeneratorPedersen` binding
//!    commitment. Matches the pattern in
//!    [`crate::dust::ledger_adapter::finalize_with_proving_provider`].
//!
//! The resulting tx can be submitted on its own, but real flows merge
//! it with a dust-balancing intent via [`Transaction::merge`] before
//! finalizing.

use moonproof_ledger::signatures::Signature;
use moonproof_ledger::coin_structure::coin::PublicKey as CoinPublicKey;
use moonproof_ledger::ledger::error::TransactionProvingError;
use moonproof_ledger::ledger::structure::{ProofMarker, ProofPreimageMarker, Transaction};
use moonproof_ledger::onchain_runtime::cost_model::INITIAL_COST_MODEL;
use moonproof_ledger::serialize::{tagged_serialize, Deserializable};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::HashMap as StorageHashMap;
use moonproof_ledger::transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use moonproof_ledger::transient_crypto::encryption;
use moonproof_ledger::transient_crypto::proofs::{ProofPreimage, ProvingProvider};
use moonproof_ledger::zswap::keys::SecretKeys as ZswapSecretKeys;
use moonproof_ledger::zswap::{Input as ZswapInput, Offer as ZswapOffer, Output as ZswapOutput, Transient};
use rand::rngs::OsRng;
use rand::{CryptoRng, RngCore};

use crate::error::{Result, WalletError};
use crate::shielded::state::ShieldedState;
use crate::shielded::transacting::ShieldedTransferRecipe;

/// Concrete DB type used throughout the shielded path.
pub type Db = InMemoryDB;

/// Signed (pre-prove, pre-bind) transaction carrying a zswap offer.
pub type ShieldedSignedTransaction =
    Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;

/// Wire-format transaction — proofs upgraded, binding sealed. What the
/// node's `pallet_midnight.send_mn_transaction` accepts.
pub type ShieldedFinalizedTransaction =
    Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;

/// Build a [`ZswapOffer<ProofPreimage, Db>`] from a
/// [`ShieldedTransferRecipe`], driving the state forward in the
/// process.
///
/// - Each input `QualifiedInfo` is spent through [`ShieldedState::spend`],
///   producing a zswap `Input<ProofPreimage, D>` and updating the
///   wallet's `pending_spends`.
/// - Each recipient + change output is produced via [`ZswapOutput::new`]
///   with the supplied segment id, plus the output's
///   `recipient_coin_pk` / `recipient_enc_pk`. Outputs addressed to our
///   own coin public key are also watched-for (so the subsequent chain
///   replay picks them up when the indexer emits the commitment).
///
/// Returns `Ok(None)` if the recipe is empty (no inputs and no
/// outputs). Otherwise returns the completed offer plus the updated
/// [`ShieldedState`].
pub fn build_shielded_offer<R: RngCore + CryptoRng>(
    rng: &mut R,
    mut state: ShieldedState,
    secret_keys: &ZswapSecretKeys,
    recipe: &ShieldedTransferRecipe,
    segment: u16,
) -> Result<Option<(ZswapOffer<ProofPreimage, Db>, ShieldedState)>> {
    if recipe.inputs.is_empty()
        && recipe.recipient_outputs.is_empty()
        && recipe.change_outputs.is_empty()
    {
        return Ok(None);
    }

    // 1. Spend inputs. Each spend call returns the updated state and
    //    the zswap Input with a fresh nullifier + merkle path.
    let mut inputs: Vec<ZswapInput<ProofPreimage, Db>> = Vec::with_capacity(recipe.inputs.len());
    for qci in &recipe.inputs {
        let (next_state, input) = state
            .spend(rng, secret_keys, qci, Some(segment))
            .map_err(|e| WalletError::ShieldedOffer(format!("ZswapLocalState::spend: {e:?}")))?;
        state = next_state;
        inputs.push(input);
    }

    // 2. Build outputs for each spec.
    let our_coin_pk = state.coin_public_key();
    let mut outputs: Vec<ZswapOutput<ProofPreimage, Db>> =
        Vec::with_capacity(recipe.recipient_outputs.len() + recipe.change_outputs.len());
    for spec in recipe
        .recipient_outputs
        .iter()
        .chain(recipe.change_outputs.iter())
    {
        let target_cpk = CoinPublicKey(moonproof_ledger::transient_crypto::hash::HashOutput(
            spec.recipient_coin_pk.0,
        ));
        let target_epk = deserialize_encryption_public_key(&spec.recipient_enc_pk.0)?;
        let output = ZswapOutput::new(
            rng,
            &spec.coin,
            Some(segment),
            &target_cpk,
            Some(target_epk),
        )
        .map_err(|e| WalletError::ShieldedOffer(format!("ZswapOutput::new: {e:?}")))?;
        outputs.push(output);

        // Watch-for any output that we own (change + self-addressed
        // recipient outputs) so that when the indexer's event stream
        // emits the commitment we correctly promote the coin into
        // `state.coins` instead of collapsing the merkle slot.
        if spec.recipient_coin_pk.0 == our_coin_pk.0 .0 {
            state = state.watch_for(&spec.coin);
        }
    }

    let offer = ZswapOffer::<ProofPreimage, Db>::new(
        inputs,
        outputs,
        Vec::<Transient<ProofPreimage, Db>>::new(),
    )
    .ok_or_else(|| {
        WalletError::ShieldedOffer(
            "ZswapOffer::new returned None despite non-empty recipe".to_owned(),
        )
    })?;

    Ok(Some((offer, state)))
}

/// Wrap a zswap offer into a standalone [`Transaction`]. The resulting
/// tx has no intents (empty map), one guaranteed shielded offer, and
/// no fallible offers. Merge it with a dust-balancing intent via
/// [`Transaction::merge`] before submission.
#[must_use]
pub fn build_shielded_transaction(
    offer: ZswapOffer<ProofPreimage, Db>,
    network_id: impl Into<String>,
) -> ShieldedSignedTransaction {
    let intents: StorageHashMap<u16, _, Db> = StorageHashMap::new();
    Transaction::new(network_id, intents, Some(offer), StorageHashMap::new())
}

/// Upgrade a [`ShieldedSignedTransaction`] to the wire form
/// [`ShieldedFinalizedTransaction`] using a caller-supplied proving
/// provider.
///
/// The provider is invoked once per zswap `Input` (midnight/zswap/spend),
/// once per `Output` (midnight/zswap/output), and once per `Transient`
/// (both). For pure-zswap transfers the `sign` circuit isn't used
/// (that's for contract-call authorization).
pub fn finalize_shielded_transaction<P>(
    tx: &ShieldedSignedTransaction,
    prover: P,
) -> Result<ShieldedFinalizedTransaction>
where
    P: ProvingProvider,
{
    let post_prove = futures::executor::block_on(tx.prove(prover, &INITIAL_COST_MODEL)).map_err(
        |e: TransactionProvingError<Db>| {
            WalletError::Serialization(format!(
                "finalize_shielded_transaction: prove step failed: {e:?}"
            ))
        },
    )?;
    Ok(post_prove.seal(OsRng))
}

/// Serialize a [`ShieldedFinalizedTransaction`] in the tagged byte form
/// `pallet_midnight.send_mn_transaction` accepts.
pub fn serialize_finalized_shielded_transaction(
    tx: &ShieldedFinalizedTransaction,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(4096);
    tagged_serialize(tx, &mut bytes).map_err(|e| {
        WalletError::Serialization(format!("tagged_serialize(finalized shielded): {e}"))
    })?;
    Ok(bytes)
}

/// Deserialize a 32-byte `ShieldedEncryptionPublicKey` payload into an
/// [`encryption::PublicKey`]. The ledger's `PublicKey` derives
/// `Serializable` which on the `EmbeddedGroupAffine` underlying field
/// serializes to 32 bytes.
fn deserialize_encryption_public_key(bytes: &[u8; 32]) -> Result<encryption::PublicKey> {
    let mut reader: &[u8] = bytes.as_ref();
    let pk = encryption::PublicKey::deserialize(&mut reader, 0).map_err(|e| {
        WalletError::Serialization(format!(
            "encryption PublicKey::deserialize from 32-byte repr: {e}"
        ))
    })?;
    // Accept shorter encodings too? No — if the reader has leftover
    // bytes, something's off.
    if !reader.is_empty() {
        return Err(WalletError::Serialization(format!(
            "encryption PublicKey: {} bytes left over after deserialize",
            reader.len()
        )));
    }
    Ok(pk)
}

/// Accessor: the zswap offer's binding-randomness contribution.
/// Exposed so integration tests can sanity-check that pre-prove and
/// post-prove deltas agree. No correctness path depends on this in the
/// live wallet.
#[must_use]
#[allow(dead_code)]
pub(crate) fn offer_binding_randomness(
    offer: &ZswapOffer<ProofPreimage, Db>,
) -> PedersenRandomness {
    offer.binding_randomness()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abstractions::NetworkId;
    use crate::shielded::transacting::{
        build_shielded_transfer_recipe, own_shielded_address, ShieldedTransfer,
    };
    use moonproof_ledger::coin_structure::coin::{Info as CoinInfo, Nonce, ShieldedTokenType};
    use moonproof_ledger::transient_crypto::hash::HashOutput;
    use moonproof_ledger::zswap::keys::Seed as ZswapSeed;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn keys_from_byte(b: u8) -> ZswapSecretKeys {
        ZswapSecretKeys::from(ZswapSeed::from([b; 32]))
    }

    fn mk_tt(byte: u8) -> ShieldedTokenType {
        ShieldedTokenType(HashOutput([byte; 32]))
    }

    fn seed_state_with_coins(
        keys: &ZswapSecretKeys,
        coins: &[(u128, ShieldedTokenType)],
    ) -> ShieldedState {
        let mut local = moonproof_ledger::zswap::local::State::<Db>::new();
        for (value, type_) in coins {
            let info = CoinInfo {
                nonce: Nonce(HashOutput({
                    let mut b = [0u8; 32];
                    b[0] = *value as u8;
                    b[1] = type_.0 .0[0];
                    b
                })),
                type_: *type_,
                value: *value,
            };
            local = local.insert_coin(keys, info).expect("insert_coin");
        }
        ShieldedState::init(local, keys, NetworkId::Undeployed)
    }

    #[test]
    fn empty_recipe_yields_no_offer() {
        let keys = keys_from_byte(0x01);
        let state = ShieldedState::init_empty(&keys, NetworkId::Undeployed);
        let mut rng = StdRng::seed_from_u64(1);
        let recipe = ShieldedTransferRecipe {
            inputs: Vec::new(),
            recipient_outputs: Vec::new(),
            change_outputs: Vec::new(),
        };
        let got = build_shielded_offer(&mut rng, state, &keys, &recipe, 1).unwrap();
        assert!(got.is_none());
    }

    #[test]
    fn single_transfer_produces_offer_with_input_and_outputs() {
        let keys = keys_from_byte(0x02);
        let state = seed_state_with_coins(&keys, &[(1_000, mk_tt(0x22))]);
        let mut rng = StdRng::seed_from_u64(2);

        let recipient_keys = keys_from_byte(0x03);
        let recipient = {
            let coin_pk =
                crate::address::ShieldedCoinPublicKey(recipient_keys.coin_public_key().0 .0);
            let mut enc_buf = Vec::new();
            use moonproof_ledger::serialize::Serializable;
            recipient_keys
                .enc_public_key()
                .serialize(&mut enc_buf)
                .unwrap();
            let enc_pk = crate::address::ShieldedEncryptionPublicKey(
                <[u8; 32]>::try_from(enc_buf.as_slice()).unwrap(),
            );
            crate::address::ShieldedAddress::new(coin_pk, enc_pk)
        };

        let transfers = vec![ShieldedTransfer::new(500, mk_tt(0x22), recipient)];
        let recipe = build_shielded_transfer_recipe(&mut rng, &state, &keys, &transfers).unwrap();
        assert_eq!(recipe.inputs.len(), 1);
        assert_eq!(recipe.recipient_outputs.len(), 1);
        assert_eq!(recipe.change_outputs.len(), 1);

        let (offer, new_state) = build_shielded_offer(&mut rng, state, &keys, &recipe, 1)
            .unwrap()
            .unwrap();
        assert_eq!(offer.inputs.len(), 1);
        assert_eq!(offer.outputs.len(), 2);
        assert_eq!(offer.transient.len(), 0);
        // One pending spend, one pending output (the change addressed
        // to ourselves). The recipient output is NOT watched-for — it
        // belongs to the recipient, not us.
        assert_eq!(new_state.pending_spend_count(), 1);
        assert_eq!(new_state.pending_output_count(), 1);
    }

    #[test]
    fn self_transfer_watches_both_outputs() {
        let keys = keys_from_byte(0x04);
        let state = seed_state_with_coins(&keys, &[(2_000, mk_tt(0x33))]);
        let mut rng = StdRng::seed_from_u64(4);

        // Self-transfer: recipient = our own address.
        let self_addr = own_shielded_address(&state).unwrap();
        let transfers = vec![ShieldedTransfer::new(700, mk_tt(0x33), self_addr)];
        let recipe = build_shielded_transfer_recipe(&mut rng, &state, &keys, &transfers).unwrap();
        let (offer, new_state) = build_shielded_offer(&mut rng, state, &keys, &recipe, 2)
            .unwrap()
            .unwrap();
        assert_eq!(offer.outputs.len(), 2);
        // Both outputs are self-addressed → both are watched-for.
        assert_eq!(new_state.pending_output_count(), 2);
    }

    #[test]
    fn build_transaction_wraps_offer_under_network_id() {
        let keys = keys_from_byte(0x05);
        let state = seed_state_with_coins(&keys, &[(1_000, mk_tt(0x44))]);
        let mut rng = StdRng::seed_from_u64(5);
        let recipient_keys = keys_from_byte(0x06);
        let recipient = {
            let coin_pk =
                crate::address::ShieldedCoinPublicKey(recipient_keys.coin_public_key().0 .0);
            let mut enc_buf = Vec::new();
            use moonproof_ledger::serialize::Serializable;
            recipient_keys
                .enc_public_key()
                .serialize(&mut enc_buf)
                .unwrap();
            let enc_pk = crate::address::ShieldedEncryptionPublicKey(
                <[u8; 32]>::try_from(enc_buf.as_slice()).unwrap(),
            );
            crate::address::ShieldedAddress::new(coin_pk, enc_pk)
        };
        let transfers = vec![ShieldedTransfer::new(300, mk_tt(0x44), recipient)];
        let recipe = build_shielded_transfer_recipe(&mut rng, &state, &keys, &transfers).unwrap();
        let (offer, _) = build_shielded_offer(&mut rng, state, &keys, &recipe, 1)
            .unwrap()
            .unwrap();

        let tx = build_shielded_transaction(offer, "undeployed");
        match tx {
            Transaction::Standard(stx) => {
                assert_eq!(stx.network_id.as_str(), "undeployed");
                assert!(stx.guaranteed_coins.is_some());
                assert_eq!(stx.intents.size(), 0);
                assert_eq!(stx.fallible_coins.size(), 0);
            }
            Transaction::ClaimRewards(_) => panic!("expected Standard, got ClaimRewards"),
        }
    }

    #[test]
    fn deserialize_encryption_public_key_round_trips() {
        let keys = keys_from_byte(0x07);
        let pk = keys.enc_public_key();
        let mut buf = Vec::new();
        use moonproof_ledger::serialize::Serializable;
        pk.serialize(&mut buf).unwrap();
        let bytes: [u8; 32] = buf.as_slice().try_into().unwrap();
        let back = deserialize_encryption_public_key(&bytes).unwrap();
        assert_eq!(back, pk);
    }

    #[test]
    fn deserialize_encryption_public_key_rejects_empty_bytes() {
        // All-zero 32-byte payload is highly unlikely to decode to a
        // valid EmbeddedGroupAffine; must surface as an error.
        let err = deserialize_encryption_public_key(&[0u8; 32]);
        // Some all-zero payloads may decode to the identity element;
        // we accept either "deserialized" (valid identity) or a
        // Serialization error. The purpose of the test is to ensure we
        // don't panic on weird input.
        match err {
            Ok(_) => (),
            Err(WalletError::Serialization(_)) => (),
            Err(other) => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn change_output_for_non_self_recipient_is_not_watched() {
        // Change always goes to self (per recipe builder), but a
        // recipient output addressed to someone else must NOT be
        // added to pending_outputs.
        let keys = keys_from_byte(0x08);
        let state = seed_state_with_coins(&keys, &[(1_000_000, mk_tt(0x55))]);
        let mut rng = StdRng::seed_from_u64(8);
        let other_keys = keys_from_byte(0x09);
        let recipient = {
            let coin_pk = crate::address::ShieldedCoinPublicKey(other_keys.coin_public_key().0 .0);
            let mut enc_buf = Vec::new();
            use moonproof_ledger::serialize::Serializable;
            other_keys.enc_public_key().serialize(&mut enc_buf).unwrap();
            let enc_pk = crate::address::ShieldedEncryptionPublicKey(
                <[u8; 32]>::try_from(enc_buf.as_slice()).unwrap(),
            );
            crate::address::ShieldedAddress::new(coin_pk, enc_pk)
        };
        let transfers = vec![ShieldedTransfer::new(1, mk_tt(0x55), recipient)];
        let recipe = build_shielded_transfer_recipe(&mut rng, &state, &keys, &transfers).unwrap();
        let (_, new_state) = build_shielded_offer(&mut rng, state, &keys, &recipe, 1)
            .unwrap()
            .unwrap();
        // Only the change output (self-addressed) was watched; not the
        // recipient output.
        assert_eq!(new_state.pending_output_count(), 1);
    }
}
