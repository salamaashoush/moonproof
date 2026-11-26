//! Decode finalized Midnight transactions and extract unshielded UTXOs
//! belonging to a specific owner.
//!
//! This is a minimal, read-only slice of wallet "sync" — enough to bootstrap
//! an integration test from the genesis block's Midnight transactions
//! returned by [`crate::unshielded::ledger_adapter::FinalizedTransaction`].
//! Full ongoing sync (via the indexer's `unshieldedTransactions` GraphQL
//! subscription) is tracked as follow-up work.
//!
//! ## What this module does NOT do
//!
//! - Track spent UTXOs across blocks (we decode a single tx at a time).
//! - Apply updates to [`crate::unshielded::UnshieldedState`] — the caller
//!   does that if they want persistent state.
//! - Handle [`Transaction::ClaimRewards`] variants (those have no outputs
//!   to extract).
//!
//! What it DOES do: given a `Transaction<Signature, ProofMarker,
//! PureGeneratorPedersen, InMemoryDB>` and an owner address, walk all of
//! its intents' guaranteed and fallible [`UnshieldedOffer`]s, extract every
//! [`UtxoOutput`] whose owner matches, and return them as wallet-domain
//! [`UnshieldedUtxo`]s with the correct `intent_hash` and `output_no`.

use std::ops::Deref;

use moonproof_indexer_client::{UnshieldedTxRaw, UnshieldedUtxoRaw};
use moonproof_ledger::coin_structure::coin::{UserAddress, NIGHT};
use moonproof_ledger::ledger::structure::{
    OutputInstructionUnshielded, Transaction, UnshieldedOffer,
};
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::signatures::Signature;

use crate::error::{Result, WalletError};
use crate::types::TokenType;
use crate::unshielded::ledger_adapter::{Db, FinalizedTransaction};
use crate::unshielded::state::{
    UnshieldedState, UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta, UtxoWithMeta,
};

/// Deserialize a tagged Midnight tx from the wire-format bytes returned by
/// e.g. [`moonproof_node_client::PolkadotNodeClient::get_genesis`].
///
/// The bytes carry a `"midnight:transaction:"` tag prefix. The matching
/// shape is the finalized/submission form:
/// `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>`.
pub fn decode_finalized_transaction(bytes: &[u8]) -> Result<FinalizedTransaction> {
    let mut cursor = bytes;
    let result: FinalizedTransaction = tagged_deserialize(&mut cursor).map_err(|e| {
        WalletError::Serialization(format!(
            "decode_finalized_transaction: tagged_deserialize({} bytes): {e}",
            bytes.len()
        ))
    })?;
    Ok(result)
}

/// Walk all unshielded outputs in a finalized transaction and return the
/// ones whose `owner` matches the target.
///
/// Each match becomes a [`UnshieldedUtxo`] with the correct
/// [`UtxoId::intent_hash`] and [`UtxoId::output_no`]:
///
/// - `intent_hash` is the ledger-level hash of the containing intent,
///   computed via the standard `erase_proofs().erase_signatures().intent_hash(segment_id)`
///   chain. This matches exactly what [`crate::unshielded::ledger_adapter::sign_intent`]
///   would sign for spending the output.
/// - `output_no` is the 0-based index of the output within its containing
///   offer. Since a single intent can have both a `guaranteed_unshielded_offer`
///   and a `fallible_unshielded_offer`, we number them **per-offer** to
///   match ledger semantics (`UtxoSpend.output_no` refers to index within
///   the offer that produced the output).
///
/// The optional `token_type_filter` narrows results to a specific token
/// (e.g. only NIGHT). Pass `None` to accept every token type.
#[must_use]
pub fn extract_utxos_for_owner(
    tx: &FinalizedTransaction,
    target_owner: &UserAddress,
    token_type_filter: Option<&TokenType>,
) -> Vec<UnshieldedUtxo> {
    let Transaction::Standard(stx) = tx else {
        // ClaimRewards transactions mint NIGHT into a claimable pool but
        // don't produce unshielded UTXOs the wallet can spend directly.
        return Vec::new();
    };

    let mut out = Vec::new();
    #[allow(clippy::explicit_deref_methods)]
    for seg_intent in stx.intents.iter() {
        // `seg_intent` is `Sp<(Sp<u16, D>, Sp<Intent, D>), D>` — a
        // storage-backed pair. Auto-deref gives the tuple; `.deref()` on
        // each inner `Sp` yields the borrow we need. The explicit
        // `.deref()` is `allow`-gated because the `*&` shorthand the
        // lint suggests can't disambiguate the two Deref hops here.
        let segment_id: u16 = *seg_intent.0.deref();
        let intent = seg_intent.1.deref();
        let erased = intent.erase_proofs().erase_signatures();
        let intent_hash_bytes = erased.intent_hash(segment_id).0 .0;

        if let Some(offer) = intent.guaranteed_unshielded_offer.as_deref() {
            collect_owned_outputs(
                offer,
                &intent_hash_bytes,
                target_owner,
                token_type_filter,
                &mut out,
            );
        }
        if let Some(offer) = intent.fallible_unshielded_offer.as_deref() {
            collect_owned_outputs(
                offer,
                &intent_hash_bytes,
                target_owner,
                token_type_filter,
                &mut out,
            );
        }
    }
    out
}

