//! Public value types shared across the wallet crate.
//!
//! **Amount representation.** All on-chain value arithmetic uses signed 128-bit
//! integers (`i128`). Midnight amounts are unsigned on the wire but the
//! balancer works in *imbalances* that can go negative (outputs are negative
//! obligations), so `i128` is the natural width. The range ±1.7·10³⁸ covers
//! any Midnight-scale supply by many orders of magnitude while keeping
//! arithmetic on the stack and overflow-checkable.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A token type identifier. On-chain these are hex-encoded bytes; we keep
/// them as `String` so the balancer can key on them with `IndexMap` and
/// consumers can round-trip schema values without parsing.
///
/// A newtype (rather than a bare `String`) gives us type safety on the
/// balancer's public surface without paying for hashing a wrapper struct.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TokenType(pub String);

impl TokenType {
    #[inline]
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TokenType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for TokenType {
    #[inline]
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for TokenType {
    #[inline]
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

/// Signed amount of a token (SPECK / STAR / etc.). Positive = credit to the
/// tx's local side; negative = debit.
///
/// `i128` is Copy so it propagates cheaply through the balancer loop.
pub type Amount = i128;

/// A coin / UTXO abstraction consumed by the balancer. Implementations
/// attach whatever additional identity they need (nullifier, commitment,
/// `mt_index`, etc.); the balancer only needs the token type and value.
pub trait CoinRecipe {
    fn token_type(&self) -> &TokenType;
    fn value(&self) -> Amount;
}

/// Simple concrete `CoinRecipe` useful for tests and for consumers that
/// don't need extra bookkeeping beyond (type, value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleCoin {
    pub token_type: TokenType,
    pub value: Amount,
}

impl SimpleCoin {
    #[inline]
    #[must_use]
    pub fn new(token_type: impl Into<TokenType>, value: Amount) -> Self {
        Self {
            token_type: token_type.into(),
            value,
        }
    }
}

impl CoinRecipe for SimpleCoin {
    #[inline]
    fn token_type(&self) -> &TokenType {
        &self.token_type
    }

    #[inline]
    fn value(&self) -> Amount {
        self.value
    }
}

/// Per-transaction fee model. Fees are paid in the *native* token (DUST on
/// Midnight mainnet). Each input and each output consumes a flat overhead
/// that the balancer deducts from the native-token imbalance as it runs.
///
/// Values come from chain-parameter queries (or a hard-coded test model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TransactionCostModel {
    pub input_fee_overhead: Amount,
    pub output_fee_overhead: Amount,
}

impl TransactionCostModel {
    #[inline]
    #[must_use]
    pub const fn new(input_fee_overhead: Amount, output_fee_overhead: Amount) -> Self {
        Self {
            input_fee_overhead,
            output_fee_overhead,
        }
    }

    /// Zero-cost model — useful in tests where fees aren't the focus.
    pub const ZERO: Self = Self {
        input_fee_overhead: 0,
        output_fee_overhead: 0,
    };
}
