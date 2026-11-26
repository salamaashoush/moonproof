//! Facade dust-generation register / deregister recipe builders.
//!
//! Mirrors `moonproof_wallet::facade::registration`. Build a signed
//! recipe ready to flow into
//! [`crate::wallet::proving::finalize_unproven_transaction`].
//!
//! ## Register vs deregister
//!
//! - **Register** — `dust_address = Some(dust_pk)` on the
//!   [`DustRegistration`](moonproof_ledger::ledger::dust::DustRegistration). The
//!   registration authorises `allow_fee_payment` of dust against the
//!   freshly-generated UTXOs.
//! - **Deregister** — `dust_address = None`. Always `allow_fee_payment
//!   = 0`; the wallet must already have spendable dust to cover the
//!   deregistration's own fee.
//!
//! ## Unsigned vs signed
//!
//! [`UnsignedRegistrationRecipe`] is a forward-looking shape — kept so
//! a future HSM-friendly builder can expose the per-section signature
//! payloads without exposing a raw `DustIntent`. Currently no FFI
//! function returns it; both [`build_registration_recipe`] and
//! [`build_deregistration_recipe`] return the
//! [`SignedRegistrationRecipe`] directly.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::serialize::{tagged_deserialize, Tagged};
use moonproof_ledger::signatures::{SigningKey, VerifyingKey};
use moonproof_wallet::facade::registration as rust;
use moonproof_wallet::UtxoWithMeta as RustUtxoWithMeta;
use rand::rngs::OsRng;

use crate::error::WalletError;
use crate::wallet::facade::FacadeState;
use crate::wallet::facade_transfer::UnprovenTransactionRecipe;
use crate::wallet::midnight_keys::DustPublicKey;
use crate::wallet::unshielded::UtxoWithMeta;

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

fn ser_tx<T: moonproof_ledger::serialize::Serializable + Tagged>(
    value: &T,
    context: &'static str,
) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(4096);
    moonproof_ledger::serialize::tagged_serialize(value, &mut buf).map_err(|e| {
        WalletError::Serialization {
            details: format!("{context}: {e}"),
        }
    })?;
    Ok(buf)
}

// =============================================================================
// Records.
// =============================================================================

/// Unsigned registration recipe — the intent is shaped but the
/// unshielded offer signatures + dust registration signature haven't
/// been attached yet. Forward-looking shape; not currently produced
/// by any FFI function — included so a future HSM-friendly builder
/// can expose the signature payloads to host signers.
#[derive(Clone, uniffi::Record)]
pub struct UnsignedRegistrationRecipe {
    /// Tagged-serialized `DustIntent` (pre-prove, pre-bind).
    pub intent_bytes: Vec<u8>,
    pub segment_id: u16,
    pub ttl_secs: u64,
}

/// Signed registration recipe — ready for
/// [`crate::wallet::proving::finalize_unproven_transaction`].
#[derive(Clone, uniffi::Record)]
pub struct SignedRegistrationRecipe {
    pub recipe: UnprovenTransactionRecipe,
}

/// Inputs to [`build_registration_recipe`] /
/// [`build_deregistration_recipe`].
#[derive(Clone, uniffi::Record)]
pub struct RegistrationParams {
    /// Tagged-serialized `moonproof_ledger::signatures::SigningKey`.
    pub night_signing_key_bytes: Vec<u8>,
    /// Tagged-serialized `moonproof_ledger::signatures::VerifyingKey`.
    pub night_verifying_key_bytes: Vec<u8>,
    /// TTL stamped on the resulting intent (seconds since UNIX epoch).
    pub ttl_secs: u64,
    /// "Now" timestamp for dust-spend `ctime` (seconds since UNIX epoch).
    pub current_time_secs: u64,
}

// =============================================================================
// build_registration_recipe.
// =============================================================================

/// Build a signed registration recipe for `night_utxos`. Mutates
/// `state` in place; the dust sub-wallet currently doesn't change at
/// recipe-build time (chain-confirmed registration drives the update),
/// but future iterations may.
///
/// `night_utxos` must be non-empty — registering zero UTXOs under the
/// caller's dust address is a no-op the wallet refuses with
/// [`WalletError::Dust`].
#[uniffi::export]
pub fn build_registration_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    night_utxos: Vec<UtxoWithMeta>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    dust_receiver: Arc<DustPublicKey>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    params: RegistrationParams,
) -> Result<SignedRegistrationRecipe, WalletError> {
    let utxos = night_utxos
        .into_iter()
        .map(RustUtxoWithMeta::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let receiver = dust_receiver.inner;
    let signing_key: SigningKey = de(
        &params.night_signing_key_bytes,
        "RegistrationParams.night_signing_key",
    )?;
    let verifying_key: VerifyingKey = de(
        &params.night_verifying_key_bytes,
        "RegistrationParams.night_verifying_key",
    )?;
    let ttl = Timestamp::from_secs(params.ttl_secs);
    let current = Timestamp::from_secs(params.current_time_secs);

    state.transform_with(|inner| {
        let mut rng = OsRng;
        let rust_params = rust::RegistrationParams {
            night_signing_key: &signing_key,
            night_verifying_key: &verifying_key,
            dust_secret_key: None,
            ttl,
            current_time: current,
        };
        let (signed, next_state) =
            rust::build_registration_recipe(&mut rng, inner, &utxos, receiver, &rust_params)
                .map_err(WalletError::from)?;
        let bytes = ser_tx(
            &signed.recipe.transaction,
            "build_registration_recipe.transaction",
        )?;
        Ok((
            SignedRegistrationRecipe {
                recipe: UnprovenTransactionRecipe {
                    transaction_bytes: bytes,
                },
            },
            next_state,
        ))
    })
}

// =============================================================================
// build_deregistration_recipe.
// =============================================================================

/// Build a signed deregistration recipe for `night_utxos`. Empty
/// `night_utxos` is allowed — the wallet still requires *some*
/// chain-effecting content though: an empty list combined with no
/// `dust_address` is rejected with [`WalletError::Dust`] (no
/// on-chain effect).
#[uniffi::export]
pub fn build_deregistration_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    night_utxos: Vec<UtxoWithMeta>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    params: RegistrationParams,
) -> Result<SignedRegistrationRecipe, WalletError> {
    let utxos = night_utxos
        .into_iter()
        .map(RustUtxoWithMeta::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let signing_key: SigningKey = de(
        &params.night_signing_key_bytes,
        "RegistrationParams.night_signing_key",
    )?;
    let verifying_key: VerifyingKey = de(
        &params.night_verifying_key_bytes,
        "RegistrationParams.night_verifying_key",
    )?;
    let ttl = Timestamp::from_secs(params.ttl_secs);
    let current = Timestamp::from_secs(params.current_time_secs);

    state.transform_with(|inner| {
        let mut rng = OsRng;
        let rust_params = rust::RegistrationParams {
            night_signing_key: &signing_key,
            night_verifying_key: &verifying_key,
            dust_secret_key: None,
            ttl,
            current_time: current,
        };
        let (signed, next_state) =
            rust::build_deregistration_recipe(&mut rng, inner, &utxos, &rust_params)
                .map_err(WalletError::from)?;
        let bytes = ser_tx(
            &signed.recipe.transaction,
            "build_deregistration_recipe.transaction",
        )?;
        Ok((
            SignedRegistrationRecipe {
                recipe: UnprovenTransactionRecipe {
                    transaction_bytes: bytes,
                },
            },
            next_state,
        ))
    })
}
