//! Pure dust recipe types + builders.
//!
//! Mirrors `moonproof_wallet::dust::transacting`. Recipes are pure
//! data — no I/O, no clocks, no transaction-shape construction. The
//! ledger-shape conversions live in [`crate::wallet::dust_ledger`].
//!
//! ## Storage-bound types ride as bytes
//!
//! [`QualifiedDustOutput`](moonproof_ledger::ledger::dust::QualifiedDustOutput)
//! is `Storable<Db>`-bound, so the [`CoinWithFee`] record carries it
//! as a tagged-serialized `utxo_bytes` slot. This matches the
//! convention `dust_balances` already uses for `DustFullInfo.token_bytes`.
//!
//! ## Numbers
//!
//! `u128` quantities (`fee`, `total_fee`, `allow_fee_payment`,
//! `*_change_value`) ride as decimal strings — `UniFFI` doesn't support
//! 128-bit integers, so the wallet's wire-shape convention extends here.
//! Timestamps ride as `u64` seconds since UNIX epoch.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::dust::QualifiedDustOutput;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_wallet::dust::{
    build_dust_generation_recipe as rust_build_dust_generation_recipe,
    compute_fee_balancing_recipe as rust_compute_fee_balancing_recipe,
    find_available_segment_id as rust_find_available_segment_id,
    next_segment_id_after as rust_next_segment_id_after, CoinWithFee as RustCoinWithFee,
    DustBalancingRecipe as RustDustBalancingRecipe,
    DustGenerationRecipe as RustDustGenerationRecipe,
    DustRegistrationSpec as RustDustRegistrationSpec,
};
use moonproof_wallet::WalletError as RustWalletError;

use crate::error::WalletError;
use crate::wallet::dust::DustState;
use crate::wallet::midnight_keys::DustPublicKey;
use crate::wallet::unshielded::UtxoWithMeta;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(256);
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

fn parse_u128(s: &str, context: &'static str) -> Result<u128, WalletError> {
    s.parse::<u128>().map_err(|e| WalletError::InvalidAmount {
        details: format!("{context}: {e}"),
    })
}

// =============================================================================
// DustRegistrationSpec — register / deregister with optional fee headroom.
// =============================================================================

/// Per-registration spec for one NIGHT key.
///
/// `dust_address` is `Some` for *register* and `None` for *deregister*.
/// `allow_fee_payment` is the maximum dust the registration is willing
/// to advance to cover the containing transaction's fee — `"0"` for
/// deregister.
#[derive(Clone, uniffi::Record)]
pub struct DustRegistrationSpec {
    pub dust_address: Option<Arc<DustPublicKey>>,
    pub allow_fee_payment: String,
}

impl DustRegistrationSpec {
    pub(crate) fn into_rust(self) -> Result<RustDustRegistrationSpec, WalletError> {
        Ok(RustDustRegistrationSpec {
            dust_address: self.dust_address.as_ref().map(|k| k.inner),
            allow_fee_payment: parse_u128(
                &self.allow_fee_payment,
                "DustRegistrationSpec.allow_fee_payment",
            )?,
        })
    }

    pub(crate) fn from_rust(value: RustDustRegistrationSpec) -> Self {
        Self {
            dust_address: value
                .dust_address
                .map(|k| Arc::new(DustPublicKey { inner: k })),
            allow_fee_payment: value.allow_fee_payment.to_string(),
        }
    }
}

// =============================================================================
// DustGenerationRecipe — register/deregister NIGHT UTXOs for dust gen.
// =============================================================================

/// Output of [`build_dust_generation_recipe`]. Inputs split into
/// guaranteed (highest yield) + fallible sections; one
/// [`DustRegistrationSpec`] per registration in the action.
#[derive(Clone, uniffi::Record)]
pub struct DustGenerationRecipe {
    pub guaranteed_inputs: Vec<UtxoWithMeta>,
    pub fallible_inputs: Vec<UtxoWithMeta>,
    pub guaranteed_change_value: String,
    pub fallible_change_value: String,
    pub registration: DustRegistrationSpec,
    pub ctime_secs: u64,
}

