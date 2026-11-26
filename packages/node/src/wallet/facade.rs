//! Facade composition — production transaction flow.
//!
//! Mirrors `crates/sdk-ffi/src/wallet/facade_transfer.rs` +
//! `facade_submission.rs` + `facade_swap.rs` + `facade_registration.rs`.
//! Storage-bound transaction shapes ride as `Buffer` (tagged-serialize
//! bytes) per the established orphan-rule pattern.

use moonproof_indexer_client::{
    ShieldedTxRaw as RustShieldedTxRaw, UnshieldedTxRaw as RustUnshieldedTxRaw,
};
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
use moonproof_ledger::ledger::structure::{ProofPreimageMarker, Transaction};
use moonproof_ledger::serialize::{Serializable, Tagged, tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::{Signature, SigningKey, VerifyingKey};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::hash::HashOutput;
use moonproof_wallet::UtxoWithMeta as RustUtxoWithMeta;
use moonproof_wallet::address::ShieldedAddress as RustShieldedAddress;
use moonproof_wallet::facade::{
    registration as rust_reg, swap as rust_swap, sync as rust_sync, transfer as rust_xfer,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;

use crate::wallet::midnight_keys::{DustSecretKey, ZswapSecretKeys};
use crate::wallet::state::{DustState, FacadeState, UtxoWithMeta};
use crate::wallet::types::TokenType;

type Db = InMemoryDB;
type UnprovenTransaction = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(4096);
    tagged_serialize(value, &mut buf).map_err(|e| Error::from_reason(format!("{context}: {e}")))?;
    Ok(Buffer::from(buf))
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

fn parse_u128(s: &str, context: &'static str) -> Result<u128> {
    s.parse::<u128>()
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(v)
        .map_err(|_| Error::from_reason(format!("{name}: expected 32 bytes, got {}", v.len())))
}

fn parse_shielded_token_type(hex_str: &str) -> Result<ShieldedTokenType> {
    if hex_str.is_empty() {
        return Ok(ShieldedTokenType(HashOutput([0u8; 32])));
    }
    let bytes = hex::decode(hex_str)
        .map_err(|e| Error::from_reason(format!("token_type_hex `{hex_str}`: {e}")))?;
    Ok(ShieldedTokenType(HashOutput(bytes32(
        "token_type_hex",
        &bytes,
    )?)))
}

// ============================================================================
// Constants
// ============================================================================

#[napi]
#[must_use]
pub fn primary_segment_id() -> u32 {
    u32::from(rust_xfer::PRIMARY_SEGMENT_ID)
}

// ============================================================================
// Transfer types
// ============================================================================

/// One shielded transfer instruction. `tokenTypeHex` is the lowercase
/// 64-char hex form of the 32-byte shielded token type; empty string
/// means the canonical NIGHT-equivalent shielded token (all-zero).
/// `recipient` is a Bech32m `mn_shield-addr_…` string — the same
/// shape the indexer accepts.
#[napi(object)]
pub struct ShieldedTokenTransfer {
    pub token_type_hex: String,
    pub recipient_bech32m: String,
    /// Decimal-string `u128`.
    pub amount: String,
}

/// One unshielded transfer instruction. `recipient` is 32-byte
/// owner-bytes (typically derived via the unshielded-address Bech32m
/// decoder).
#[napi(object)]
pub struct UnshieldedTokenTransfer {
    pub token_type: TokenType,
    pub recipient: Buffer,
    pub amount: String,
}

/// Disjoint union for [`build_transfer_recipe`]'s `outputs`. Use the
/// [`combined_token_transfer_shielded`] / `_unshielded` helpers to
/// build entries; NAPI-RS doesn't support cross-language tagged-union
/// types directly.
#[napi(object)]
pub struct CombinedTokenTransfer {
    /// Set when this is a shielded-bucket entry; mutually exclusive
    /// with `unshielded`.
    pub shielded: Option<Vec<ShieldedTokenTransfer>>,
    /// Set when this is an unshielded-bucket entry.
    pub unshielded: Option<Vec<UnshieldedTokenTransfer>>,
}

/// Secrets + keys the transfer builder needs. Class handles are
/// passed by seed bytes (32 bytes each) to keep the record type
/// simple and decoupled from JS-side instance references — the
/// transfer builder reconstructs the underlying key bundles
/// internally per call.
#[napi(object)]
pub struct TransferSigningKeys {
    pub zswap_seed: Buffer,
    pub dust_seed: Buffer,
    pub night_signing_key_bytes: Buffer,
    pub night_verifying_key_bytes: Buffer,
    /// 32-byte sender-owner.
    pub sender_owner: Buffer,
}

/// Options shaping a transfer recipe.
#[napi(object)]
#[derive(Clone, Copy)]
pub struct TransferOptions {
    pub ttl_secs: i64,
    pub current_time_secs: i64,
    pub pay_fees: bool,
}

/// Output of [`build_transfer_recipe`] / [`sign_transfer_recipe`].
#[napi(object)]
pub struct UnprovenTransactionRecipe {
    pub transaction_bytes: Buffer,
}

fn outputs_to_rust(
    outputs: Vec<CombinedTokenTransfer>,
) -> Result<Vec<rust_xfer::CombinedTokenTransfer>> {
    outputs
        .into_iter()
        .map(|t| match (t.shielded, t.unshielded) {
            (Some(_), Some(_)) => Err(Error::from_reason(
                "CombinedTokenTransfer: only one of `shielded` / `unshielded` may be set",
            )),
            (None, None) => Err(Error::from_reason(
                "CombinedTokenTransfer: must set one of `shielded` / `unshielded`",
            )),
            (Some(transfers), None) => {
                let inner = transfers
                    .into_iter()
                    .map(|x| {
                        Ok::<_, napi::Error>(rust_xfer::ShieldedTokenTransfer {
                            token_type: parse_shielded_token_type(&x.token_type_hex)?,
                            recipient: RustShieldedAddress::parse(&x.recipient_bech32m).map_err(
                                |e| {
                                    Error::from_reason(format!(
                                        "ShieldedTokenTransfer.recipient_bech32m: {e}"
                                    ))
                                },
                            )?,
                            amount: parse_u128(&x.amount, "ShieldedTokenTransfer.amount")?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(rust_xfer::CombinedTokenTransfer::Shielded(inner))
            }
            (None, Some(transfers)) => {
                let inner = transfers
                    .into_iter()
                    .map(|x| {
                        Ok::<_, napi::Error>(rust_xfer::UnshieldedTokenTransfer {
                            token_type: x.token_type.into(),
                            recipient: bytes32("UnshieldedTokenTransfer.recipient", &x.recipient)?,
                            amount: parse_u128(&x.amount, "UnshieldedTokenTransfer.amount")?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(rust_xfer::CombinedTokenTransfer::Unshielded(inner))
            }
        })
        .collect()
}

#[napi]
pub fn build_transfer_recipe(
    state: &FacadeState,
    outputs: Vec<CombinedTokenTransfer>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    keys: TransferSigningKeys,
    options: TransferOptions,
) -> Result<UnprovenTransactionRecipe> {
    let outputs = outputs_to_rust(outputs)?;
    let signing_key: SigningKey = de(&keys.night_signing_key_bytes, "night_signing_key")?;
    let verifying_key: VerifyingKey = de(&keys.night_verifying_key_bytes, "night_verifying_key")?;
    let sender_owner = bytes32("TransferSigningKeys.sender_owner", &keys.sender_owner)?;
    let zswap_seed_arr = bytes32("TransferSigningKeys.zswap_seed", &keys.zswap_seed)?;
    let dust_seed_arr = bytes32("TransferSigningKeys.dust_seed", &keys.dust_seed)?;
    let zswap = moonproof_ledger::zswap::keys::SecretKeys::from(
        moonproof_ledger::zswap::keys::Seed::from(zswap_seed_arr),
    );
    let dust = moonproof_ledger::ledger::dust::DustSecretKey::derive_secret_key(&dust_seed_arr);
    let opts = rust_xfer::TransferOptions {
        ttl: Timestamp::from_secs(u64::try_from(options.ttl_secs).unwrap_or(0)),
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        pay_fees: options.pay_fees,
    };

    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let mut rng = OsRng;
    let rust_keys = rust_xfer::TransferSigningKeys {
        shielded_secret_keys: &zswap,
        dust_secret_key: &dust,
        night_signing_key: &signing_key,
        night_verifying_key: &verifying_key,
        sender_owner,
    };
    let (recipe, next_state) =
        rust_xfer::build_transfer_recipe(&mut rng, snap, &outputs, &rust_keys, &opts)
            .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next_state;
    let bytes = ser(&recipe.transaction, "build_transfer_recipe.transaction")?;
    Ok(UnprovenTransactionRecipe {
        transaction_bytes: bytes,
    })
}

/// Release the coins, `UTxOs` and Dust a transaction booked, after the
/// chain rejected it or it was abandoned before submission. Takes the
/// tagged bytes of an unproven, proven or finalized transaction.
#[napi]
pub fn revert_transaction(
    state: &FacadeState,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    transaction_bytes: Buffer,
) -> Result<()> {
    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *g = g
        .clone()
        .revert_serialized_transaction(&transaction_bytes)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(())
}

/// Release what a transaction booked in the fallible segments the
/// chain did not apply, after it was included as a partial success.
/// The guaranteed segment and the segments that succeeded spent their
/// coins on chain, so nothing of theirs is released. Takes the tagged
/// bytes of an unproven, proven or finalized transaction.
#[napi]
pub fn revert_failed_segments(
    state: &FacadeState,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    transaction_bytes: Buffer,
    failed_segments: Vec<u32>,
) -> Result<()> {
    let failed_segments = failed_segments
        .into_iter()
        .map(|id| {
            u16::try_from(id).map_err(|_| {
                Error::from_reason(format!("segment id {id} is not a ledger segment id"))
            })
        })
        .collect::<Result<Vec<u16>>>()?;
    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *g = g
        .clone()
        .revert_serialized_failed_segments(&transaction_bytes, &failed_segments)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(())
}

#[napi]
pub fn sign_transfer_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    recipe: UnprovenTransactionRecipe,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    night_signing_key_bytes: Buffer,
) -> Result<UnprovenTransactionRecipe> {
    let signing_key: SigningKey = de(&night_signing_key_bytes, "night_signing_key")?;
    let tx: UnprovenTransaction = de(&recipe.transaction_bytes, "UnprovenTransactionRecipe")?;
    let inner = rust_xfer::UnprovenTransactionRecipe { transaction: tx };
    let mut rng = OsRng;
    let signed = rust_xfer::sign_recipe(inner, &signing_key, &mut rng)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(UnprovenTransactionRecipe {
        transaction_bytes: ser(&signed.transaction, "sign_transfer_recipe.transaction")?,
    })
}

#[napi]
pub fn balance_dust_fee(
    dust_state: &DustState,
    dust_secret_key: &DustSecretKey,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    base_tx_bytes: Buffer,
    current_time_secs: i64,
    ttl_secs: i64,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    network_id_label: String,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    ledger_parameters_bytes: Buffer,
) -> Result<Buffer> {
    let base_tx: UnprovenTransaction = de(&base_tx_bytes, "balance_dust_fee.base_tx")?;
    let ledger_parameters: moonproof_ledger::ledger::structure::LedgerParameters = de(
        &ledger_parameters_bytes,
        "balance_dust_fee.ledger_parameters",
    )?;
    let dsk = dust_secret_key.inner.clone();
    let snap = dust_state.snapshot();
    let mut rng = OsRng;
    let (next_state, merged) = rust_xfer::balance_dust_fee(
        &mut rng,
        snap,
        &dsk,
        &base_tx,
        &rust_xfer::FeeContext {
            current_time: Timestamp::from_secs(u64::try_from(current_time_secs).unwrap_or(0)),
            ttl: Timestamp::from_secs(u64::try_from(ttl_secs).unwrap_or(0)),
            network_id: &network_id_label,
            ledger_parameters: &ledger_parameters,
        },
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;
    let mut g = dust_state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *g = next_state;
    drop(g);
    ser(&merged, "balance_dust_fee.merged_tx")
}

// ============================================================================
// Submission
// ============================================================================

/// Chain parameters returned by [`fetch_chain_parameters`]. Every
/// `*_bytes` field is tagged-serialized. `ledger_parameters_bytes` is
/// the whole set — pass it to [`balance_dust_fee`], which prices the
/// fee against it; the other two are its dust and cost-model parts.
#[napi(object)]
pub struct ChainParameters {
    pub ledger_parameters_bytes: Buffer,
    pub dust_parameters_bytes: Buffer,
    pub cost_model_bytes: Buffer,
    pub chain_time_secs: i64,
}

#[napi(object)]
pub struct FinalizedTransactionRecipe {
    pub transaction_bytes: Buffer,
}

/// Round-trip a [`FinalizedTransactionRecipe`] to bytes. Useful as a
/// sanity check that the recipe parses cleanly into the wire shape.
#[napi]
pub fn serialize_finalized_transaction(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    recipe: FinalizedTransactionRecipe,
) -> Result<Buffer> {
    use moonproof_ledger::ledger::structure::ProofMarker;
    use moonproof_ledger::transient_crypto::commitment::PureGeneratorPedersen;
    let tx: Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db> =
        de(&recipe.transaction_bytes, "FinalizedTransactionRecipe")?;
    ser(&tx, "serialize_finalized_transaction")
}

/// Fetch chain parameters from the indexer's `block(None)` query.
#[napi]
pub async fn fetch_chain_parameters(indexer_url: String) -> Result<ChainParameters> {
    let params = moonproof_wallet::fetch_chain_parameters(&indexer_url)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let lp = &params.ledger_parameters;
    Ok(ChainParameters {
        ledger_parameters_bytes: ser(lp, "ChainParameters.ledger_parameters")?,
        dust_parameters_bytes: ser(&lp.dust, "ChainParameters.dust")?,
        cost_model_bytes: ser(&lp.cost_model, "ChainParameters.cost_model")?,
        chain_time_secs: i64::try_from(params.chain_time_secs).unwrap_or(i64::MAX),
    })
}

/// Submit `bytes` (the output of finalize-and-seal) through a node
/// client URL and wait for the chosen lifecycle stage. Stage names:
/// `"Submitted"`, `"InBlock"`, `"Finalized"`.
#[napi]
pub async fn submit_finalized(
    node_url: String,
    bytes: Buffer,
    stage: String,
) -> Result<SubmissionEventResult> {
    use moonproof_node_client::{Config, NodeClient as _, PolkadotNodeClient, SubmissionStage};
    let url = url::Url::parse(&node_url)
        .map_err(|e| Error::from_reason(format!("submit_finalized: parse url: {e}")))?;
    let stage = match stage.as_str() {
        "Submitted" => SubmissionStage::Submitted,
        "InBlock" => SubmissionStage::InBlock,
        "Finalized" => SubmissionStage::Finalized,
        other => {
            return Err(Error::from_reason(format!(
                "submit_finalized: unknown stage `{other}`"
            )));
        }
    };
    let client = PolkadotNodeClient::connect(Config::new(url))
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let event = client
        .send_and_wait_for(bytes.to_vec(), stage)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    SubmissionEventResult::from_inner(event)
}

#[napi(object)]
pub struct SubmissionEventResult {
    pub stage: String,
    pub tx_hash: String,
    pub block_hash: Option<String>,
    pub block_height: Option<i64>,
    pub tx_bytes: Buffer,
}

impl SubmissionEventResult {
    fn from_inner(e: moonproof_node_client::SubmissionEvent) -> Result<Self> {
        use moonproof_node_client::SubmissionEvent as E;
        let height = |h: u64| {
            i64::try_from(h)
                .map_err(|_| Error::from_reason(format!("block height {h} past i64::MAX")))
        };
        Ok(match e {
            E::Submitted { tx, tx_hash } => Self {
                stage: "Submitted".to_string(),
                tx_hash,
                block_hash: None,
                block_height: None,
                tx_bytes: Buffer::from(tx),
            },
            E::InBlock {
                tx,
                block_hash,
                block_height,
                tx_hash,
            } => Self {
                stage: "InBlock".to_string(),
                tx_hash,
                block_hash: Some(block_hash),
                block_height: Some(height(block_height)?),
                tx_bytes: Buffer::from(tx),
            },
            E::Finalized {
                tx,
                block_hash,
                block_height,
                tx_hash,
            } => Self {
                stage: "Finalized".to_string(),
                tx_hash,
                block_hash: Some(block_hash),
                block_height: Some(height(block_height)?),
                tx_bytes: Buffer::from(tx),
            },
        })
    }
}

// ============================================================================
// Swap
// ============================================================================

#[napi(object)]
#[derive(Clone, Copy)]
pub struct SwapOptions {
    pub ttl_secs: i64,
    pub current_time_secs: i64,
    pub pay_fees: bool,
}

#[napi(object)]
pub struct SwapSigningKeys {
    /// 32-byte dust seed (same as `derive` on `DustSecretKey`).
    pub dust_seed: Buffer,
}

#[napi]
pub fn build_init_swap_recipe(
    state: &FacadeState,
    shielded_leg_bytes: Option<Buffer>,
    unshielded_leg_bytes: Option<Buffer>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    keys: SwapSigningKeys,
    options: SwapOptions,
) -> Result<UnprovenTransactionRecipe> {
    let shielded = shielded_leg_bytes
        .map(|b| de::<UnprovenTransaction>(&b, "build_init_swap_recipe.shielded_leg"))
        .transpose()?;
    let unshielded = unshielded_leg_bytes
        .map(|b| de::<UnprovenTransaction>(&b, "build_init_swap_recipe.unshielded_leg"))
        .transpose()?;
    let dsk_seed = bytes32("SwapSigningKeys.dust_seed", &keys.dust_seed)?;
    let dsk = moonproof_ledger::ledger::dust::DustSecretKey::derive_secret_key(&dsk_seed);
    let opts = rust_swap::SwapOptions {
        ttl: Timestamp::from_secs(u64::try_from(options.ttl_secs).unwrap_or(0)),
        current_time: Timestamp::from_secs(u64::try_from(options.current_time_secs).unwrap_or(0)),
        pay_fees: options.pay_fees,
    };

    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let mut rng = OsRng;
    let rust_keys = rust_swap::SwapSigningKeys {
        dust_secret_key: &dsk,
    };
    let (recipe, next_state) =
        rust_swap::build_init_swap_recipe(&mut rng, snap, shielded, unshielded, &rust_keys, &opts)
            .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next_state;
    Ok(UnprovenTransactionRecipe {
        transaction_bytes: ser(&recipe.transaction, "build_init_swap_recipe.transaction")?,
    })
}

// ============================================================================
// Registration
// ============================================================================

#[napi(object)]
pub struct RegistrationParams {
    pub night_signing_key_bytes: Buffer,
    pub night_verifying_key_bytes: Buffer,
    pub ttl_secs: i64,
    pub current_time_secs: i64,
}

#[napi(object)]
pub struct SignedRegistrationRecipe {
    pub recipe: UnprovenTransactionRecipe,
}

#[napi]
pub fn build_registration_recipe(
    state: &FacadeState,
    night_utxos: Vec<UtxoWithMeta>,
    dust_receiver: &crate::wallet::midnight_keys::DustPublicKey,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    params: RegistrationParams,
) -> Result<SignedRegistrationRecipe> {
    let utxos = night_utxos
        .into_iter()
        .map(RustUtxoWithMeta::try_from)
        .collect::<Result<Vec<_>>>()?;
    let signing_key: SigningKey = de(&params.night_signing_key_bytes, "night_signing_key")?;
    let verifying_key: VerifyingKey = de(&params.night_verifying_key_bytes, "night_verifying_key")?;
    let receiver = dust_receiver.inner;
    let ttl = Timestamp::from_secs(u64::try_from(params.ttl_secs).unwrap_or(0));
    let current = Timestamp::from_secs(u64::try_from(params.current_time_secs).unwrap_or(0));

    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let mut rng = OsRng;
    let rust_params = rust_reg::RegistrationParams {
        night_signing_key: &signing_key,
        night_verifying_key: &verifying_key,
        dust_secret_key: None,
        ttl,
        current_time: current,
    };
    let (signed, next_state) =
        rust_reg::build_registration_recipe(&mut rng, snap, &utxos, receiver, &rust_params)
            .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next_state;
    Ok(SignedRegistrationRecipe {
        recipe: UnprovenTransactionRecipe {
            transaction_bytes: ser(
                &signed.recipe.transaction,
                "build_registration_recipe.transaction",
            )?,
        },
    })
}

#[napi]
pub fn build_deregistration_recipe(
    state: &FacadeState,
    night_utxos: Vec<UtxoWithMeta>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    params: RegistrationParams,
) -> Result<SignedRegistrationRecipe> {
    let utxos = night_utxos
        .into_iter()
        .map(RustUtxoWithMeta::try_from)
        .collect::<Result<Vec<_>>>()?;
    let signing_key: SigningKey = de(&params.night_signing_key_bytes, "night_signing_key")?;
    let verifying_key: VerifyingKey = de(&params.night_verifying_key_bytes, "night_verifying_key")?;
    let ttl = Timestamp::from_secs(u64::try_from(params.ttl_secs).unwrap_or(0));
    let current = Timestamp::from_secs(u64::try_from(params.current_time_secs).unwrap_or(0));

    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let mut rng = OsRng;
    let rust_params = rust_reg::RegistrationParams {
        night_signing_key: &signing_key,
        night_verifying_key: &verifying_key,
        dust_secret_key: None,
        ttl,
        current_time: current,
    };
    let (signed, next_state) =
        rust_reg::build_deregistration_recipe(&mut rng, snap, &utxos, &rust_params)
            .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next_state;
    Ok(SignedRegistrationRecipe {
        recipe: UnprovenTransactionRecipe {
            transaction_bytes: ser(
                &signed.recipe.transaction,
                "build_deregistration_recipe.transaction",
            )?,
        },
    })
}

// ============================================================================
// Sync helpers — one drain per sub-wallet. The shielded / unshielded
// variants take the tick objects the indexer's `ShieldedTxStream` /
// `UnshieldedTxStream` yield; dust takes the hex event blobs from the
// `dustLedgerEvents` subscription.
// ============================================================================

#[napi(object)]
pub struct DustStateChangesBytes {
    pub received_utxos: Vec<Buffer>,
    pub spent_utxos: Vec<Buffer>,
    pub source_bytes: Buffer,
}

/// Fold a batch of hex-encoded dust ledger event blobs into the
/// facade. Mutates `state` in place; returns per-tx state changes.
#[napi]
pub fn fold_dust_events(
    state: &FacadeState,
    secret_key: &DustSecretKey,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    event_hex_blobs: Vec<String>,
    current_time_secs: i64,
) -> Result<Vec<DustStateChangesBytes>> {
    let dsk = secret_key.inner.clone();
    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let (next, changes) = rust_sync::fold_dust_events(
        snap,
        &dsk,
        &event_hex_blobs,
        Timestamp::from_secs(u64::try_from(current_time_secs).unwrap_or(0)),
    )
    .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next;
    drop(g);
    changes
        .into_iter()
        .map(|c| {
            let received_utxos: Vec<Buffer> = c
                .received_utxos
                .iter()
                .map(|u| ser(u, "DustStateChanges.received_utxos"))
                .collect::<Result<_>>()?;
            let spent_utxos: Vec<Buffer> = c
                .spent_utxos
                .iter()
                .map(|u| ser(u, "DustStateChanges.spent_utxos"))
                .collect::<Result<_>>()?;
            let source_bytes = ser(&c.source, "DustStateChanges.source")?;
            Ok(DustStateChangesBytes {
                received_utxos,
                spent_utxos,
                source_bytes,
            })
        })
        .collect()
}

/// The ticks a subscription yielded, as JS objects, read back into their
/// Rust types without a JSON round trip.
fn ticks<T: serde::de::DeserializeOwned>(
    env: Env,
    ticks: Unknown<'_>,
    context: &'static str,
) -> Result<Vec<T>> {
    env.from_js_value(ticks)
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

/// Fold a batch of shielded subscription ticks, as a `ShieldedTxStream`
/// yields them, into the facade. Mutates `state` in place.
#[napi(
    ts_args_type = "state: FacadeState, secretKeys: ZswapSecretKeys, ticks: Array<ShieldedTxRaw>"
)]
pub fn fold_shielded_ticks(
    env: Env,
    state: &FacadeState,
    secret_keys: &ZswapSecretKeys,
    ticks: Unknown<'_>,
) -> Result<()> {
    let ticks: Vec<RustShieldedTxRaw> = self::ticks(env, ticks, "foldShieldedTicks")?;
    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let next = rust_sync::fold_shielded_ticks(snap, &secret_keys.inner, ticks)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next;
    Ok(())
}

/// Fold a batch of unshielded subscription ticks, as an
/// `UnshieldedTxStream` yields them, into the facade. Mutates `state` in
/// place and advances the facade-owned unshielded sync progress;
/// `owner_bytes` is the wallet's 32-byte owner used to filter relevant
/// outputs.
#[napi(ts_args_type = "state: FacadeState, ownerBytes: Buffer, ticks: Array<UnshieldedTxRaw>")]
pub fn fold_unshielded_ticks(
    env: Env,
    state: &FacadeState,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    owner_bytes: Buffer,
    ticks: Unknown<'_>,
) -> Result<()> {
    let owner = bytes32("fold_unshielded_ticks.owner_bytes", &owner_bytes)?;
    let ticks: Vec<RustUnshieldedTxRaw> = self::ticks(env, ticks, "foldUnshieldedTicks")?;
    let mut g = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snap = g.clone();
    let next = rust_sync::fold_unshielded_ticks(snap, owner, ticks)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    *g = next;
    Ok(())
}
