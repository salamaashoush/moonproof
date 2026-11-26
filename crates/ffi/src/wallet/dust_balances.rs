//! Read-only projections over [`crate::wallet::dust::DustState`].
//!
//! Mirrors `moonproof_wallet::dust::balances` —
//! [`available_coins`], [`pending_coins`], [`total_coins`],
//! [`available_coins_with_generated_dust`], [`generation_info`],
//! [`estimate_dust_generation`], [`split_night_utxos`].
//!
//! Storage-bound midnight types (`QualifiedDustOutput`,
//! `DustGenerationInfo`) ride the wire as tagged-serialized bytes;
//! `u128` values surface as decimal strings; `Timestamp` surfaces as
//! seconds-since-UNIX-epoch (`u64`).

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::serialize::{tagged_serialize, Serializable, Tagged};
use moonproof_wallet::dust::balances as rust;

use crate::error::WalletError;
use crate::wallet::dust::DustState;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

/// Generation snapshot for a dust UTXO at one moment in time.
/// `dtime_secs` is `None` while the backing NIGHT is unspent (still
/// generating); once the NIGHT is spent, `dtime_secs` is populated and
/// decay has begun.
#[derive(Clone, uniffi::Record)]
pub struct DustGenerationDetails {
    pub dtime_secs: Option<u64>,
    pub max_cap: String,
    pub max_cap_reached_at_secs: u64,
    pub generated_now: String,
    pub rate: String,
}

impl From<rust::DustGenerationDetails> for DustGenerationDetails {
    fn from(v: rust::DustGenerationDetails) -> Self {
        Self {
            dtime_secs: v.dtime.map(Timestamp::to_secs),
            max_cap: v.max_cap.to_string(),
            max_cap_reached_at_secs: v.max_cap_reached_at.to_secs(),
            generated_now: v.generated_now.to_string(),
            rate: v.rate.to_string(),
        }
    }
}

/// A dust UTXO together with its generation snapshot. `token_bytes`
/// is a tagged-serialized `QualifiedDustOutput`.
#[derive(Clone, uniffi::Record)]
pub struct DustFullInfo {
    pub token_bytes: Vec<u8>,
    pub details: DustGenerationDetails,
}

impl DustFullInfo {
    fn from_rust(v: rust::DustFullInfo) -> Result<Self, WalletError> {
        Ok(Self {
            token_bytes: ser(&v.token, "DustFullInfo.token")?,
            details: v.details.into(),
        })
    }
}

/// NIGHT UTXO carrying just the metadata needed for dust estimation:
/// value (decimal `u128`), creation time, and registration flag.
#[derive(Clone, uniffi::Record)]
pub struct NightUtxoForDust {
    pub value: String,
    pub ctime_secs: u64,
    pub registered_for_dust_generation: bool,
}

impl NightUtxoForDust {
    fn into_rust(self) -> Result<rust::NightUtxoForDust, WalletError> {
        let value = self
            .value
            .parse::<u128>()
            .map_err(|e| WalletError::InvalidAmount {
                details: format!("NightUtxoForDust.value: {e}"),
            })?;
        Ok(rust::NightUtxoForDust::new(
            value,
            Timestamp::from_secs(self.ctime_secs),
            self.registered_for_dust_generation,
        ))
    }
}

impl From<rust::NightUtxoForDust> for NightUtxoForDust {
    fn from(v: rust::NightUtxoForDust) -> Self {
        Self {
            value: v.value.to_string(),
            ctime_secs: v.ctime.to_secs(),
            registered_for_dust_generation: v.registered_for_dust_generation,
        }
    }
}

/// `(NIGHT UTXO, projected dust details)` pair returned by
/// [`estimate_dust_generation`] and consumed by [`split_night_utxos`].
#[derive(Clone, uniffi::Record)]
pub struct UtxoWithDustEstimate {
    pub utxo: NightUtxoForDust,
    pub dust: DustGenerationDetails,
}

/// Pair of UTXO lists returned by [`split_night_utxos`].
#[derive(Clone, uniffi::Record)]
pub struct SplitNightUtxos {
    pub guaranteed: Vec<UtxoWithDustEstimate>,
    pub fallible: Vec<UtxoWithDustEstimate>,
}

/// Available coins (non-pending) at the queried time, or at the
/// state's local sync time if `time_secs` is `None`.
#[uniffi::export]
pub fn dust_available_coins(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    time_secs: Option<u64>,
) -> Result<Vec<DustFullInfo>, WalletError> {
    let snap = state.snapshot();
    let time = time_secs.map(Timestamp::from_secs);
    rust::available_coins(&snap, time)
        .into_iter()
        .map(DustFullInfo::from_rust)
        .collect()
}

/// Pending dust coins — submitted but not yet chain-confirmed.
#[uniffi::export]
pub fn dust_pending_coins(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    time_secs: Option<u64>,
) -> Result<Vec<DustFullInfo>, WalletError> {
    let snap = state.snapshot();
    let time = time_secs.map(Timestamp::from_secs);
    rust::pending_coins(&snap, time)
        .into_iter()
        .map(DustFullInfo::from_rust)
        .collect()
}

