//! Wallet value types — `TokenType`, `SimpleCoin`, `TransactionCostModel`,
//! parseAmount.
//!
//! Mirrors `moonproof_wallet::types`. `Amount` (256-bit signed) and
//! `u128` quantities ride as decimal strings — NAPI-RS doesn't have a
//! native 128/256-bit integer surface, so we use the same wire-shape
//! convention every Moonproof binding uses.

use moonproof_wallet::types::parse_amount as rust_parse_amount;
use moonproof_wallet::{
    Amount as RustAmount, SimpleCoin as RustSimpleCoin, TokenType as RustTokenType,
    TransactionCostModel as RustTransactionCostModel,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// TokenType
// ============================================================================

/// Token type identifier — newtype around a string label so the
/// balancer's coin-grouping arithmetic stays type-safe. The canonical
/// label for the native NIGHT token is `"native"`; any other label is
/// either a 64-character hex of the 32-byte ledger token type or an
/// alias the wallet recognizes.
#[napi(object)]
#[derive(Clone)]
pub struct TokenType {
    pub label: String,
}

impl From<RustTokenType> for TokenType {
    fn from(v: RustTokenType) -> Self {
        Self { label: v.0 }
    }
}

impl From<TokenType> for RustTokenType {
    fn from(v: TokenType) -> Self {
        RustTokenType::new(v.label)
    }
}

/// Construct a `TokenType`. Trims whitespace; refuses an empty label.
#[napi]
pub fn make_token_type(label: String) -> TokenType {
    RustTokenType::new(label).into()
}

// ============================================================================
// Amount — 256-bit signed integer carried as decimal string
// ============================================================================

/// Parse a decimal-string amount. Accepts negative values. Errors on
/// non-digit input.
#[napi]
pub fn parse_amount(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<String> {
    let amt =
        rust_parse_amount(&s).map_err(|e| Error::from_reason(format!("parse_amount: {e}")))?;
    Ok(amt.to_string())
}

/// Format a decimal-string amount as decimal (round-trip helper —
/// strips leading zeros, normalises sign-zero).
#[napi]
pub fn normalize_amount(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<String> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("normalize_amount: {e}")))?;
    Ok(amt.to_string())
}

/// Build a positive amount from a `u128` decimal string.
#[napi]
pub fn amount_from_u128(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: String,
) -> Result<String> {
    let v: u128 = value
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_from_u128: {e}")))?;
    Ok(RustAmount::from_u128(v).to_string())
}

/// Build a (possibly negative) amount from an `i128` decimal string.
#[napi]
pub fn amount_from_i128(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    value: String,
) -> Result<String> {
    let v: i128 = value
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_from_i128: {e}")))?;
    Ok(RustAmount::from_i128(v).to_string())
}

/// Try to project an amount onto `u128`. Returns `null` if the amount
/// is negative or larger than `u128::MAX`.
#[napi]
pub fn amount_try_to_u128(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<Option<String>> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_try_to_u128: {e}")))?;
    Ok(amt.try_to_u128().map(|v| v.to_string()))
}

/// Try to project an amount onto `i128`. Returns `null` on overflow.
#[napi]
pub fn amount_try_to_i128(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<Option<String>> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_try_to_i128: {e}")))?;
    Ok(amt.try_to_i128().map(|v| v.to_string()))
}

/// Sign predicate: positive (excludes zero).
#[napi]
pub fn amount_is_positive(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<bool> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_is_positive: {e}")))?;
    Ok(amt.is_positive())
}

/// Sign predicate: negative.
#[napi]
pub fn amount_is_negative(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<bool> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_is_negative: {e}")))?;
    Ok(amt.is_negative())
}

/// Sign predicate: zero.
#[napi]
pub fn amount_is_zero(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<bool> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_is_zero: {e}")))?;
    Ok(amt.is_zero())
}

/// Absolute value.
#[napi]
pub fn amount_abs(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<String> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_abs: {e}")))?;
    Ok(amt.abs().to_string())
}