impl DustGenerationRecipe {
    pub(crate) fn into_rust(self) -> Result<RustDustGenerationRecipe, WalletError> {
        let guaranteed_inputs = self
            .guaranteed_inputs
            .into_iter()
            .map(moonproof_wallet::UtxoWithMeta::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let fallible_inputs = self
            .fallible_inputs
            .into_iter()
            .map(moonproof_wallet::UtxoWithMeta::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RustDustGenerationRecipe {
            guaranteed_inputs,
            fallible_inputs,
            guaranteed_change_value: parse_u128(
                &self.guaranteed_change_value,
                "DustGenerationRecipe.guaranteed_change_value",
            )?,
            fallible_change_value: parse_u128(
                &self.fallible_change_value,
                "DustGenerationRecipe.fallible_change_value",
            )?,
            registration: self.registration.into_rust()?,
            ctime: Timestamp::from_secs(self.ctime_secs),
        })
    }

    pub(crate) fn from_rust(value: RustDustGenerationRecipe) -> Self {
        Self {
            guaranteed_inputs: value
                .guaranteed_inputs
                .into_iter()
                .map(UtxoWithMeta::from)
                .collect(),
            fallible_inputs: value
                .fallible_inputs
                .into_iter()
                .map(UtxoWithMeta::from)
                .collect(),
            guaranteed_change_value: value.guaranteed_change_value.to_string(),
            fallible_change_value: value.fallible_change_value.to_string(),
            registration: DustRegistrationSpec::from_rust(value.registration),
            ctime_secs: value.ctime.to_secs(),
        }
    }
}

// =============================================================================
// CoinWithFee — picked dust output + the fee fraction it covers.
// =============================================================================

/// One picked dust coin (carried as tagged-serialized
/// `QualifiedDustOutput` bytes) plus the fee draw assigned to it by
/// [`compute_fee_balancing_recipe`].
#[derive(Clone, uniffi::Record)]
pub struct CoinWithFee {
    pub utxo_bytes: Vec<u8>,
    pub fee: String,
}

impl CoinWithFee {
    pub(crate) fn into_rust(self) -> Result<RustCoinWithFee, WalletError> {
        let utxo: QualifiedDustOutput = de(&self.utxo_bytes, "CoinWithFee.utxo")?;
        let fee = parse_u128(&self.fee, "CoinWithFee.fee")?;
        Ok(RustCoinWithFee::new(utxo, fee))
    }

    pub(crate) fn from_rust(value: RustCoinWithFee) -> Result<Self, WalletError> {
        Ok(Self {
            utxo_bytes: ser(&value.utxo, "CoinWithFee.utxo")?,
            fee: value.fee.to_string(),
        })
    }
}

// =============================================================================
// DustBalancingRecipe — output of compute_fee_balancing_recipe.
// =============================================================================

/// Output of [`compute_fee_balancing_recipe`].
///
/// Empty `inputs` iff the existing transactions already balance dust
/// (rare). `total_fee` is the converged dust fee in specks.
#[derive(Clone, uniffi::Record)]
pub struct DustBalancingRecipe {
    pub inputs: Vec<CoinWithFee>,
    pub total_fee: String,
}

impl DustBalancingRecipe {
    pub(crate) fn into_rust(self) -> Result<RustDustBalancingRecipe, WalletError> {
        let inputs = self
            .inputs
            .into_iter()
            .map(CoinWithFee::into_rust)
            .collect::<Result<Vec<_>, _>>()?;
        let total_fee = parse_u128(&self.total_fee, "DustBalancingRecipe.total_fee")?;
        Ok(RustDustBalancingRecipe { inputs, total_fee })
    }

    pub(crate) fn from_rust(value: RustDustBalancingRecipe) -> Result<Self, WalletError> {
        let inputs = value
            .inputs
            .into_iter()
            .map(CoinWithFee::from_rust)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            inputs,
            total_fee: value.total_fee.to_string(),
        })
    }
}

// =============================================================================
// build_dust_generation_recipe.
// =============================================================================

