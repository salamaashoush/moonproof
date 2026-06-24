//! Wallet value types — `TokenType`, `SimpleCoin`,
//! `TransactionCostModel`, `Amount`.
//!
//! `Amount` is a 256-bit signed newtype in Rust (`moonproof_wallet::Amount`,
//! wrapping `ethnum::I256`). `UniFFI`'s `Lift`/`Lower` traits don't cover
//! 128-bit integers (and definitely not 256-bit), so we surface amounts
//! as **decimal strings** on the FFI wire. Hosts parse into their
//! native bignum type — `int` in Python, `BigInteger` in
//! Java/Kotlin/Swift, `*big.Int` in Go.
//!
//! Marshaling delegates to the wallet's own [`Display`] / [`FromStr`]
//! impls, so the FFI side stays trivial: `Amount` → `Amount.to_string()`,
//! `String` → `Amount::from_str(s)`. The 256-bit width on the Rust side
//! is invisible to host languages — they always see decimal strings.
//!
//! [`Display`]: std::fmt::Display
//! [`FromStr`]: std::str::FromStr

use std::str::FromStr;
use std::sync::Arc;

use moonproof_wallet::{
    Amount as RustAmount, SimpleCoin as RustSimpleCoin, TokenType as RustTokenType,
    TransactionCostModel as RustTransactionCostModel,
};

use crate::error::WalletError;

/// A token type identifier. Newtype around `String` so the balancer
/// public surface stays type-safe.
#[derive(uniffi::Object)]
pub struct TokenType {
    inner: RustTokenType,
}

#[uniffi::export]
impl TokenType {
    #[uniffi::constructor]
    pub fn new(label: String) -> Arc<Self> {
        Arc::new(Self {
            inner: RustTokenType::new(label),
        })
    }

    pub fn as_str(&self) -> String {
        self.inner.as_str().to_owned()
    }
}

impl TokenType {
    pub(crate) fn from_rust(rust: RustTokenType) -> Arc<Self> {
        Arc::new(Self { inner: rust })
    }

    pub(crate) fn rust(&self) -> RustTokenType {
        self.inner.clone()
    }
}

/// Marshal a Rust `Amount` (256-bit signed) into the FFI wire shape
/// (decimal string). Delegates to the wallet's `Display` impl.
fn amount_to_decimal(value: RustAmount) -> String {
    value.to_string()
}

/// Parse a decimal string from the FFI wire into a Rust `Amount`.
/// Delegates to the wallet's `FromStr` impl, which already returns
/// `WalletError::InvalidAmount` on bad input — we just translate from
/// the wallet-crate error to this crate's FFI-facing variant.
fn decimal_to_amount(decimal: &str) -> Result<RustAmount, WalletError> {
    RustAmount::from_str(decimal).map_err(|e| WalletError::InvalidAmount {
        details: e.to_string(),
    })
}

/// Sibling-module accessor for the decimal-string → `Amount` parser.
/// Exposed so other wallet sub-modules can share the same wire-shape
/// parsing without duplicating the `WalletError::InvalidAmount`
/// mapping.
pub(crate) fn parse_decimal(decimal: &str) -> Result<RustAmount, WalletError> {
    decimal_to_amount(decimal)
}

/// Concrete `CoinRecipe` — `value` is decimal-string i256 (the
/// underlying Rust `Amount` is 256-bit signed; hosts get arbitrary-
/// precision integer support via decimal-string round-trip).
#[derive(Clone, uniffi::Record)]
pub struct SimpleCoin {
    pub token_type: Arc<TokenType>,
    pub value: String,
}

impl From<RustSimpleCoin> for SimpleCoin {
    fn from(c: RustSimpleCoin) -> Self {
        Self {
            token_type: TokenType::from_rust(c.token_type),
            value: amount_to_decimal(c.value),
        }
    }
}

impl TryFrom<SimpleCoin> for RustSimpleCoin {
    type Error = WalletError;
    fn try_from(c: SimpleCoin) -> Result<Self, Self::Error> {
        Ok(Self {
            token_type: c.token_type.rust(),
            value: decimal_to_amount(&c.value)?,
        })
    }
}

/// Per-transaction fee model. Both overhead fields are decimal-string
/// i256 (negative values are valid — outputs are debits in the
/// balancer's imbalance arithmetic).
#[derive(Debug, Clone, uniffi::Record)]
pub struct TransactionCostModel {
    pub input_fee_overhead: String,
    pub output_fee_overhead: String,
}

impl From<RustTransactionCostModel> for TransactionCostModel {
    fn from(m: RustTransactionCostModel) -> Self {
        Self {
            input_fee_overhead: amount_to_decimal(m.input_fee_overhead),
            output_fee_overhead: amount_to_decimal(m.output_fee_overhead),
        }
    }
}

impl TryFrom<TransactionCostModel> for RustTransactionCostModel {
    type Error = WalletError;
    fn try_from(m: TransactionCostModel) -> Result<Self, Self::Error> {
        Ok(Self {
            input_fee_overhead: decimal_to_amount(&m.input_fee_overhead)?,
            output_fee_overhead: decimal_to_amount(&m.output_fee_overhead)?,
        })
    }
}

/// `TransactionCostModel::ZERO` — zero-cost model used in tests / when
/// fees aren't relevant.
#[uniffi::export]
#[must_use]
pub fn transaction_cost_model_zero() -> TransactionCostModel {
    RustTransactionCostModel::ZERO.into()
}

/// Build a `SimpleCoin` from a token label and decimal-string amount —
/// convenience helper for hosts that want one constructor instead of
/// the dictionary literal.
#[uniffi::export]
pub fn simple_coin_from_decimal(
    token_label: String,
    amount: String,
) -> Result<SimpleCoin, WalletError> {
    decimal_to_amount(&amount)?;
    Ok(SimpleCoin {
        token_type: TokenType::from_rust(RustTokenType::new(token_label)),
        value: amount,
    })
}
