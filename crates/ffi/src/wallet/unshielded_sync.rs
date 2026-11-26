//! Unshielded-wallet sync helpers.
//!
//! Mirrors `moonproof_wallet::unshielded::sync`. Hosts use these to
//! decode finalized transaction bytes, extract owned UTXOs, and
//! bootstrap state from the ledger's `claim_unshielded` semantics
//! without round-tripping through a live indexer.
//!
//! These are pure deserialization + filtering — no proving, no
//! ledger-side state mutation. The proving pipeline lives in
//! [`crate::wallet::unshielded::UnshieldedState::apply_update`].

use std::sync::Arc;

use moonproof_ledger::coin_structure::coin::UserAddress;
use moonproof_wallet::unshielded::sync::{
    decode_and_extract_for_owner as rust_decode_and_extract,
    decode_finalized_transaction as rust_decode_finalized_tx,
    synthesize_claim_rewards_utxo as rust_synthesize_claim,
};

use crate::error::WalletError;
use crate::wallet::types::TokenType;
use crate::wallet::unshielded::UnshieldedUtxo;

fn user_address_from_bytes(owner: &[u8]) -> Result<UserAddress, WalletError> {
    let arr: [u8; 32] = owner.try_into().map_err(|_| WalletError::InvalidSeed {
        details: format!("user_address: expected 32 bytes, got {}", owner.len()),
    })?;
    Ok(UserAddress(
        moonproof_ledger::base_crypto::hash::HashOutput(arr),
    ))
}

/// Decode tagged-serialized finalized-transaction bytes and extract
/// every UTXO owned by `owner`. Optional `token_type` filter narrows
/// the result to one token; `None` returns every owned output.
///
/// Mirrors `moonproof_wallet::unshielded::sync::decode_and_extract_for_owner`.
#[uniffi::export]
pub fn unshielded_decode_and_extract_for_owner(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    owner: Vec<u8>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    token_type_filter: Option<Arc<TokenType>>,
) -> Result<Vec<UnshieldedUtxo>, WalletError> {
    let owner = user_address_from_bytes(&owner)?;
    let filter_owned = token_type_filter.as_ref().map(|t| t.rust());
    let utxos = rust_decode_and_extract(&tx_bytes, &owner, filter_owned.as_ref())
        .map_err(WalletError::from)?;
    Ok(utxos.into_iter().map(Into::into).collect())
}

/// Bootstrap helper: parse a `ClaimRewards` finalized-transaction
/// blob and synthesize the NIGHT UTXO the ledger's
/// `claim_unshielded` semantics would produce when the tx applies.
/// Returns `None` if the tx isn't a `ClaimRewards` variant or the
/// claimant doesn't match `target_owner`.
///
/// Mirrors `moonproof_wallet::unshielded::sync::synthesize_claim_rewards_utxo`.
/// Useful for hosts that want to derive the genesis-block UTXO set
/// before the indexer has caught up.
#[uniffi::export]
pub fn unshielded_synthesize_claim_rewards_utxo(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    tx_bytes: Vec<u8>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    target_owner: Vec<u8>,
) -> Result<Option<UnshieldedUtxo>, WalletError> {
    let target = user_address_from_bytes(&target_owner)?;
    let tx = rust_decode_finalized_tx(&tx_bytes).map_err(WalletError::from)?;
    Ok(rust_synthesize_claim(&tx, &target).map(Into::into))
}