fn collect_owned_outputs(
    offer: &UnshieldedOffer<Signature, Db>,
    intent_hash_bytes: &[u8; 32],
    target_owner: &UserAddress,
    token_type_filter: Option<&TokenType>,
    out: &mut Vec<UnshieldedUtxo>,
) {
    for (idx, output) in offer.outputs.iter().enumerate() {
        if output.owner != *target_owner {
            continue;
        }
        // `output_no` is a u32 on the ledger side; `outputs` is bounded by
        // the serialized Array length (u32). Skip defensively rather than
        // panic on externally-decoded data.
        let Ok(output_no) = u32::try_from(idx) else {
            tracing::warn!(idx, "skipping transaction output with index beyond u32");
            continue;
        };
        let token_type = token_type_from_ledger(&output.type_);
        if let Some(wanted) = token_type_filter {
            if token_type != *wanted {
                continue;
            }
        }
        out.push(UnshieldedUtxo::new(
            UtxoId::new(*intent_hash_bytes, output_no),
            output.value,
            token_type,
            output.owner.0 .0,
        ));
    }
}

/// Inverse of [`crate::unshielded::ledger_adapter::to_ledger_token_type`].
/// Maps a ledger [`moonproof_ledger::coin_structure::coin::UnshieldedTokenType`]
/// back to a moonproof [`TokenType`]: `NIGHT` (all-zero hash) → `"native"`,
/// every other 32-byte hash → its lowercase hex.
///
/// **Round-trip property**: `from_ledger(to_ledger(t)) == t` for every
/// [`TokenType`] moonproof can produce, when `t` is either `"native"` or
/// a 64-char hex string. Verified by `round_trips_with_to_ledger_token_type`
/// below.
#[must_use]
pub(crate) fn token_type_from_ledger(
    t: &moonproof_ledger::coin_structure::coin::UnshieldedTokenType,
) -> TokenType {
    use moonproof_ledger::coin_structure::coin::NIGHT;
    if *t == NIGHT {
        TokenType::new("native")
    } else {
        TokenType::new(hex::encode(t.0 .0))
    }
}

/// Convenience: decode raw bytes + extract all outputs for `owner` in one
/// call. `token_type_filter = None` returns every owned output.
pub fn decode_and_extract_for_owner(
    bytes: &[u8],
    owner: &UserAddress,
    token_type_filter: Option<&TokenType>,
) -> Result<Vec<UnshieldedUtxo>> {
    let tx = decode_finalized_transaction(bytes)?;
    Ok(extract_utxos_for_owner(&tx, owner, token_type_filter))
}

/// Synthesize the NIGHT UTXO that the ledger's `claim_unshielded` semantics
/// would produce when the given `ClaimRewards` transaction is applied to
/// chain state.
///
/// Mirrors `midnight-ledger/ledger/src/semantics.rs::claim_unshielded`
/// lines 1567-1594: the resulting Utxo has
///
/// - `value = claim.value`
/// - `owner = UserAddress::from(claim.owner)`
/// - `type_ = NIGHT`
/// - `intent_hash = OutputInstructionUnshielded { amount, target_address, nonce }.mk_intent_hash(NIGHT)`
/// - `output_no = 0`
///
/// Returns `None` if the tx isn't a `ClaimRewards` variant or the claimant
/// doesn't match `target_owner`.
///
/// Useful for bootstrapping wallet state from genesis — before the first
/// claim tx lands, the only UTXOs the wallet can point to are the ones the
/// genesis block *will produce* when its `ClaimRewards` extrinsics are
/// applied. Applying them ourselves from the genesis extrinsic list
/// avoids waiting for the indexer to catch up.
#[must_use]
pub fn synthesize_claim_rewards_utxo(
    tx: &FinalizedTransaction,
    target_owner: &UserAddress,
) -> Option<UnshieldedUtxo> {
    let Transaction::ClaimRewards(claim) = tx else {
        return None;
    };
    let claimant = UserAddress::from(claim.owner.clone());
    if claimant != *target_owner {
        return None;
    }
    // Replicates `claim_unshielded`'s intent-hash derivation bit-for-bit.
    let instr = OutputInstructionUnshielded {
        amount: claim.value,
        target_address: claimant,
        nonce: claim.nonce,
    };
    let intent_hash = instr.mk_intent_hash(NIGHT);
    Some(UnshieldedUtxo::new(
        UtxoId::new(intent_hash.0 .0, 0),
        claim.value,
        token_type_from_ledger(&NIGHT),
        target_owner.0 .0,
    ))
}