/// Available + pending coins (concatenation of [`dust_available_coins`]
/// then [`dust_pending_coins`]).
#[uniffi::export]
pub fn dust_total_coins(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    time_secs: Option<u64>,
) -> Result<Vec<DustFullInfo>, WalletError> {
    let snap = state.snapshot();
    let time = time_secs.map(Timestamp::from_secs);
    rust::total_coins(&snap, time)
        .into_iter()
        .map(DustFullInfo::from_rust)
        .collect()
}

/// Pair of `(qualified_dust_output_bytes, generated_dust_decimal)` for
/// every available coin at the given time. The decimal field is the
/// figure callers care about for fee balancing.
#[derive(Clone, uniffi::Record)]
pub struct DustCoinWithGenerated {
    pub token_bytes: Vec<u8>,
    pub generated_now: String,
}

#[uniffi::export]
pub fn dust_available_coins_with_generated_dust(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    time_secs: u64,
) -> Result<Vec<DustCoinWithGenerated>, WalletError> {
    let snap = state.snapshot();
    rust::available_coins_with_generated_dust(&snap, Timestamp::from_secs(time_secs))
        .into_iter()
        .map(|(token, generated_now)| {
            Ok(DustCoinWithGenerated {
                token_bytes: ser(&token, "DustCoinWithGenerated.token")?,
                generated_now: generated_now.to_string(),
            })
        })
        .collect()
}

/// Tagged-serialized `DustGenerationInfo` for the given dust coin's
/// backing NIGHT, or `None` if the wallet hasn't synced past the
/// registration that produced it. `coin_bytes` is the tagged-serialized
/// `QualifiedDustOutput` from [`dust_available_coins`] or similar.
#[uniffi::export]
pub fn dust_generation_info(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    coin_bytes: Vec<u8>,
) -> Result<Option<Vec<u8>>, WalletError> {
    let coin: moonproof_ledger::ledger::dust::QualifiedDustOutput =
        moonproof_ledger::serialize::tagged_deserialize(&mut coin_bytes.as_slice()).map_err(|e| {
            WalletError::Serialization {
                details: format!("dust_generation_info: deserialize coin: {e}"),
            }
        })?;
    let snap = state.snapshot();
    let info = rust::generation_info(&snap, &coin);
    match info {
        None => Ok(None),
        Some(info) => Ok(Some(ser(&info, "dust_generation_info")?)),
    }
}

/// Project dust generation for a list of NIGHT UTXOs as if they had
/// backed dust generation since their `ctime`. Used by registration
/// callers to pre-compute fee headroom.
#[uniffi::export]
pub fn dust_estimate_dust_generation(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    night_utxos: Vec<NightUtxoForDust>,
    current_time_secs: u64,
) -> Result<Vec<UtxoWithDustEstimate>, WalletError> {
    let rust_utxos: Vec<rust::NightUtxoForDust> = night_utxos
        .into_iter()
        .map(NightUtxoForDust::into_rust)
        .collect::<Result<_, _>>()?;
    let snap = state.snapshot();
    let estimates =
        rust::estimate_dust_generation(&snap, &rust_utxos, Timestamp::from_secs(current_time_secs));
    Ok(estimates
        .into_iter()
        .map(|e| UtxoWithDustEstimate {
            utxo: e.utxo.into(),
            dust: e.dust.into(),
        })
        .collect())
}

/// Split UTXOs into the `guaranteed` (one UTXO — highest yield) and
/// `fallible` (everything else) sections an unshielded offer expects.
#[uniffi::export]
#[must_use]
pub fn dust_split_night_utxos(utxos: Vec<UtxoWithDustEstimate>) -> SplitNightUtxos {
    // Convert FFI -> rust -> FFI to reuse the wallet crate's sort logic.
    let rust_utxos: Vec<rust::UtxoWithDustEstimate<rust::NightUtxoForDust>> = utxos
        .into_iter()
        .map(|u| rust::UtxoWithDustEstimate {
            utxo: rust::NightUtxoForDust::new(
                u.utxo.value.parse().unwrap_or(0),
                Timestamp::from_secs(u.utxo.ctime_secs),
                u.utxo.registered_for_dust_generation,
            ),
            dust: rust::DustGenerationDetails {
                dtime: u.dust.dtime_secs.map(Timestamp::from_secs),
                max_cap: u.dust.max_cap.parse().unwrap_or(0),
                max_cap_reached_at: Timestamp::from_secs(u.dust.max_cap_reached_at_secs),
                generated_now: u.dust.generated_now.parse().unwrap_or(0),
                rate: u.dust.rate.parse().unwrap_or(0),
            },
        })
        .collect();
    let (g, f) = rust::split_night_utxos(&rust_utxos);
    SplitNightUtxos {
        guaranteed: g
            .into_iter()
            .map(|u| UtxoWithDustEstimate {
                utxo: u.utxo.into(),
                dust: u.dust.into(),
            })
            .collect(),
        fallible: f
            .into_iter()
            .map(|u| UtxoWithDustEstimate {
                utxo: u.utxo.into(),
                dust: u.dust.into(),
            })
            .collect(),
    }
}
