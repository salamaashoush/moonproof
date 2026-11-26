//! Balancer surface — `Imbalances`, `OutputRecipe`, `BalanceRecipeSimple`,
//! and a `balance_simple_coins` entry point monomorphized on
//! `SimpleCoin → SimpleCoin` with the default smallest-first selector.
//!
//! The Rust balancer is generic over `(TInput, TOutput)` and threads a
//! `FnMut(OutputRecipe) -> TOutput` callback so callers can mint
//! domain-specific output types (shielded `CoinInfo`, unshielded
//! `UnshieldedOutputSpec`, etc.). `UniFFI` cannot model either generics
//! or closures-with-return-values directly, so the FFI surface fixes
//! both type parameters to [`super::types::SimpleCoin`] and pins the
//! default [`moonproof_wallet::SmallestFirstSelector`]. Hosts that
//! need richer balancing reach for the higher-level transfer/swap
//! recipe builders in [`crate::wallet`] (which internally drive
//! `balance` with the appropriate output factories) — those expose
//! domain-correct shapes without forcing the host through a callback.
//!
//! `CounterOffer<TInput, TOutput>` is the internal mutable state the
//! balancer drives toward the target imbalance set. It's intentionally
//! NOT mirrored in FFI: every public observation it offers
//! (`inputs()`, `outputs()`, `imbalance_for()`, `target_for()`) is
//! reachable from the resulting [`BalanceRecipeSimple`] plus the
//! caller's own `Imbalances` snapshot, so a `CounterOffer` wrapper would
//! add a stateful handle without exposing capability the recipe
//! doesn't already give.

use std::sync::{Arc, Mutex};

use moonproof_wallet::{
    balance as rust_balance, BalanceRequest, Imbalances as RustImbalances,
    OutputRecipe as RustOutputRecipe, SimpleCoin as RustSimpleCoin, SmallestFirstSelector,
};

use crate::error::WalletError;
use crate::wallet::types::{SimpleCoin, TokenType, TransactionCostModel};

/// Token-wise imbalance map used as input to the balancer.
///
/// Mutable handle — `set` / `merge_in` / `ensure_zeros_for` operate
/// in-place. Construct via [`Imbalances::new`] (empty),
/// [`Imbalances::from_entry`] (single token) or
/// [`Imbalances::from_entries`] (sums duplicates per the TS reference).
#[derive(uniffi::Object)]
pub struct Imbalances {
    inner: Mutex<RustImbalances>,
}

impl Imbalances {
    pub(crate) fn snapshot(&self) -> RustImbalances {
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .clone()
    }
}

/// One `(token, decimal-amount)` entry used by
/// [`Imbalances::from_entries`]. `value` is decimal-string i256.
#[derive(uniffi::Record)]
pub struct ImbalanceEntry {
    pub token_type: Arc<TokenType>,
    pub value: String,
}

#[uniffi::export]
impl Imbalances {
    /// Empty imbalance map.
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(RustImbalances::new()),
        })
    }

    /// Build from a single `(token, decimal-amount)` pair.
    #[uniffi::constructor]
    pub fn from_entry(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        value: String,
    ) -> Result<Arc<Self>, WalletError> {
        let amount = super::types::parse_decimal(&value)?;
        Ok(Arc::new(Self {
            inner: Mutex::new(RustImbalances::from_entry(token.rust(), amount)),
        }))
    }

    /// Build by summing values per token. Duplicate keys accumulate
    /// (matches the TS reference's `fromEntries` semantics).
    #[uniffi::constructor]
    pub fn from_entries(entries: Vec<ImbalanceEntry>) -> Result<Arc<Self>, WalletError> {
        let mut rust = RustImbalances::new();
        for e in entries {
            let amount = super::types::parse_decimal(&e.value)?;
            let token = e.token_type.rust();
            let cur = rust.get(&token);
            rust.set(token, cur + amount);
        }
        Ok(Arc::new(Self {
            inner: Mutex::new(rust),
        }))
    }

    /// Read the current imbalance for `token` (decimal string,
    /// defaults to "0").
    #[must_use]
    pub fn get(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
    ) -> String {
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .get(&token.rust())
            .to_string()
    }

    /// Replace the imbalance for `token` with `value` (decimal string).
    pub fn set(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        value: String,
    ) -> Result<(), WalletError> {
        let amount = super::types::parse_decimal(&value)?;
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .set(token.rust(), amount);
        Ok(())
    }

    /// Number of tokens tracked.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.inner.lock().expect("Imbalances mutex poisoned").len() as u64
    }

    /// True iff no tokens are tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .is_empty()
    }

    /// Return entries in insertion order. Each `value` is a
    /// decimal-string i256.
    #[must_use]
    pub fn entries(&self) -> Vec<ImbalanceEntry> {
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .iter()
            .map(|(k, v)| ImbalanceEntry {
                token_type: TokenType::from_rust(k.clone()),
                value: v.to_string(),
            })
            .collect()
    }

    /// Sum the imbalances from `other` into `self`. Tokens present
    /// only in `other` are inserted; shared tokens are added; resulting
    /// zeros are pruned.
    pub fn merge_in(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        other: Arc<Imbalances>,
    ) {
        let snapshot = other
            .inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .clone();
        self.inner
            .lock()
            .expect("Imbalances mutex poisoned")
            .merge_in(&snapshot);
    }
}

/// Output specification produced by the balancer — the (token, value)
/// the caller's higher-level builder will mint into a domain output.
#[derive(uniffi::Record, Clone)]
pub struct OutputRecipe {
    pub token_type: Arc<TokenType>,
    pub value: String,
}

impl From<RustOutputRecipe> for OutputRecipe {
    fn from(o: RustOutputRecipe) -> Self {
        Self {
            token_type: TokenType::from_rust(o.token_type),
            value: o.value.to_string(),
        }
    }
}

/// Result of [`balance_simple_coins`] — selected inputs and produced
/// change outputs, both as [`SimpleCoin`].
#[derive(uniffi::Record, Clone)]
pub struct BalanceRecipeSimple {
    pub inputs: Vec<SimpleCoin>,
    pub outputs: Vec<SimpleCoin>,
}

/// Run the greedy + counter-offer balancer with `SimpleCoin` inputs
/// and outputs and the default smallest-first selector. Returns a
/// concrete recipe; throws [`WalletError::InsufficientFunds`] when no
/// candidate coin can close a deficit.
#[uniffi::export]
pub fn balance_simple_coins(
    coins: Vec<SimpleCoin>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    initial_imbalances: Arc<Imbalances>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    target_imbalances: Arc<Imbalances>,
    cost_model: TransactionCostModel,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    fee_token: Arc<TokenType>,
) -> Result<BalanceRecipeSimple, WalletError> {
    let coins: Vec<RustSimpleCoin> = coins
        .into_iter()
        .map(RustSimpleCoin::try_from)
        .collect::<Result<_, _>>()?;
    let cm = cost_model.try_into()?;

    let recipe = rust_balance(BalanceRequest {
        coins,
        initial_imbalances: initial_imbalances.snapshot(),
        target_imbalances: target_imbalances.snapshot(),
        cost_model: cm,
        fee_token: fee_token.rust(),
        selector: &SmallestFirstSelector,
        create_output: |o: RustOutputRecipe| RustSimpleCoin::new(o.token_type, o.value),
        is_coin_equal: |a, b| a == b,
    })?;

    Ok(BalanceRecipeSimple {
        inputs: recipe.inputs.into_iter().map(SimpleCoin::from).collect(),
        outputs: recipe.outputs.into_iter().map(SimpleCoin::from).collect(),
    })
}