/// Build a [`DustGenerationRecipe`] for registering or deregistering
/// the supplied NIGHT UTXOs against the wallet's dust public key.
///
/// `dust_receiver`: `Some(pk)` for register, `None` for deregister.
/// `night_utxos`: the wallet's available NIGHT UTXOs to register.
/// `current_time_secs`: timestamp seconds — stamped on the recipe's
/// `ctime` slot.
///
/// Empty `night_utxos` produces an "address-only" registration recipe
/// (no NIGHT inputs, just one `DustActions::registrations` entry).
#[uniffi::export]
pub fn build_dust_generation_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    night_utxos: Vec<UtxoWithMeta>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    dust_receiver: Option<Arc<DustPublicKey>>,
    current_time_secs: u64,
) -> Result<DustGenerationRecipe, WalletError> {
    let snap = state.snapshot();
    let rust_utxos = night_utxos
        .into_iter()
        .map(moonproof_wallet::UtxoWithMeta::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let receiver = dust_receiver.as_ref().map(|k| k.inner);
    let recipe = rust_build_dust_generation_recipe(
        &snap,
        &rust_utxos,
        receiver,
        Timestamp::from_secs(current_time_secs),
    )
    .map_err(WalletError::from)?;
    Ok(DustGenerationRecipe::from_rust(recipe))
}

// =============================================================================
// compute_fee_balancing_recipe — callback-driven fee convergence loop.
// =============================================================================

/// Host-supplied estimator that returns the merged-tx fee for a given
/// candidate set of dust coins. The wallet crate's pure logic loop calls
/// this on each iteration of its convergence search.
///
/// **`Send + Sync` mandated**: the inner loop holds the closure across
/// `await` points only in the async wallet flow; serial here, but the
/// trait is marked `Send + Sync` to keep the host-callback contract
/// uniform across moonproof.
#[uniffi::export(with_foreign)]
pub trait DustFeeEstimator: Send + Sync {
    /// Estimate the merged fee for a candidate `picked` set of dust
    /// coins. Return value is a decimal-string `u128`. Errors should
    /// surface as [`WalletError::Dust`].
    fn estimate(&self, picked: Vec<CoinWithFee>) -> Result<String, WalletError>;
}

/// Find the minimum-set of dust coins whose accrued value covers the
/// fee of the existing-tx-set + a balancing intent that spends them.
/// Iteratively invokes `estimator` until the picked set covers the
/// resulting fee.
///
/// `initial_fee` is the unbalanced-tx fee (decimal `u128`); pass `"0"`
/// when the existing set is already balanced apart from the dust deficit.
#[uniffi::export]
pub fn compute_fee_balancing_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    initial_fee: String,
    current_time_secs: u64,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    estimator: std::sync::Arc<dyn DustFeeEstimator>,
) -> Result<DustBalancingRecipe, WalletError> {
    let snap = state.snapshot();
    let initial_fee = parse_u128(&initial_fee, "compute_fee_balancing_recipe.initial_fee")?;
    let now = Timestamp::from_secs(current_time_secs);

    let recipe = rust_compute_fee_balancing_recipe(
        &snap,
        initial_fee,
        now,
        |picked| -> moonproof_wallet::error::Result<u128> {
            let ffi_picked = picked
                .iter()
                .map(|c| CoinWithFee::from_rust(*c))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e: WalletError| {
                    RustWalletError::Dust(format!("compute_fee_balancing_recipe: {e}"))
                })?;
            let estimate = estimator.estimate(ffi_picked).map_err(|e| {
                RustWalletError::Dust(format!("compute_fee_balancing_recipe.estimator: {e}"))
            })?;
            estimate.parse::<u128>().map_err(|e| {
                RustWalletError::Dust(format!(
                    "compute_fee_balancing_recipe.estimator returned non-u128 `{estimate}`: {e}"
                ))
            })
        },
    )
    .map_err(WalletError::from)?;

    DustBalancingRecipe::from_rust(recipe)
}

// =============================================================================
// Segment-id helpers.
// =============================================================================

/// Find the lowest unused segment id in `[1, 65_535]` for a balancing
/// intent that's about to be merged into the supplied set of existing
/// segment ids. Segment 0 is reserved for the guaranteed section and
/// is never returned.
#[uniffi::export]
#[must_use]
pub fn find_available_segment_id(used: Vec<u16>) -> Option<u16> {
    let set: std::collections::BTreeSet<u16> = used.into_iter().collect();
    rust_find_available_segment_id(&set)
}

/// Convenience over [`find_available_segment_id`] when callers carry
/// the used segment ids as a flat list (no de-dup needed).
#[uniffi::export]
#[must_use]
pub fn next_segment_id_after(used_segments: Vec<u16>) -> Option<u16> {
    rust_next_segment_id_after(used_segments)
}
