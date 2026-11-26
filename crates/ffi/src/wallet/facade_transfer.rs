//! Facade transfer composition.
//!
//! Mirrors `moonproof_wallet::facade::transfer`. Builds a fully-merged
//! unproven transaction from a mix of shielded + unshielded outputs,
//! optionally balancing a dust-fee intent into the result.
//!
//! ## Design
//!
//! The facade owns three sub-wallet states (shielded / unshielded /
//! dust). [`build_transfer_recipe`] consumes a full
//! [`crate::wallet::facade::FacadeState`] snapshot, walks the chosen
//! recipe builders, marks every locally-pending spend / watched
//! output, and commits the new state back to the same handle. The
//! caller's `Arc<FacadeState>` reflects the resulting view after the
//! call returns.
//!
//! ## Storage-bound tx ride as bytes
//!
//! [`UnprovenTransactionRecipe`] carries the merged transaction as
//! tagged-serialized bytes. Hosts thread the bytes into:
//!
//! 1. [`sign_transfer_recipe`] — populates the unshielded offer's
//!    signatures.
//! 2. [`crate::wallet::proving::finalize_unproven_transaction`] —
//!    proves + seals → wire bytes.
//! 3. [`crate::wallet::facade_submission::serialize_finalized`] +
//!    [`crate::wallet::facade_submission::submit_finalized`] —
//!    submission.
//!
//! ## Numbers
//!
//! `u128` quantities ride as decimal strings; timestamps as `u64`
//! seconds since UNIX epoch.

use std::sync::Arc;

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_ledger::signatures::{Signature, SigningKey, VerifyingKey};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::hash::HashOutput;
use moonproof_wallet::facade::transfer as rust;
use rand::rngs::OsRng;

use crate::error::WalletError;
use crate::wallet::address::ShieldedAddress;
use crate::wallet::dust::DustState;
use crate::wallet::facade::FacadeState;
use crate::wallet::midnight_keys::{DustSecretKey, ZswapSecretKeys};
use crate::wallet::types::TokenType;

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

fn parse_u128(s: &str, context: &'static str) -> Result<u128, WalletError> {
    s.parse::<u128>().map_err(|e| WalletError::InvalidAmount {
        details: format!("{context}: {e}"),
    })
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32], WalletError> {
    <[u8; 32]>::try_from(v).map_err(|_| WalletError::Serialization {
        details: format!("{name}: expected 32 bytes, got {}", v.len()),
    })
}

fn parse_shielded_token_type(hex_str: &str) -> Result<ShieldedTokenType, WalletError> {
    if hex_str.is_empty() {
        return Ok(ShieldedTokenType(HashOutput([0u8; 32])));
    }
    let bytes = hex::decode(hex_str).map_err(|e| WalletError::InvalidTokenType {
        details: format!("token_type_hex `{hex_str}`: {e}"),
    })?;
    let arr = bytes32("token_type_hex", &bytes)?;
    Ok(ShieldedTokenType(HashOutput(arr)))
}

// =============================================================================
// Constants
// =============================================================================

/// Segment id used for the shielded offer's stamping AND the
/// unshielded intent in a facade transfer recipe. Mirrors
/// `moonproof_wallet::facade::transfer::PRIMARY_SEGMENT_ID`.
#[uniffi::export]
#[must_use]
pub fn primary_segment_id() -> u16 {
    rust::PRIMARY_SEGMENT_ID
}

// =============================================================================
// CombinedTokenTransfer + sub-records.
// =============================================================================

/// One shielded transfer instruction.
#[derive(Clone, uniffi::Record)]
pub struct ShieldedTokenTransfer {
    /// Lowercase 64-char hex form of the 32-byte shielded token type.
    /// Empty string is the canonical NIGHT-equivalent shielded token.
    pub token_type_hex: String,
    pub recipient: Arc<ShieldedAddress>,
    /// Decimal-string `u128`.
    pub amount: String,
}

/// One unshielded transfer instruction.
#[derive(Clone, uniffi::Record)]
pub struct UnshieldedTokenTransfer {
    pub token_type: Arc<TokenType>,
    /// 32-byte recipient owner-bytes.
    pub recipient: Vec<u8>,
    /// Decimal-string `u128`.
    pub amount: String,
}