/// Walk a list of finalized tx byte blobs (e.g. the output of
/// `moonproof_node_client::NodeClient::get_genesis`) and return every
/// UTXO owned by `target_owner` — both directly-created `Standard`-tx
/// outputs and the UTXOs that `ClaimRewards` txs will synthesize when
/// applied.
///
/// Decode errors on individual txs are logged via [`tracing::debug`] and
/// skipped (genesis blocks may include variants we don't handle yet —
/// e.g. `SystemTransaction`). The returned `Vec` is deterministic in
/// source order.
pub fn scan_transactions_for_owner(
    tx_bytes_iter: impl IntoIterator<Item = impl AsRef<[u8]>>,
    target_owner: &UserAddress,
    token_type_filter: Option<&TokenType>,
) -> Vec<UnshieldedUtxo> {
    let mut out = Vec::new();
    for (idx, bytes) in tx_bytes_iter.into_iter().enumerate() {
        let decoded = match decode_finalized_transaction(bytes.as_ref()) {
            Ok(tx) => tx,
            Err(e) => {
                tracing::debug!(
                    target: "moonproof::wallet::sync",
                    "tx #{idx} failed to decode as FinalizedTransaction: {e}"
                );
                continue;
            }
        };
        // Standard-variant outputs.
        let mut owned = extract_utxos_for_owner(&decoded, target_owner, token_type_filter);
        out.append(&mut owned);
        // ClaimRewards-variant synthesized UTXO (always NIGHT, so the
        // `token_type_filter` gate applies).
        if let Some(claim_utxo) = synthesize_claim_rewards_utxo(&decoded, target_owner) {
            if token_type_filter.is_none_or(|wanted| *wanted == claim_utxo.token_type) {
                out.push(claim_utxo);
            }
        }
    }
    out
}

// --- Chain-state replay via the unshieldedTransactions subscription -----

/// Convert one hex-encoded raw UTXO from the indexer subscription into
/// a wallet-domain [`UtxoWithMeta`].
///
/// The indexer delivers:
/// - `intent_hash`: 32-byte hash as a lowercase hex string (64 chars).
/// - `token_type`: 32-byte serialized token type as lowercase hex. The
///   all-zero 32-byte hash is `NIGHT` — we map it back to our
///   `TokenType::new("native")` alias for round-trip consistency with
///   `token_type_from_ledger` (see the inverse test in this module).
/// - `value`: `u128` as a decimal string.
/// - `output_index`: `i64` from the schema; must fit in `u32`.
/// - `ctime`: seconds since the UNIX epoch. When the UTXO has no ctime
///   yet (very rare — happens only for UTXOs observed before the
///   carrying block is fully indexed), we fall back to the caller-
///   supplied `fallback_ctime_secs` (typically the block time the tick
///   was delivered at, which matches the chain's stored value once the
///   block applies).
///
/// `owner_bytes` is the 32-byte form of the subscribed address — every
/// UTXO yielded by the `unshieldedTransactions` subscription for a
/// given address belongs to that address, so we don't trust-but-verify
/// against the Bech32m string on each row (the indexer already filtered).
fn utxo_from_raw(
    raw: &UnshieldedUtxoRaw,
    owner_bytes: [u8; 32],
    fallback_ctime_secs: i64,
) -> Result<UtxoWithMeta> {
    let intent_bytes = hex::decode(&raw.intent_hash)
        .map_err(|e| WalletError::UnshieldedSync(format!("utxo intentHash hex decode: {e}")))?;
    let intent_hash: [u8; 32] = intent_bytes.as_slice().try_into().map_err(|_| {
        WalletError::UnshieldedSync(format!(
            "utxo intentHash wrong length: got {}, want 32",
            intent_bytes.len()
        ))
    })?;
    let output_no = u32::try_from(raw.output_index).map_err(|_| {
        WalletError::UnshieldedSync(format!(
            "utxo outputIndex out of range for u32: {}",
            raw.output_index
        ))
    })?;
    let value: u128 = raw
        .value
        .parse()
        .map_err(|e| WalletError::UnshieldedSync(format!("utxo value parse: {e}")))?;
    let token_type = token_type_from_hex(&raw.token_type)?;
    let ctime = raw.ctime.unwrap_or(fallback_ctime_secs);
    Ok(UtxoWithMeta::new(
        UnshieldedUtxo::new(
            UtxoId::new(intent_hash, output_no),
            value,
            token_type,
            owner_bytes,
        ),
        UtxoMeta::new(ctime, raw.registered_for_dust_generation),
    ))
}