/// Checked add — returns `null` on overflow.
#[napi]
pub fn amount_checked_add(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    a: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    b: String,
) -> Result<Option<String>> {
    let a: RustAmount = a
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_add.a: {e}")))?;
    let b: RustAmount = b
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_add.b: {e}")))?;
    Ok(a.checked_add(b).map(|v| v.to_string()))
}

/// Checked subtract — returns `null` on overflow.
#[napi]
pub fn amount_checked_sub(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    a: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    b: String,
) -> Result<Option<String>> {
    let a: RustAmount = a
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_sub.a: {e}")))?;
    let b: RustAmount = b
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_sub.b: {e}")))?;
    Ok(a.checked_sub(b).map(|v| v.to_string()))
}

/// Checked multiply — returns `null` on overflow.
#[napi]
pub fn amount_checked_mul(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    a: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    b: String,
) -> Result<Option<String>> {
    let a: RustAmount = a
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_mul.a: {e}")))?;
    let b: RustAmount = b
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_mul.b: {e}")))?;
    Ok(a.checked_mul(b).map(|v| v.to_string()))
}

/// Checked negate — returns `null` for `i256::MIN` (no two's-complement
/// counterpart).
#[napi]
pub fn amount_checked_neg(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    s: String,
) -> Result<Option<String>> {
    let amt: RustAmount = s
        .parse()
        .map_err(|e| Error::from_reason(format!("amount_checked_neg: {e}")))?;
    Ok(amt.checked_neg().map(|v| v.to_string()))
}

// ============================================================================
// SimpleCoin
// ============================================================================

/// `(token_type, value)` pair — the wallet's most basic coin record.
#[napi(object)]
#[derive(Clone)]
pub struct SimpleCoin {
    pub token_type: TokenType,
    /// Decimal-string `Amount`.
    pub value: String,
}

impl From<RustSimpleCoin> for SimpleCoin {
    fn from(v: RustSimpleCoin) -> Self {
        Self {
            token_type: v.token_type.into(),
            value: v.value.to_string(),
        }
    }
}

impl TryFrom<SimpleCoin> for RustSimpleCoin {
    type Error = napi::Error;
    fn try_from(v: SimpleCoin) -> napi::Result<Self> {
        let value: RustAmount = v
            .value
            .parse()
            .map_err(|e| Error::from_reason(format!("SimpleCoin.value: {e}")))?;
        Ok(RustSimpleCoin::new(
            RustTokenType::from(v.token_type),
            value,
        ))
    }
}

// ============================================================================
// TransactionCostModel
// ============================================================================

/// Per-transaction fee overhead model. Both fields are decimal-string
/// `Amount`s (signed; the balancer's imbalance arithmetic uses signed
/// arithmetic internally).
#[napi(object)]
#[derive(Clone)]
pub struct TransactionCostModel {
    pub input_fee_overhead: String,
    pub output_fee_overhead: String,
}

impl From<RustTransactionCostModel> for TransactionCostModel {
    fn from(v: RustTransactionCostModel) -> Self {
        Self {
            input_fee_overhead: v.input_fee_overhead.to_string(),
            output_fee_overhead: v.output_fee_overhead.to_string(),
        }
    }
}

impl TryFrom<TransactionCostModel> for RustTransactionCostModel {
    type Error = napi::Error;
    fn try_from(v: TransactionCostModel) -> napi::Result<Self> {
        let i: RustAmount = v.input_fee_overhead.parse().map_err(|e| {
            Error::from_reason(format!("TransactionCostModel.input_fee_overhead: {e}"))
        })?;
        let o: RustAmount = v.output_fee_overhead.parse().map_err(|e| {
            Error::from_reason(format!("TransactionCostModel.output_fee_overhead: {e}"))
        })?;
        Ok(RustTransactionCostModel::new(i, o))
    }
}

/// Zero-cost cost model — useful for tests where fees aren't the focus.
#[napi]
#[must_use]
pub fn transaction_cost_model_zero() -> TransactionCostModel {
    RustTransactionCostModel::ZERO.into()
}