/// Disjoint union for [`build_transfer_recipe`]'s `outputs`. Mirrors
/// `moonproof_wallet::facade::transfer::CombinedTokenTransfer`.
#[derive(Clone, uniffi::Enum)]
pub enum CombinedTokenTransfer {
    Shielded {
        transfers: Vec<ShieldedTokenTransfer>,
    },
    Unshielded {
        transfers: Vec<UnshieldedTokenTransfer>,
    },
}

// =============================================================================
// TransferSigningKeys + TransferOptions.
// =============================================================================

/// Secrets + keys the transfer builder needs. Each Object handle is
/// reference-counted; ride as `Arc<...>` here.
#[derive(Clone, uniffi::Record)]
pub struct TransferSigningKeys {
    pub shielded_secret_keys: Arc<ZswapSecretKeys>,
    pub dust_secret_key: Arc<DustSecretKey>,
    /// Tagged-serialized `moonproof_ledger::signatures::SigningKey`.
    pub night_signing_key_bytes: Vec<u8>,
    /// Tagged-serialized `moonproof_ledger::signatures::VerifyingKey`.
    pub night_verifying_key_bytes: Vec<u8>,
    /// 32-byte sender (change) address on the unshielded offer.
    pub sender_owner: Vec<u8>,
}

/// Options shaping a transfer recipe.
#[derive(Clone, Copy, uniffi::Record)]
pub struct TransferOptions {
    /// TTL stamped on every intent in the resulting transaction
    /// (seconds since UNIX epoch).
    pub ttl_secs: u64,
    /// "Now" timestamp used for dust-spend `ctime` (seconds since UNIX
    /// epoch). Must be derived from the chain's latest block.
    pub current_time_secs: u64,
    /// If true, a dust-balancing intent is built and merged in.
    pub pay_fees: bool,
}

// =============================================================================
// UnprovenTransactionRecipe — wraps the merged tx as bytes.
// =============================================================================

/// The output of [`build_transfer_recipe`] / [`sign_transfer_recipe`]
/// — the fully merged unproven transaction as tagged-serialized bytes.
/// Ready for [`crate::wallet::proving::finalize_unproven_transaction`].
#[derive(Clone, uniffi::Record)]
pub struct UnprovenTransactionRecipe {
    pub transaction_bytes: Vec<u8>,
}

// =============================================================================
// Conversions FFI -> Rust
// =============================================================================