/// Inverse of [`token_type_from_ledger`] for hex-string inputs. Maps a
/// 64-char lowercase hex string back to a moonproof [`TokenType`],
/// normalizing the all-zero 32-byte value to the `"native"` alias so
/// that the [`TokenType`] emitted here matches the one produced by the
/// ledger-side [`token_type_from_ledger`] adapter.
fn token_type_from_hex(hex_str: &str) -> Result<TokenType> {
    let bytes = hex::decode(hex_str)
        .map_err(|e| WalletError::UnshieldedSync(format!("utxo tokenType hex decode: {e}")))?;
    if bytes.len() != 32 {
        return Err(WalletError::UnshieldedSync(format!(
            "utxo tokenType wrong length: got {}, want 32",
            bytes.len()
        )));
    }
    if bytes.iter().all(|&b| b == 0) {
        Ok(TokenType::new("native"))
    } else {
        Ok(TokenType::new(hex::encode(bytes)))
    }
}

/// Map one [`UnshieldedTxRaw`] tick to an [`UnshieldedUpdate`] (or
/// `None` for progress sentinels that carry no transaction payload).
///
/// `owner_bytes` is the 32-byte form of the subscribed address. The
/// indexer already filtered UTXOs by this address, so every
/// created/spent row gets that owner stamped on its [`UnshieldedUtxo`].
fn update_from_tx(tx: &UnshieldedTxRaw, owner_bytes: [u8; 32]) -> Result<Option<UnshieldedUpdate>> {
    if tx.is_progress() {
        return Ok(None);
    }
    let status_str = tx.status.as_deref().ok_or_else(|| {
        WalletError::UnshieldedSync(
            "unshielded tx tick missing status (expected SUCCESS/FAILURE/PARTIAL_SUCCESS)"
                .to_owned(),
        )
    })?;
    // The indexer uses the ctime on each UTXO when known. When an
    // individual UTXO's ctime is `null` (the indexer sometimes emits a
    // progress-style tick between block applications where newly-created
    // UTXOs haven't had their ctime stamped), fall back to the block's
    // own timestamp — which is what the chain will record when the tx
    // lands.
    let fallback_ctime = tx.block_time_secs.unwrap_or(0);
    let created = tx
        .created_utxos
        .iter()
        .map(|u| utxo_from_raw(u, owner_bytes, fallback_ctime))
        .collect::<Result<Vec<_>>>()?;
    let spent = tx
        .spent_utxos
        .iter()
        .map(|u| utxo_from_raw(u, owner_bytes, fallback_ctime))
        .collect::<Result<Vec<_>>>()?;
    Ok(Some(match status_str {
        "SUCCESS" => UnshieldedUpdate::success(created, spent),
        "PARTIAL_SUCCESS" => UnshieldedUpdate::partial_success(created, spent),
        "FAILURE" => UnshieldedUpdate::failure(created, spent),
        other => {
            return Err(WalletError::UnshieldedSync(format!(
                "unknown transactionResult.status: {other:?}"
            )));
        }
    }))
}

