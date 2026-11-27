//! Proven transaction decoding, structural inspection, and balancing types.
//!
//! Lets relay servers and wallets inspect unproven or proven Midnight
//! transactions without touching internal `moonproof-ledger` types.

use moonproof_contracts::ProvenTx;
use moonproof_ledger::ledger::structure::{ContractAction, StandardTransaction, Transaction};

use crate::error::{SdkError, SdkResult};

/// High-level summary of a single contract action inside an intent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxActionSummary {
    /// A circuit call targeting `address` and `entry_point`.
    Call {
        address: [u8; 32],
        entry_point: Option<String>,
    },
    /// A contract deployment action.
    Deploy,
    /// A contract maintenance update action.
    Maintain,
}

/// Structural summary of one intent inside a standard Midnight transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxIntentSummary {
    /// Whether this intent carries any guaranteed or fallible unshielded offer.
    pub has_unshielded_offer: bool,
    /// Whether this intent carries any DUST fee/registration actions.
    pub has_dust_actions: bool,
    /// Contract actions executed by this intent.
    pub actions: Vec<TxActionSummary>,
}

/// Structural inspection view of a [`ProvenTx`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxInspection {
    /// `true` when the transaction is a `ClaimRewards` transaction rather than
    /// a standard transaction.
    pub is_claim_rewards: bool,
    /// `true` when the transaction carries any guaranteed or fallible shielded
    /// coin offers.
    pub has_shielded_offers: bool,
    /// All intents inside a standard transaction (empty for `ClaimRewards`).
    pub intents: Vec<TxIntentSummary>,
}

/// Result of balancing and sealing a [`ProvenTx`] with a wallet, ready for
/// submission to a Midnight node.
#[derive(Debug, Clone)]
pub struct BalancedTx {
    /// Tagged-serialized sealed transaction bytes ready for node submission.
    pub wire_bytes: Vec<u8>,
    /// Lowercase hex-encoded transaction hash.
    pub tx_hash: String,
}

/// Decode a tagged-serialized [`ProvenTx`] from raw bytes.
pub fn decode_proven_tx_bytes(bytes: &[u8]) -> SdkResult<ProvenTx> {
    ProvenTx::from_tagged_bytes(bytes)
        .map_err(|e| SdkError::Tx(format!("invalid proven transaction bytes: {e}")))
}

/// Decode a tagged-serialized [`ProvenTx`] from a hex string (with optional `0x` prefix).
pub fn decode_proven_tx_hex(hex_str: &str) -> SdkResult<ProvenTx> {
    let trimmed = hex_str.trim().trim_start_matches("0x");
    if trimmed.is_empty() {
        return Err(SdkError::InvalidInput(
            "proven transaction hex must not be empty".to_owned(),
        ));
    }
    let bytes = hex::decode(trimmed)
        .map_err(|e| SdkError::InvalidInput(format!("invalid proven transaction hex: {e}")))?;
    decode_proven_tx_bytes(&bytes)
}

/// Inspect the structure of a decoded [`ProvenTx`].
#[must_use]
pub fn inspect_proven_tx(proven_tx: &ProvenTx) -> TxInspection {
    match proven_tx.as_inner() {
        Transaction::ClaimRewards(_) => TxInspection {
            is_claim_rewards: true,
            ..TxInspection::default()
        },
        Transaction::Standard(StandardTransaction {
            guaranteed_coins,
            fallible_coins,
            intents,
            ..
        }) => {
            let has_shielded_offers = guaranteed_coins.is_some() || !fallible_coins.is_empty();
            let mut intent_views = Vec::with_capacity(intents.size());
            for pair in intents.iter() {
                let (_, intent) = &*pair;
                let has_unshielded_offer = intent.guaranteed_unshielded_offer.is_some()
                    || intent.fallible_unshielded_offer.is_some();
                let has_dust_actions = intent.dust_actions.is_some();
                let mut actions = Vec::new();
                for action in intent.actions.iter_deref() {
                    match action {
                        ContractAction::Call(call) => {
                            let entry_point = std::str::from_utf8(call.entry_point.as_ref())
                                .ok()
                                .map(ToOwned::to_owned);
                            actions.push(TxActionSummary::Call {
                                address: call.address.0 .0,
                                entry_point,
                            });
                        }
                        ContractAction::Deploy(_) => actions.push(TxActionSummary::Deploy),
                        ContractAction::Maintain(_) => actions.push(TxActionSummary::Maintain),
                    }
                }
                intent_views.push(TxIntentSummary {
                    has_unshielded_offer,
                    has_dust_actions,
                    actions,
                });
            }
            TxInspection {
                is_claim_rewards: false,
                has_shielded_offers,
                intents: intent_views,
            }
        }
    }
}

/// Extract the lowercase hex transaction hash from sealed finalized transaction bytes.
pub(crate) fn sealed_tx_hash_hex(sealed_bytes: &[u8]) -> SdkResult<String> {
    let tx: moonproof_wallet::facade::FinalizedTransaction =
        moonproof_ledger::serialize::tagged_deserialize(sealed_bytes)
            .map_err(|e| SdkError::Tx(format!("deserialize sealed transaction: {e}")))?;
    Ok(hex::encode(tx.transaction_hash().0 .0))
}