fn outputs_to_rust(
    outputs: Vec<CombinedTokenTransfer>,
) -> Result<Vec<rust::CombinedTokenTransfer>, WalletError> {
    outputs
        .into_iter()
        .map(|t| match t {
            CombinedTokenTransfer::Shielded { transfers } => {
                let inner = transfers
                    .into_iter()
                    .map(|x| {
                        Ok::<_, WalletError>(rust::ShieldedTokenTransfer {
                            token_type: parse_shielded_token_type(&x.token_type_hex)?,
                            recipient: x.recipient.into_rust(),
                            amount: parse_u128(&x.amount, "ShieldedTokenTransfer.amount")?,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rust::CombinedTokenTransfer::Shielded(inner))
            }
            CombinedTokenTransfer::Unshielded { transfers } => {
                let inner = transfers
                    .into_iter()
                    .map(|x| {
                        Ok::<_, WalletError>(rust::UnshieldedTokenTransfer {
                            token_type: x.token_type.rust(),
                            recipient: bytes32("UnshieldedTokenTransfer.recipient", &x.recipient)?,
                            amount: parse_u128(&x.amount, "UnshieldedTokenTransfer.amount")?,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rust::CombinedTokenTransfer::Unshielded(inner))
            }
        })
        .collect()
}

// =============================================================================
// build_transfer_recipe.
// =============================================================================

/// Build a fully-merged unproven transaction recipe for a mix of
/// shielded + unshielded outputs, optionally with a dust-fee balancing
/// intent. Mutates `state` in place to reflect the locally-pending
/// spends and watched outputs.
///
/// At least one shielded or unshielded output is required.
#[uniffi::export]
pub fn build_transfer_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<FacadeState>,
    outputs: Vec<CombinedTokenTransfer>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    keys: TransferSigningKeys,
    options: TransferOptions,
) -> Result<UnprovenTransactionRecipe, WalletError> {
    let outputs = outputs_to_rust(outputs)?;
    let signing_key: SigningKey = de(&keys.night_signing_key_bytes, "night_signing_key")?;
    let verifying_key: VerifyingKey = de(&keys.night_verifying_key_bytes, "night_verifying_key")?;
    let sender_owner = bytes32("TransferSigningKeys.sender_owner", &keys.sender_owner)?;
    let zswap = keys.shielded_secret_keys.inner.clone();
    let dust = keys.dust_secret_key.inner.clone();
    let opts = rust::TransferOptions {
        ttl: Timestamp::from_secs(options.ttl_secs),
        current_time: Timestamp::from_secs(options.current_time_secs),
        pay_fees: options.pay_fees,
    };

    state.transform_with(|inner| {
        let mut rng = OsRng;
        let rust_keys = rust::TransferSigningKeys {
            shielded_secret_keys: &zswap,
            dust_secret_key: &dust,
            night_signing_key: &signing_key,
            night_verifying_key: &verifying_key,
            sender_owner,
        };
        let (recipe, next_state) =
            rust::build_transfer_recipe(&mut rng, inner, &outputs, &rust_keys, &opts)
                .map_err(WalletError::from)?;
        let bytes = ser(&recipe.transaction, "build_transfer_recipe.transaction")?;
        Ok((
            UnprovenTransactionRecipe {
                transaction_bytes: bytes,
            },
            next_state,
        ))
    })
}

// =============================================================================
// sign_transfer_recipe.
// =============================================================================

/// Sign every unshielded offer inside the recipe's transaction with
/// the supplied NIGHT signing key. Mirrors
/// `moonproof_wallet::facade::transfer::sign_recipe`. Idempotent:
/// already-signed offers pass through untouched.
#[uniffi::export]
pub fn sign_transfer_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    recipe: UnprovenTransactionRecipe,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    night_signing_key_bytes: Vec<u8>,
) -> Result<UnprovenTransactionRecipe, WalletError> {
    let signing_key: SigningKey = de(&night_signing_key_bytes, "night_signing_key")?;
    let tx: UnprovenTransaction = de(&recipe.transaction_bytes, "UnprovenTransactionRecipe")?;
    let inner = rust::UnprovenTransactionRecipe { transaction: tx };
    let mut rng = OsRng;
    let signed = rust::sign_recipe(inner, &signing_key, &mut rng).map_err(WalletError::from)?;
    Ok(UnprovenTransactionRecipe {
        transaction_bytes: ser(&signed.transaction, "sign_transfer_recipe.transaction")?,
    })
}

// =============================================================================
// balance_dust_fee — standalone fee balancer used by tests + advanced flows.
// =============================================================================

/// Compute and merge a dust-balancing intent for a base transaction.
/// Mutates `dust_state` in place to record the locally-pending spends.
///
/// Reusable across the facade's transfer / swap builders AND external
/// builders (e.g. contract-runtime call-tx flows that merge dust
/// coverage into a contract intent at the preimage stage).
///
/// Returns the merged unproven transaction bytes.
#[uniffi::export]
pub fn balance_dust_fee(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    dust_state: Arc<DustState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    dust_secret_key: Arc<DustSecretKey>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    base_tx_bytes: Vec<u8>,
    current_time_secs: u64,
    ttl_secs: u64,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    network_id: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    ledger_parameters_bytes: Vec<u8>,
) -> Result<Vec<u8>, WalletError> {
    let base_tx: UnprovenTransaction = de(&base_tx_bytes, "balance_dust_fee.base_tx")?;
    let ledger_parameters: moonproof_ledger::ledger::structure::LedgerParameters = de(
        &ledger_parameters_bytes,
        "balance_dust_fee.ledger_parameters",
    )?;
    let dsk = dust_secret_key.inner.clone();
    let snap = dust_state.snapshot();
    let mut rng = OsRng;

    let (next_state, merged) = rust::balance_dust_fee(
        &mut rng,
        snap,
        &dsk,
        &base_tx,
        &rust::FeeContext {
            current_time: Timestamp::from_secs(current_time_secs),
            ttl: Timestamp::from_secs(ttl_secs),
            network_id: &network_id,
            ledger_parameters: &ledger_parameters,
        },
    )
    .map_err(WalletError::from)?;

    dust_state.replace_inner(next_state);
    ser(&merged, "balance_dust_fee.merged_tx")
}