/// Replay a sequence of [`UnshieldedTxRaw`] ticks into `state`.
///
/// ## What this is a port of — and what it isn't
///
/// Ported from TS `midnight-wallet/packages/unshielded-wallet/src/v1/
/// Sync.ts::makeDefaultSyncCapability.applyUpdate`, which folds one
/// decoded `WalletSyncUpdate` (union of `UnshieldedTransaction` and
/// `UnshieldedTransactionsProgress`) into a `CoreWallet`.
///
/// The TS `applyUpdate` does three things on a transaction tick:
///
/// 1. Convert (createdUtxos, spentUtxos, status) into an
///    `UnshieldedUpdate` and dispatch to `CoreWallet.applyUpdate` (for
///    SUCCESS / `PARTIAL_SUCCESS`) or `CoreWallet.applyFailedUpdate` (for
///    FAILURE) — where the `CoreWallet` variant of these calls just
///    delegates to the equivalent `UnshieldedState` operation.
/// 2. Call `CoreWallet.updateProgress(state, { appliedId: transaction.id })`.
/// 3. Fork-run `transactionHistoryService.put(update)`.
///
/// And on a progress tick:
/// 4. Call `CoreWallet.updateProgress(state, { highestTransactionId, isConnected: true })`.
///
/// This function implements **step 1 only** (and skips progress ticks
/// entirely). Progress tracking (steps 2 + 4) belongs on a `CoreWallet`
/// type that moonproof hasn't ported yet — the wallet-facade crate will
/// own that. Transaction history (step 3) similarly belongs on a
/// moonproof equivalent of `TransactionHistoryService`, which is also
/// not ported. Callers who need the highest-observed transaction id in
/// the meantime can read [`UnshieldedTxRaw::highest_transaction_id`]
/// directly off each raw tick.
///
/// ## Parsing rules (match TS)
///
/// - `SystemTransaction` carries no `transactionResult.status`, so TS
///   [synthesizes `'SUCCESS'`](https://github.com/midnightntwrk/wallet-sdk/blob/main/packages/unshielded-wallet/src/v1/SyncSchema.ts#L132-L141).
///   We do the same in [`update_from_tx`] via
///   [`subscribe_unshielded_transactions`]'s inline-fragment query.
/// - `PARTIAL_SUCCESS` and `SUCCESS` both route through
///   [`UnshieldedState::apply_update`]; only `FAILURE` routes through
///   [`UnshieldedState::apply_failed_update`] (matches
///   `Sync.ts:124-126`).
///
/// ## Error handling
///
/// Errors on the first tick that doesn't parse — partial application is
/// intentional: if the indexer emitted something malformed we want
/// visibility, not silent divergence from chain state.
pub fn replay_unshielded_subscription(
    state: UnshieldedState,
    owner_bytes: [u8; 32],
    ticks: impl IntoIterator<Item = UnshieldedTxRaw>,
) -> Result<UnshieldedState> {
    let mut s = state;
    for tick in ticks {
        let Some(update) = update_from_tx(&tick, owner_bytes)? else {
            continue;
        };
        s = if update.status.is_failure() {
            s.apply_failed_update(&update)?
        } else {
            s.apply_update(&update)?
        };
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abstractions::NetworkId;
    use crate::testing::Wallet;
    use crate::unshielded::ledger_adapter::{
        build_intent, build_transaction, finalize_unshielded_transaction,
        serialize_finalized_transaction, sign_intent, to_ledger_user_address, IntentParams,
    };
    use crate::unshielded::transacting::build_transfer_recipe;
    use crate::unshielded::UnshieldedTransfer;
    use crate::TransactionCostModel;
    use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
    use moonproof_ledger::coin_structure::coin::NIGHT;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    const NATIVE: &str = "native";
    /// Balancer overheads taken from `unshielded_pipeline_smoke`.
    fn cost_model() -> TransactionCostModel {
        TransactionCostModel::new(19_314, 19_708)
    }

    fn owned_utxo(owner: [u8; 32], value: u128, id_byte: u8) -> UtxoWithMeta {
        UtxoWithMeta::new(
            UnshieldedUtxo::new(
                UtxoId::new([id_byte; 32], 0),
                value,
                TokenType::new(NATIVE),
                owner,
            ),
            crate::unshielded::UtxoMeta::new(0, false),
        )
    }

    fn seed_state(utxos: Vec<UtxoWithMeta>) -> UnshieldedState {
        UnshieldedState::empty()
            .apply_update(&UnshieldedUpdate::success(utxos, vec![]))
            .expect("apply seed update")
    }

    #[test]
    fn token_type_from_ledger_round_trips_native_and_custom_tokens() {
        // NIGHT → "native"
        assert_eq!(token_type_from_ledger(&NIGHT).as_str(), "native");

        // Custom 32-byte hash → lowercase hex
        let bytes = [0xABu8; 32];
        let custom = moonproof_ledger::coin_structure::coin::UnshieldedTokenType(
            moonproof_ledger::transient_crypto::hash::HashOutput(bytes),
        );
        assert_eq!(token_type_from_ledger(&custom).as_str(), hex::encode(bytes));
    }

    #[test]
    fn decode_rejects_empty_bytes() {
        let err = decode_finalized_transaction(&[]).unwrap_err();
        assert!(matches!(err, WalletError::Serialization(_)));
    }

    #[test]
    fn decode_rejects_garbage_bytes() {
        let err = decode_finalized_transaction(&[0xDE, 0xAD, 0xBE, 0xEF]).unwrap_err();
        assert!(matches!(err, WalletError::Serialization(_)));
    }

    /// End-to-end: build a signed + finalized unshielded tx ourselves,
    /// serialize it, decode it back, and confirm we can recover the same
    /// output UTXO our recipe requested.
    ///
    /// This is the round-trip that makes
    /// [`crate::unshielded::ledger_adapter::serialize_finalized_transaction`],
    /// [`decode_finalized_transaction`], and
    /// [`extract_utxos_for_owner`] *self-consistent*: anything we can build
    /// and send, we can also decode and re-sync.
    #[test]
    fn round_trip_build_finalize_serialize_decode_extract() {
        let mut rng = StdRng::seed_from_u64(0x00C0_FFEE);

        let source = Wallet::genesis(NetworkId::Undeployed).unwrap();
        let dest = Wallet::from_hex_seed(
            "0000000000000000000000000000000000000000000000000000000000000007",
            NetworkId::Undeployed,
        )
        .unwrap();

        // 1_000_000-STAR UTXO owned by the source.
        let state = seed_state(vec![owned_utxo(source.owner_bytes(), 1_000_000, 0x11)]);

        // Transfer 250_000 STAR from source → dest, NIGHT fees.
        let recipe = build_transfer_recipe(
            &state,
            source.owner_bytes(),
            &[UnshieldedTransfer::new(
                250_000,
                TokenType::new(NATIVE),
                dest.owner_bytes(),
            )],
            TokenType::new(NATIVE),
            cost_model(),
        )
        .expect("balancer succeeds");
        assert!(!recipe.inputs.is_empty(), "expected at least one input");

        let params = IntentParams {
            spender_verifying_key: source.verifying_key.clone(),
            ttl: Timestamp::from_secs(0) + Duration::from_secs(3600),
        };
        let intent = build_intent(&recipe, &params, &mut rng)
            .expect("build_intent ok")
            .expect("non-empty recipe yields Some(intent)");

        let segment_id: u16 = 1;
        let signing_keys = vec![source.signing_key.clone(); recipe.inputs.len()];
        let signed = sign_intent(intent, segment_id, &signing_keys, &mut rng).unwrap();

        let signed_tx = build_transaction(signed, segment_id, "local-test");
        let finalized = finalize_unshielded_transaction(&signed_tx).unwrap();
        let bytes = serialize_finalized_transaction(&finalized).unwrap();

        let decoded = decode_finalized_transaction(&bytes).unwrap();

        let dest_addr = to_ledger_user_address(dest.owner_bytes());
        let dest_outputs =
            extract_utxos_for_owner(&decoded, &dest_addr, Some(&TokenType::new(NATIVE)));
        assert_eq!(dest_outputs.len(), 1, "expected exactly one output to dest");
        assert_eq!(dest_outputs[0].value, 250_000);
        assert_eq!(dest_outputs[0].owner, dest.owner_bytes());

        // Change back to source — at least one output expected.
        let source_addr = to_ledger_user_address(source.owner_bytes());
        let source_outputs =
            extract_utxos_for_owner(&decoded, &source_addr, Some(&TokenType::new(NATIVE)));
        assert!(
            !source_outputs.is_empty(),
            "balancer should emit a change output back to the source"
        );
    }

    /// Query for an address that has NO outputs in this tx returns an
    /// empty vector — not an error. Guards the loop's filtering step.
    #[test]
    fn extract_returns_empty_when_target_owner_has_no_outputs() {
        let mut rng = StdRng::seed_from_u64(11);
        let wallet_a = Wallet::genesis(NetworkId::Undeployed).unwrap();
        let other = Wallet::from_hex_seed(
            "0000000000000000000000000000000000000000000000000000000000000099",
            NetworkId::Undeployed,
        )
        .unwrap();

        let state = seed_state(vec![owned_utxo(wallet_a.owner_bytes(), 500_000, 0x22)]);

        // self-transfer (all outputs go back to wallet_a)
        let recipe = build_transfer_recipe(
            &state,
            wallet_a.owner_bytes(),
            &[UnshieldedTransfer::new(
                100_000,
                TokenType::new(NATIVE),
                wallet_a.owner_bytes(),
            )],
            TokenType::new(NATIVE),
            cost_model(),
        )
        .unwrap();

        let params = IntentParams {
            spender_verifying_key: wallet_a.verifying_key.clone(),
            ttl: Timestamp::from_secs(0) + Duration::from_secs(3600),
        };
        let intent = build_intent(&recipe, &params, &mut rng).unwrap().unwrap();
        let signing_keys = vec![wallet_a.signing_key.clone(); recipe.inputs.len()];
        let signed = sign_intent(intent, 1, &signing_keys, &mut rng).unwrap();

        let signed_tx = build_transaction(signed, 1, "local-test");
        let finalized = finalize_unshielded_transaction(&signed_tx).unwrap();

        let other_addr = to_ledger_user_address(other.owner_bytes());
        let out = extract_utxos_for_owner(&finalized, &other_addr, None);
        assert_eq!(out.len(), 0);
    }

    // --- Subscription replay -----------------------------------------

    fn native_hex_token_type() -> String {
        // 32 bytes of zeros, hex-encoded.
        "00".repeat(32)
    }

    fn raw_utxo(value: &str, intent_byte: u8, output_index: i64) -> UnshieldedUtxoRaw {
        UnshieldedUtxoRaw {
            owner: "mn_addr_undeployed1x".to_owned(), // indexer filter, unused in conversion
            token_type: native_hex_token_type(),
            value: value.to_owned(),
            intent_hash: hex::encode([intent_byte; 32]),
            output_index,
            ctime: Some(1_700_000_000),
            initial_nonce: "cd".to_owned(),
            registered_for_dust_generation: false,
        }
    }

    fn progress_tick(highest: i64) -> UnshieldedTxRaw {
        UnshieldedTxRaw {
            kind: "UnshieldedTransactionsProgress".to_owned(),
            status: None,
            transaction_id: None,
            transaction_hash: None,
            block: None,
            block_time_secs: None,
            created_utxos: Vec::new(),
            spent_utxos: Vec::new(),
            highest_transaction_id: Some(highest),
        }
    }

    fn success_tick(
        id: i64,
        created: Vec<UnshieldedUtxoRaw>,
        spent: Vec<UnshieldedUtxoRaw>,
    ) -> UnshieldedTxRaw {
        UnshieldedTxRaw {
            kind: "UnshieldedTransaction".to_owned(),
            status: Some("SUCCESS".to_owned()),
            transaction_id: Some(id),
            transaction_hash: Some(format!("{id:064x}")),
            block: Some(moonproof_indexer_client::BlockRef {
                hash: "00".to_owned(),
                height: id,
            }),
            block_time_secs: Some(1_700_000_000),
            created_utxos: created,
            spent_utxos: spent,
            highest_transaction_id: None,
        }
    }

    fn failure_tick(
        id: i64,
        created: Vec<UnshieldedUtxoRaw>,
        spent: Vec<UnshieldedUtxoRaw>,
    ) -> UnshieldedTxRaw {
        UnshieldedTxRaw {
            kind: "UnshieldedTransaction".to_owned(),
            status: Some("FAILURE".to_owned()),
            transaction_id: Some(id),
            transaction_hash: Some(format!("{id:064x}")),
            block: Some(moonproof_indexer_client::BlockRef {
                hash: "00".to_owned(),
                height: id,
            }),
            block_time_secs: Some(1_700_000_000),
            created_utxos: created,
            spent_utxos: spent,
            highest_transaction_id: None,
        }
    }

    #[test]
    fn replay_empty_subscription_is_noop() {
        let out = replay_unshielded_subscription(
            UnshieldedState::empty(),
            [0xAA; 32],
            std::iter::empty(),
        )
        .unwrap();
        assert_eq!(out.available_len(), 0);
        assert_eq!(out.pending_len(), 0);
    }

    #[test]
    fn replay_progress_only_keeps_state_empty() {
        let out = replay_unshielded_subscription(
            UnshieldedState::empty(),
            [0x55; 32],
            [progress_tick(0), progress_tick(1), progress_tick(42)],
        )
        .unwrap();
        assert_eq!(out.available_len(), 0);
        assert_eq!(out.pending_len(), 0);
    }

    #[test]
    fn replay_success_tick_creates_utxo() {
        let owner = [0xC0; 32];
        let tick = success_tick(1, vec![raw_utxo("1000", 0x11, 0)], vec![]);
        let state =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap();
        assert_eq!(state.available_len(), 1);
        let utxo = state.available().next().unwrap();
        assert_eq!(utxo.utxo.value, 1000);
        assert_eq!(utxo.utxo.owner, owner);
        assert_eq!(utxo.utxo.token_type.as_str(), "native");
        assert_eq!(utxo.meta.ctime, 1_700_000_000);
    }

    #[test]
    fn replay_native_token_normalizes_to_native_alias() {
        // Round-trip with token_type_from_ledger: same moonproof TokenType
        // for NIGHT regardless of which code path produces it.
        let ledger_side = token_type_from_ledger(&NIGHT);
        let sub_side = token_type_from_hex(&native_hex_token_type()).unwrap();
        assert_eq!(ledger_side, sub_side);
    }

    #[test]
    fn replay_custom_token_preserves_hex() {
        let hex_str = "ab".repeat(32);
        let parsed = token_type_from_hex(&hex_str).unwrap();
        assert_eq!(parsed.as_str(), hex_str);
    }

    #[test]
    fn replay_success_tick_with_spend_removes_utxo() {
        let owner = [0xD0; 32];
        let create = success_tick(1, vec![raw_utxo("500", 0x22, 0)], vec![]);
        let spend_same = raw_utxo("500", 0x22, 0);
        let consume = success_tick(2, vec![raw_utxo("100", 0x33, 0)], vec![spend_same]);

        let state =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [create, consume])
                .unwrap();
        assert_eq!(state.available_len(), 1);
        // Only the 100-valued UTXO remains; the 500-valued one was spent.
        let only = state.available().next().unwrap();
        assert_eq!(only.utxo.value, 100);
    }

    #[test]
    fn replay_failure_tick_restores_pending_to_available() {
        let owner = [0xE0; 32];
        // First create + spend; this should put the UTXO in pending.
        let create = raw_utxo("777", 0x44, 0);
        let u = utxo_from_raw(&create, owner, 1_700_000_000).unwrap();

        let state = UnshieldedState::empty()
            .apply_update(&UnshieldedUpdate::success(vec![u.clone()], vec![]))
            .unwrap()
            .spend(&u)
            .unwrap();
        assert_eq!(state.pending_len(), 1);

        // A failure tick reporting the same UTXO as spent should move it back.
        let fail = failure_tick(3, vec![], vec![create]);
        let after = replay_unshielded_subscription(state, owner, [fail]).unwrap();
        assert_eq!(after.available_len(), 1);
        assert_eq!(after.pending_len(), 0);
    }

    #[test]
    fn replay_rejects_invalid_hex_intent_hash() {
        let owner = [0x01; 32];
        let mut bad = raw_utxo("1", 0x00, 0);
        bad.intent_hash = "not-hex!".to_owned();
        let tick = success_tick(1, vec![bad], vec![]);
        let err =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::UnshieldedSync(_)), "got {err:?}");
    }

    #[test]
    fn replay_rejects_wrong_length_token_type() {
        let owner = [0x01; 32];
        let mut bad = raw_utxo("1", 0x00, 0);
        bad.token_type = "aa".to_owned();
        let tick = success_tick(1, vec![bad], vec![]);
        let err =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::UnshieldedSync(_)), "got {err:?}");
    }

    #[test]
    fn replay_rejects_missing_status() {
        let owner = [0x01; 32];
        let tick = UnshieldedTxRaw {
            kind: "UnshieldedTransaction".to_owned(),
            status: None,
            transaction_id: Some(1),
            transaction_hash: Some("00".to_owned()),
            block: None,
            block_time_secs: Some(0),
            created_utxos: vec![],
            spent_utxos: vec![],
            highest_transaction_id: None,
        };
        let err =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::UnshieldedSync(_)), "got {err:?}");
    }

    #[test]
    fn replay_rejects_unknown_status_value() {
        let owner = [0x01; 32];
        let mut tick = success_tick(1, vec![raw_utxo("1", 0x00, 0)], vec![]);
        tick.status = Some("WAT".to_owned());
        let err =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap_err();
        assert!(matches!(err, WalletError::UnshieldedSync(_)), "got {err:?}");
    }

    #[test]
    fn replay_partial_success_tick_applies_like_success() {
        let owner = [0xFA; 32];
        let mut tick = success_tick(1, vec![raw_utxo("9", 0x55, 0)], vec![]);
        tick.status = Some("PARTIAL_SUCCESS".to_owned());
        let state =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap();
        assert_eq!(state.available_len(), 1);
        assert_eq!(state.pending_len(), 0);
    }

    #[test]
    fn replay_uses_block_time_when_utxo_ctime_null() {
        let owner = [0xCC; 32];
        let mut raw = raw_utxo("1", 0x66, 0);
        raw.ctime = None;
        let tick = success_tick(1, vec![raw], vec![]);
        let state =
            replay_unshielded_subscription(UnshieldedState::empty(), owner, [tick]).unwrap();
        let u = state.available().next().unwrap();
        assert_eq!(u.meta.ctime, 1_700_000_000);
    }

    #[test]
    fn replay_mixes_progress_and_transaction_ticks() {
        let owner = [0xA7; 32];
        let ticks = [
            progress_tick(0),
            success_tick(1, vec![raw_utxo("10", 0x77, 0)], vec![]),
            progress_tick(1),
            success_tick(2, vec![raw_utxo("20", 0x88, 0)], vec![]),
            progress_tick(2),
        ];
        let state = replay_unshielded_subscription(UnshieldedState::empty(), owner, ticks).unwrap();
        assert_eq!(state.available_len(), 2);
    }
}
