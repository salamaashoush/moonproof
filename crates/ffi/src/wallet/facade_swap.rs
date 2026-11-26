//! Facade swap composition.
//!
//! Mirrors `moonproof_wallet::facade::swap`. The composition layer
//! merges caller-supplied unshielded + shielded legs and optionally
//! attaches a dust-balancing intent.
//!
//! ## Why caller-supplied legs
//!
//! Per-sub-wallet `initSwap` recipe builders (which produce
//! **unbalanced** offers / intents — exactly the inputs–outputs delta
//! the caller asked for, no change emitted) haven't landed at the
//! wallet-crate level yet. Until they do, hosts pre-build their legs
//! using `build_shielded_offer` + `build_shielded_transaction` and the
//! unshielded ledger-adapter helpers, then hand those bytes in here.
//!
//! ## Why `pay_fees` defaults to FALSE
//!
//! Swaps usually go through a DEX pool / bridge contract that pays
//! its own fees. Forcing the wallet to fund the swap fee from its own
//! dust would double-charge. The TS reference and the wallet crate
//! both default to `false`; flip to `true` only when the wallet must
//! pay the fee.

use std::sync::Arc;

use moonproof_ledger::signatures::Signature;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_wallet::facade::swap as rust;
use rand::rngs::OsRng;

use crate::error::WalletError;
use crate::wallet::facade::FacadeState;
use crate::wallet::facade_transfer::UnprovenTransactionRecipe;
use crate::wallet::midnight_keys::DustSecretKey;

type Db = InMemoryDB;
type UnprovenTransaction = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(4096);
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

// =============================================================================
// SwapInputs.
// =============================================================================

/// One `(token_type_label, amount)` entry in a [`SwapInputs`] map.
/// Token types ride as their string label (matches the wallet crate's
/// `TokenType` newtype); amounts ride as decimal-string `u128`.
#[derive(Clone, uniffi::Record)]
pub struct SwapInputAmount {
    pub token_type: String,
    pub amount: String,
}

/// Per-sub-wallet input spec for a swap. Currently consumed by neither
/// recipe builder — exposed because the wallet crate exports the type
/// for forward compatibility with sub-wallet `initSwap` helpers (which
/// haven't landed yet). When those helpers ship, the FFI surface will
/// gain a `build_swap_legs(state, inputs, ...) -> (shielded, unshielded)`
/// fan-out.
#[derive(Clone, uniffi::Record, Default)]
pub struct SwapInputs {
    pub shielded: Vec<SwapInputAmount>,
    pub unshielded: Vec<SwapInputAmount>,
}

// =============================================================================
// SwapOptions + SwapSigningKeys.
// =============================================================================

/// Options shaping a swap recipe. `pay_fees = false` is the default
/// per the wallet crate.
#[derive(Clone, Copy, uniffi::Record)]
pub struct SwapOptions {
    pub ttl_secs: u64,
    pub current_time_secs: u64,
    pub pay_fees: bool,
}

/// Signing keys the swap composer uses. Currently just the dust
/// secret — the per-leg signing keys are baked into the legs the
/// caller hands in.
#[derive(Clone, uniffi::Record)]
pub struct SwapSigningKeys {
    pub dust_secret_key: Arc<DustSecretKey>,
}

// =============================================================================
// build_init_swap_recipe.
// =============================================================================

/// Build a swap-style [`UnprovenTransactionRecipe`] by merging
/// `shielded_leg_bytes` + `unshielded_leg_bytes` (each
/// tagged-serialized
/// `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`)
/// and (optionally) attaching a dust-balancing intent.
///
/// At least one of the two legs must be `Some`.
///
/// Mutates `state` in place to reflect the dust-spend bookkeeping when
/// `options.pay_fees = true`.
#[uniffi::export]
pub fn build_init_swap_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    shielded_leg_bytes: Option<Vec<u8>>,
    unshielded_leg_bytes: Option<Vec<u8>>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    keys: SwapSigningKeys,
    options: SwapOptions,
) -> Result<UnprovenTransactionRecipe, WalletError> {
    let shielded = shielded_leg_bytes
        .map(|b| de::<UnprovenTransaction>(&b, "build_init_swap_recipe.shielded_leg"))
        .transpose()?;
    let unshielded = unshielded_leg_bytes
        .map(|b| de::<UnprovenTransaction>(&b, "build_init_swap_recipe.unshielded_leg"))
        .transpose()?;
    let dsk = keys.dust_secret_key.inner.clone();
    let opts = rust::SwapOptions {
        ttl: Timestamp::from_secs(options.ttl_secs),
        current_time: Timestamp::from_secs(options.current_time_secs),
        pay_fees: options.pay_fees,
    };

    state.transform_with(|inner| {
        let mut rng = OsRng;
        let rust_keys = rust::SwapSigningKeys {
            dust_secret_key: &dsk,
        };
        let (recipe, next_state) =
            rust::build_init_swap_recipe(&mut rng, inner, shielded, unshielded, &rust_keys, &opts)
                .map_err(WalletError::from)?;
        let bytes = ser(&recipe.transaction, "build_init_swap_recipe.transaction")?;
        Ok((
            UnprovenTransactionRecipe {
                transaction_bytes: bytes,
            },
            next_state,
        ))
    })
}
