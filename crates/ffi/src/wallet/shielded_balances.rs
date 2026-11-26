//! Read-only projections over [`crate::wallet::shielded::ShieldedState`].
//!
//! Mirrors `moonproof_wallet::shielded::balances` —
//! [`available_coins`], [`pending_coins`], [`total_coins`],
//! [`wallet_balance`]. Coin-level fields ride the wire as
//! tagged-serialized bytes (the storage-bound midnight types
//! `QualifiedInfo`, `Info`, `Commitment`, `Nullifier` aren't directly
//! FFI-marshalable); aggregate totals come back as decimal strings
//! since `u128` doesn't fit in `UniFFI`'s lift/lower types.

use std::sync::Arc;

use moonproof_ledger::serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_wallet::shielded::balances as rust;

use crate::error::WalletError;
use crate::wallet::midnight_keys::ZswapSecretKeys;
use crate::wallet::shielded::ShieldedState;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

/// Confirmed, unspent shielded coin paired with its commitment +
/// nullifier. The `coin_bytes` field is a tagged-serialized
/// `QualifiedInfo`; `commitment_bytes` and `nullifier_bytes` are the
/// re-derived hashes ready for inclusion in a downstream proof or for
/// spotting the coin in a chain event.
#[derive(Clone, uniffi::Record)]
pub struct ShieldedAvailableCoin {
    pub coin_bytes: Vec<u8>,
    pub commitment_bytes: Vec<u8>,
    pub nullifier_bytes: Vec<u8>,
}

/// Output we've watched for that hasn't yet been confirmed on-chain.
/// `coin_bytes` is a tagged-serialized `Info`; `commitment_bytes` is
/// the re-derived commitment.
#[derive(Clone, uniffi::Record)]
pub struct ShieldedPendingCoin {
    pub coin_bytes: Vec<u8>,
    pub commitment_bytes: Vec<u8>,
}

/// Available + pending coins from one [`shielded_total_coins`] call.
///
/// Named `ShieldedCoinTotals` (not the more natural `ShieldedTotalCoins`)
/// because uniffi-bindgen-go would otherwise PascalCase-collide the
/// Record name with the free function `shielded_total_coins`. Same
/// flat-namespace constraint that drives the `query_*` rename in
/// [`crate::indexer_queries`].
#[derive(Clone, uniffi::Record)]
pub struct ShieldedCoinTotals {
    pub available: Vec<ShieldedAvailableCoin>,
    pub pending: Vec<ShieldedPendingCoin>,
}

/// Running totals for one shielded token type. `available` and
/// `pending` are decimal-string `u128` (`UniFFI` doesn't carry 128-bit
/// integers in its native types).
#[derive(Clone, uniffi::Record)]
pub struct ShieldedBalanceSummary {
    pub available: String,
    pub pending: String,
}

/// One entry in the wallet-balance map. The map structure itself can't
/// be expressed in `UniFFI` when the key is bytes / hex, so we surface a
/// list of (`token_type_hex`, summary) pairs in insertion order.
#[derive(Clone, uniffi::Record)]
pub struct ShieldedBalanceEntry {
    pub token_type_hex: String,
    pub summary: ShieldedBalanceSummary,
}

fn token_type_hex(t: &moonproof_ledger::coin_structure::coin::ShieldedTokenType) -> String {
    hex::encode(t.0 .0)
}

fn available_coin_to_ffi(c: &rust::AvailableCoin) -> Result<ShieldedAvailableCoin, WalletError> {
    Ok(ShieldedAvailableCoin {
        coin_bytes: ser(&c.coin, "ShieldedAvailableCoin.coin")?,
        commitment_bytes: ser(&c.commitment, "ShieldedAvailableCoin.commitment")?,
        nullifier_bytes: ser(&c.nullifier, "ShieldedAvailableCoin.nullifier")?,
    })
}

fn pending_coin_to_ffi(c: &rust::PendingCoin) -> Result<ShieldedPendingCoin, WalletError> {
    Ok(ShieldedPendingCoin {
        coin_bytes: ser(&c.coin, "ShieldedPendingCoin.coin")?,
        commitment_bytes: ser(&c.commitment, "ShieldedPendingCoin.commitment")?,
    })
}

/// Available coins (confirmed, not locally spent) under the given
/// state + zswap secret keys. The keys must match the keys the state
/// was initialized with.
#[uniffi::export]
pub fn shielded_available_coins(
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
) -> Result<Vec<ShieldedAvailableCoin>, WalletError> {
    let snap = state.snapshot();
    rust::available_coins(&snap, &secret_keys.inner)
        .iter()
        .map(available_coin_to_ffi)
        .collect()
}

/// Pending coins — outputs we've watched for that haven't yet been
/// confirmed on-chain.
#[uniffi::export]
pub fn shielded_pending_coins(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ShieldedState>,
) -> Result<Vec<ShieldedPendingCoin>, WalletError> {
    let snap = state.snapshot();
    rust::pending_coins(&snap)
        .iter()
        .map(pending_coin_to_ffi)
        .collect()
}

/// Available + pending coins, in that order.
#[uniffi::export]
pub fn shielded_total_coins(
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
) -> Result<ShieldedCoinTotals, WalletError> {
    let snap = state.snapshot();
    let (av, pd) = rust::total_coins(&snap, &secret_keys.inner);
    let available: Vec<_> = av
        .iter()
        .map(available_coin_to_ffi)
        .collect::<Result<_, _>>()?;
    let pending: Vec<_> = pd
        .iter()
        .map(pending_coin_to_ffi)
        .collect::<Result<_, _>>()?;
    Ok(ShieldedCoinTotals { available, pending })
}

/// Per-token-type running totals, in insertion order. Tokens with no
/// observed coins do not appear.
#[uniffi::export]
pub fn shielded_wallet_balance(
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
) -> Vec<ShieldedBalanceEntry> {
    let snap = state.snapshot();
    rust::wallet_balance(&snap, &secret_keys.inner)
        .into_iter()
        .map(|(tt, summary)| ShieldedBalanceEntry {
            token_type_hex: token_type_hex(&tt),
            summary: ShieldedBalanceSummary {
                available: summary.available.to_string(),
                pending: summary.pending.to_string(),
            },
        })
        .collect()
}

/// Combined total of an [`ShieldedBalanceSummary`] (`available + pending`),
/// saturating on `u128` overflow. Provided as a free function since
/// hosts can't add decimal strings without their own bignum.
#[uniffi::export]
#[must_use]
pub fn shielded_balance_summary_total(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    summary: ShieldedBalanceSummary,
) -> String {
    let av = summary.available.parse::<u128>().unwrap_or(0);
    let pd = summary.pending.parse::<u128>().unwrap_or(0);
    av.saturating_add(pd).to_string()
}
